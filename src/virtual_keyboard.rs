//! Lets on-screen keyboards type (the virtual-keyboard protocol).
//!
//! Smithay passes the keys to the app. This tidies up the keymap on its way there
//! and picks out the shortcuts, which Smithay only does for physical keyboards.

use std::{
    fmt,
    fs::File,
    io::{self, Seek, Write},
    os::{fd::OwnedFd, unix::fs::FileExt},
};

use smithay::{
    input::keyboard::{xkb, Keycode, ModifiersState},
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
    wayland::virtual_keyboard::{
        VirtualKeyboardManagerGlobalData, VirtualKeyboardManagerState, VirtualKeyboardUserData,
    },
};
use tracing::warn;

use crate::{
    backend::Backend,
    input::{shortcut, Shortcut},
    state::App,
};

/// Far more than any real keymap, which is about 60 kB.
const MAX_KEYMAP: u32 = 4 << 20;

/// What an on-screen keyboard is doing, as far as shortcuts are concerned.
pub struct VirtualKeys {
    state: xkb::State,
    /// Keys whose press was a shortcut, so the app must not see the release.
    suppressed: Vec<u32>,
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
        })
    }

    /// The shortcut that a key sets off, or `None` if it is for the app.
    fn key(&mut self, key: u32, pressed: bool, nested: bool, locked: bool) -> Option<Shortcut> {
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
        let shortcut = shortcut(&modifiers, modified, plain.copied(), nested)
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
                    app.typing_clients.insert(client.id(), keys);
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
                if let Some(Some(keys)) = app.typing_clients.get_mut(&client.id()) {
                    keys.state
                        .update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                }
                request
            }
            Request::Key { key, state, .. } => {
                let locked = app.lock.is_locked();
                let nested = matches!(app.backend, Some(Backend::Winit(_)));
                let keys = app.typing_clients.get_mut(&client.id());
                let shortcut = keys
                    .and_then(Option::as_mut)
                    .and_then(|keys| keys.key(key, state == 1, nested, locked));
                if let Some(shortcut) = shortcut {
                    app.run_shortcut(shortcut);
                    return;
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
        app.typing_clients.remove(&client);
        <VirtualKeyboardManagerState as Dispatch<ZwpVirtualKeyboardV1, UserData, App>>::destroyed(
            app, client, resource, data,
        );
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
    text.push(0);
    let mut copy = File::from(memfd_create("keymap", MemfdFlags::CLOEXEC)?);
    copy.write_all(&text)?;
    copy.rewind()?;
    Ok((copy.into(), text.len() as u32, keymap))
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
