//! Lets on-screen keyboards type (the virtual-keyboard protocol).
//!
//! Smithay passes the keys to the app. This tidies up the keymap on its way there,
//! and picks out the shortcuts and what is for an input method, which Smithay only does
//! for physical keyboards.

use std::{
    collections::HashMap,
    fmt,
    fs::File,
    io::{self, Seek, Write},
    os::{fd::OwnedFd, unix::fs::FileExt},
};

use smithay::{
    input::{
        keyboard::{xkb, KeyboardTarget, Keycode, ModifiersState},
        SeatHandler,
    },
    reexports::{
        rustix::fs::{memfd_create, MemfdFlags},
        wayland_protocols_misc::zwp_virtual_keyboard_v1::server::{
            zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
            zwp_virtual_keyboard_v1::{Request, ZwpVirtualKeyboardV1},
        },
        wayland_server::{
            backend::ClientId, delegate_dispatch, delegate_global_dispatch, Client, DataInit,
            Dispatch, DisplayHandle,
        },
    },
    utils::SERIAL_COUNTER,
    wayland::virtual_keyboard::{
        VirtualKeyboardManagerGlobalData, VirtualKeyboardManagerState, VirtualKeyboardUserData,
    },
};
use tracing::warn;

use crate::{
    backend::Backend,
    config::KeyBindings,
    input::{shortcut, Shortcut},
    input_method::{send_key, send_modifiers, Modifiers},
    state::App,
};

/// Far more than any real keymap, which is about 60 kB.
const MAX_KEYMAP: u32 = 4 << 20;

/// What an on-screen keyboard is doing.
struct VirtualKeys {
    state: xkb::State,
    /// Keys whose press was a shortcut, so the app must not see the release.
    suppressed: Vec<u32>,
    /// Keys whose press went to the input method, so the release has to as well.
    with_input_method: Vec<u32>,
    modifiers: Modifiers,
}

/// Programs that can type, which makes them on-screen keyboards.
#[derive(Debug, Default)]
pub struct VirtualKeyboards {
    /// What they are doing. `None` for one with a keymap that does not work.
    clients: HashMap<ClientId, Option<VirtualKeys>>,
    /// The one whose modifiers the focused app has. `None` if it has those of the physical one.
    modifiers_from: Option<ClientId>,
}

impl VirtualKeyboards {
    pub fn has(&self, client: &ClientId) -> bool {
        self.clients.contains_key(client)
    }

    /// Smithay has told the app the modifiers of the physical keyboard.
    pub fn forget_modifiers(&mut self) {
        self.modifiers_from = None;
    }

    fn keys_of(&mut self, client: &ClientId) -> Option<&mut VirtualKeys> {
        self.clients.get_mut(client)?.as_mut()
    }
}

impl fmt::Debug for VirtualKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VirtualKeys")
            .field("suppressed", &self.suppressed)
            .finish_non_exhaustive()
    }
}

impl VirtualKeys {
    fn new(keymap: String) -> Option<Self> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_string(
            &context,
            keymap,
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )?;
        Some(Self {
            state: xkb::State::new(&keymap),
            suppressed: Vec::new(),
            with_input_method: Vec::new(),
            modifiers: Modifiers::default(),
        })
    }

    /// The shortcut that a key sets off, or `None` if it is for the app.
    fn key(
        &mut self,
        bindings: &KeyBindings,
        key: u32,
        pressed: bool,
        nested: bool,
        locked: bool,
        for_app: bool,
    ) -> Option<Shortcut> {
        if !pressed {
            let index = self.suppressed.iter().position(|k| *k == key)?;
            self.suppressed.swap_remove(index);
            return Some(Shortcut::Nothing);
        }
        // xkb counts from 8 like X11 did.
        let code = Keycode::new(key.checked_add(8)?);
        let mut modifiers = ModifiersState::default();
        modifiers.update_with(&self.state);
        let layout = self.state.key_get_layout(code);
        let keymap = self.state.get_keymap();
        let plain = keymap.key_get_syms_by_level(code, layout, 0).first();
        let modified = self.state.key_get_one_sym(code);
        let shortcut = shortcut(
            bindings,
            &modifiers,
            modified,
            plain.copied(),
            nested,
            for_app,
        )
        .filter(|shortcut| !locked || shortcut.works_when_locked())?;
        self.suppressed.push(key);
        Some(shortcut)
    }
}

type UserData = VirtualKeyboardUserData<App>;

delegate_global_dispatch!(App: [ZwpVirtualKeyboardManagerV1: VirtualKeyboardManagerGlobalData] => VirtualKeyboardManagerState);
delegate_dispatch!(App: [ZwpVirtualKeyboardManagerV1: ()] => VirtualKeyboardManagerState);

impl Dispatch<ZwpVirtualKeyboardV1, UserData> for App {
    fn request(
        app: &mut Self,
        client: &Client,
        resource: &ZwpVirtualKeyboardV1,
        request: Request,
        data: &UserData,
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        // Anything else that types could be guessing the password.
        let types = matches!(request, Request::Key { .. } | Request::Modifiers { .. });
        if types && app.lock.is_locked() && !app.is_own_on_screen_keyboard(client) {
            return;
        }
        let request = match request {
            Request::Keymap { format, fd, size } => match terminated_copy(fd, size) {
                Ok((fd, size, text)) => {
                    let keys = VirtualKeys::new(text);
                    if keys.is_none() {
                        warn!("an on-screen keyboard has a keymap that does not work");
                    }
                    app.virtual_keyboards.clients.insert(client.id(), keys);
                    app.forget_keymap_of(&client.id());
                    app.use_physical_modifiers_after(&client.id());
                    Request::Keymap { format, fd, size }
                }
                Err(err) => {
                    warn!(%err, "could not read the keymap of an on-screen keyboard");
                    return;
                }
            },
            Request::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            } => {
                let input_method = app.input_method_for(client);
                if let Some(keys) = app.virtual_keyboards.keys_of(&client.id()) {
                    keys.state
                        .update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                    keys.modifiers = (mods_depressed, mods_latched, mods_locked, group);
                    if let Some(input_method) = input_method {
                        let (keymap, modifiers) = (keys.state.get_keymap(), keys.modifiers);
                        app.use_keymap_of(client, &keymap, modifiers);
                        send_modifiers(&input_method, modifiers);
                        // The app hears of them if it gets a key.
                        app.virtual_keyboards
                            .modifiers_from
                            .take_if(|from| *from == client.id());
                        return;
                    }
                }
                app.virtual_keyboards.modifiers_from = Some(client.id());
                request
            }
            Request::Key { time, key, state } => {
                let locked = app.lock.is_locked();
                let nested = matches!(app.backend, Some(Backend::Winit(_)));
                let for_app = app.app_has_shortcuts();
                let bindings = &app.settings.config.keys;
                let keys = app.virtual_keyboards.keys_of(&client.id());
                let shortcut = keys
                    .and_then(|keys| keys.key(bindings, key, state == 1, nested, locked, for_app));
                if let Some(shortcut) = shortcut {
                    app.run_shortcut(shortcut);
                    return;
                }
                if app.type_with_input_method(client, time, key, state == 1) {
                    return;
                }
                if let Some(request) = app.missed_modifiers(client) {
                    <VirtualKeyboardManagerState as Dispatch<_, UserData, App>>::request(
                        app, client, resource, request, data, display, data_init,
                    );
                }
                request
            }
            request => request,
        };
        <VirtualKeyboardManagerState as Dispatch<ZwpVirtualKeyboardV1, UserData, App>>::request(
            app, client, resource, request, data, display, data_init,
        );
    }

    fn destroyed(
        app: &mut Self,
        client: ClientId,
        resource: &ZwpVirtualKeyboardV1,
        data: &UserData,
    ) {
        app.virtual_keyboards.clients.remove(&client);
        app.forget_keymap_of(&client);
        app.use_physical_modifiers_after(&client);
        <VirtualKeyboardManagerState as Dispatch<ZwpVirtualKeyboardV1, UserData, App>>::destroyed(
            app, client, resource, data,
        );
    }
}

impl App {
    /// Give a key to the input method, if there is one that wants it.
    fn type_with_input_method(
        &mut self,
        client: &Client,
        time: u32,
        key: u32,
        pressed: bool,
    ) -> bool {
        let input_method = self.input_method_for(client);
        let Some(keys) = self.virtual_keyboards.keys_of(&client.id()) else {
            return false;
        };
        let held = keys.with_input_method.iter().position(|k| *k == key);
        if let Some(index) = held {
            keys.with_input_method.swap_remove(index);
        }
        // An app that saw the press has to see the release, or it repeats the key.
        let Some(input_method) = input_method.filter(|_| pressed || held.is_some()) else {
            return false;
        };
        if pressed {
            keys.with_input_method.push(key);
        }
        let (keymap, modifiers) = (keys.state.get_keymap(), keys.modifiers);
        self.use_keymap_of(client, &keymap, modifiers);
        send_key(&input_method, time, key, pressed);
        true
    }

    /// The modifiers of this keyboard, if the app has others. Smithay tells every app that
    /// gets the focus those of the physical keyboard, where Caps Lock may be on.
    fn missed_modifiers(&mut self, client: &Client) -> Option<Request> {
        if self.virtual_keyboards.modifiers_from == Some(client.id()) {
            return None;
        }
        let keys = self.virtual_keyboards.clients.get(&client.id())?.as_ref()?;
        let (mods_depressed, mods_latched, mods_locked, group) = keys.modifiers;
        self.virtual_keyboards.modifiers_from = Some(client.id());
        Some(Request::Modifiers {
            mods_depressed,
            mods_latched,
            mods_locked,
            group,
        })
    }

    /// An on-screen keyboard starts anew or is gone, so nothing is held on it any more.
    fn use_physical_modifiers_after(&mut self, typing: &ClientId) {
        if self.virtual_keyboards.modifiers_from.as_ref() == Some(typing) {
            self.use_physical_modifiers();
        }
    }

    /// Tell the app the modifiers of the physical keyboard, if it has others.
    pub fn use_physical_modifiers(&mut self) {
        if self.virtual_keyboards.modifiers_from.take().is_some() {
            self.send_physical_modifiers();
        }
    }

    /// Turn off Caps Lock on the physical keyboard. It would be a surprise when the keyboard
    /// comes back, which can be hours later.
    pub fn turn_off_caps_lock(&mut self) {
        let mut modifiers = self.input.keyboard.modifier_state();
        if !modifiers.caps_lock {
            return;
        }
        modifiers.caps_lock = false;
        self.input.keyboard.set_modifier_state(modifiers);
        // Smithay tells nobody.
        let seat = self.input.seat.clone();
        self.led_state_changed(&seat, self.input.keyboard.led_state());
        self.forget_physical_modifiers();
        if self.virtual_keyboards.modifiers_from.is_none() {
            self.send_physical_modifiers();
        }
    }

    fn send_physical_modifiers(&mut self) {
        if let Some(focus) = self.input.keyboard.current_focus() {
            let modifiers = self.input.keyboard.modifier_state();
            let seat = self.input.seat.clone();
            KeyboardTarget::modifiers(&focus, &seat, self, modifiers, SERIAL_COUNTER.next_serial());
        }
    }
}

/// Copy a keymap and end it with exactly one zero byte. Also returns the text.
///
/// Programs disagree on whether the size includes that byte. Smithay 0.7 always
/// drops the last one, which ruins the keymap from wvkbd.
fn terminated_copy(fd: OwnedFd, size: u32) -> io::Result<(OwnedFd, u32, String)> {
    let file = File::from(fd);
    // Reading anything else, such as a pipe, could block.
    if size > MAX_KEYMAP || !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut text = vec![0; size as usize];
    file.read_exact_at(&mut text, 0)?;
    while text.last() == Some(&0) {
        text.pop();
    }
    let keymap = String::from_utf8_lossy(&text).into_owned();
    let (copy, size) = keymap_file(&keymap)?;
    Ok((copy, size, keymap))
}

/// A file with a keymap and one zero byte, and its size.
pub fn keymap_file(keymap: &str) -> io::Result<(OwnedFd, u32)> {
    let mut file = File::from(memfd_create("keymap", MemfdFlags::CLOEXEC)?);
    file.write_all(keymap.as_bytes())?;
    file.write_all(&[0])?;
    file.rewind()?;
    Ok((file.into(), keymap.len() as u32 + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymaps_end_with_one_zero() {
        for text in [&b"keymap"[..], b"keymap\0", b"keymap\0\0"] {
            let mut file = tempfile::tempfile().unwrap();
            file.write_all(text).unwrap();
            let (copy, size, _) = terminated_copy(file.into(), text.len() as u32).unwrap();
            let mut read = vec![0; size as usize];
            File::from(copy).read_exact_at(&mut read, 0).unwrap();
            assert_eq!(read, b"keymap\0");
        }
    }

    #[test]
    fn wrong_sizes_and_pipes_are_refused() {
        let file = tempfile::tempfile().unwrap();
        assert!(terminated_copy(file.into(), 100).is_err());
        let (pipe, _other_end) = io::pipe().unwrap();
        assert!(terminated_copy(pipe.into(), 100).is_err());
    }
}
