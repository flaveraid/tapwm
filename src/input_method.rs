//! Lets input methods such as fcitx5 see what is typed on on-screen keyboards.
//!
//! An input method takes the keys away from the app that has focus, and sends it text
//! instead. Smithay hands it the keys of physical keyboards only.

use std::os::fd::AsFd;

use smithay::{
    input::keyboard::xkb,
    reexports::{
        wayland_protocols_misc::zwp_input_method_v2::server::{
            zwp_input_method_keyboard_grab_v2::{self, ZwpInputMethodKeyboardGrabV2},
            zwp_input_method_manager_v2::{self, ZwpInputMethodManagerV2},
            zwp_input_method_v2::{Request, ZwpInputMethodV2},
            zwp_input_popup_surface_v2::{self, ZwpInputPopupSurfaceV2},
        },
        wayland_server::{
            backend::ClientId,
            delegate_dispatch, delegate_global_dispatch,
            protocol::wl_keyboard::{KeyState, KeymapFormat},
            Client, DataInit, Dispatch, DisplayHandle, New, Resource,
        },
    },
    utils::SERIAL_COUNTER,
    wayland::input_method::{
        InputMethodKeyboardGrab, InputMethodKeyboardUserData, InputMethodManagerGlobalData,
        InputMethodManagerState, InputMethodPopupSurfaceUserData, InputMethodUserData,
    },
};
use tracing::warn;

use crate::{state::App, virtual_keyboard::keymap_file};

/// Where an input method gets its keys from.
#[derive(Debug, Default)]
pub struct InputMethod {
    is_there: bool,
    /// The program that last asked for the keys.
    client: Option<ClientId>,
    /// What the keys are sent through.
    grab: Option<ZwpInputMethodKeyboardGrabV2>,
    keymap: Keymap,
}

impl InputMethod {
    /// Whether one is running.
    pub fn is_there(&self) -> bool {
        self.is_there
    }
}

/// Whose keymap the input method has.
#[derive(Debug, Default, PartialEq)]
enum Keymap {
    #[default]
    Physical,
    OnScreen(ClientId),
    /// That of an on-screen keyboard that has another one now, or is gone.
    Outdated,
}

/// Modifiers as they are sent to programs: held, latched, locked, and the layout.
pub type Modifiers = (u32, u32, u32, u32);

impl App {
    /// The input method that wants what this on-screen keyboard types.
    pub fn input_method_for(&mut self, typing: &Client) -> Option<ZwpInputMethodKeyboardGrabV2> {
        // It must not come between the password and the lock screen.
        if self.lock.is_locked() {
            return None;
        }
        // Its own keys are those it had no use for, which are for the app.
        let client = self.input_method.client.clone()?;
        if client == typing.id() {
            return None;
        }
        // A menu may have taken the keys since.
        let has_keys = self
            .input
            .keyboard
            .with_grab(|_, grab| grab.is::<InputMethodKeyboardGrab>());
        if has_keys != Some(true) {
            return None;
        }
        if !self
            .input_method
            .grab
            .as_ref()
            .is_some_and(|g| g.is_alive())
        {
            // Smithay keeps this to itself, so look for it.
            let mut found = None;
            let display = &self.display;
            let _ = display.backend_handle().with_all_objects_for(client, |id| {
                if id.interface().name == ZwpInputMethodKeyboardGrabV2::interface().name {
                    found = Some(id);
                }
            });
            self.input_method.grab =
                found.and_then(|id| ZwpInputMethodKeyboardGrabV2::from_id(display, id).ok());
        }
        self.input_method.grab.clone()
    }

    /// Have the input method read the next keys as this on-screen keyboard means them.
    pub fn use_keymap_of(&mut self, typing: &Client, keymap: &xkb::Keymap, modifiers: Modifiers) {
        let wanted = Keymap::OnScreen(typing.id());
        if self.input_method.keymap != wanted && self.send_keymap(keymap, modifiers) {
            self.input_method.keymap = wanted;
        }
    }

    /// The same for the physical keyboard, whose keys Smithay sends.
    pub fn use_physical_keymap(&mut self) {
        if self.input_method.keymap == Keymap::Physical {
            return;
        }
        let keymap = self.physical_keymap();
        let held = self.input.keyboard.modifier_state().serialized;
        let modifiers = (
            held.depressed,
            held.latched,
            held.locked,
            held.layout_effective,
        );
        if keymap.is_some_and(|keymap| self.send_keymap(&keymap, modifiers)) {
            self.input_method.keymap = Keymap::Physical;
        }
    }

    /// What Smithay has for the physical keyboard, which it does not share.
    pub fn physical_keymap(&self) -> Option<xkb::Keymap> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        // The same as in `Input::new`.
        let flags = xkb::KEYMAP_COMPILE_NO_FLAGS;
        xkb::Keymap::new_from_names(&context, "", "", "", "", None, flags)
    }

    /// An on-screen keyboard changed its keymap or went away.
    pub fn forget_keymap_of(&mut self, typing: &ClientId) {
        if self.input_method.keymap == Keymap::OnScreen(typing.clone()) {
            self.input_method.keymap = Keymap::Outdated;
        }
    }

    /// The physical keyboard's modifiers changed without a key, so send them with the next one.
    pub fn forget_physical_modifiers(&mut self) {
        if self.input_method.keymap == Keymap::Physical {
            self.input_method.keymap = Keymap::Outdated;
        }
    }

    fn send_keymap(&self, keymap: &xkb::Keymap, modifiers: Modifiers) -> bool {
        let Some(grab) = &self.input_method.grab else {
            return false;
        };
        let text = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
        match keymap_file(&text) {
            Ok((file, size)) => {
                grab.keymap(KeymapFormat::XkbV1, file.as_fd(), size);
                send_modifiers(grab, modifiers);
                true
            }
            Err(err) => {
                warn!(%err, "could not send a keymap to the input method");
                false
            }
        }
    }
}

pub fn send_modifiers(grab: &ZwpInputMethodKeyboardGrabV2, modifiers: Modifiers) {
    let (held, latched, locked, layout) = modifiers;
    let serial = SERIAL_COUNTER.next_serial().into();
    grab.modifiers(serial, held, latched, locked, layout);
}

pub fn send_key(grab: &ZwpInputMethodKeyboardGrabV2, time: u32, key: u32, pressed: bool) {
    let state = if pressed {
        KeyState::Pressed
    } else {
        KeyState::Released
    };
    grab.key(SERIAL_COUNTER.next_serial().into(), time, key, state);
}

type UserData = InputMethodUserData<App>;

// The same as `delegate_input_method_manager`, except for noticing who wants the keys.
delegate_global_dispatch!(App: [ZwpInputMethodManagerV2: InputMethodManagerGlobalData] => InputMethodManagerState);
delegate_dispatch!(App: [ZwpInputMethodKeyboardGrabV2: InputMethodKeyboardUserData<App>] => InputMethodManagerState);
delegate_dispatch!(App: [ZwpInputPopupSurfaceV2: InputMethodPopupSurfaceUserData] => InputMethodManagerState);

impl Dispatch<ZwpInputMethodManagerV2, ()> for App {
    fn request(
        app: &mut Self,
        client: &Client,
        resource: &ZwpInputMethodManagerV2,
        request: zwp_input_method_manager_v2::Request,
        data: &(),
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let request =
            if let zwp_input_method_manager_v2::Request::GetInputMethod { seat, input_method } =
                request
            {
                // Smithay would tell the first one to go if there is a second. On-screen keyboards
                // type already, and must not keep fcitx5 for example from starting.
                if app.input_method.is_there() || app.virtual_keyboards.has(&client.id()) {
                    refuse(input_method, data_init);
                    return;
                }
                // From here on, Smithay asks apps for their text fields.
                app.leave_text_fields();
                app.input_method.is_there = true;
                zwp_input_method_manager_v2::Request::GetInputMethod { seat, input_method }
            } else {
                request
            };
        <InputMethodManagerState as Dispatch<ZwpInputMethodManagerV2, (), App>>::request(
            app, client, resource, request, data, display, data_init,
        );
    }
}

impl Dispatch<ZwpInputMethodV2, UserData> for App {
    fn request(
        app: &mut Self,
        client: &Client,
        resource: &ZwpInputMethodV2,
        request: Request,
        data: &UserData,
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let Request::GrabKeyboard { .. } = request {
            // It starts out with the keymap of the physical keyboard.
            app.input_method = InputMethod {
                is_there: true,
                client: Some(client.id()),
                ..InputMethod::default()
            };
        }
        <InputMethodManagerState as Dispatch<ZwpInputMethodV2, UserData, App>>::request(
            app, client, resource, request, data, display, data_init,
        );
    }

    fn destroyed(app: &mut Self, client: ClientId, resource: &ZwpInputMethodV2, data: &UserData) {
        <InputMethodManagerState as Dispatch<ZwpInputMethodV2, UserData, App>>::destroyed(
            app, client, resource, data,
        );
        app.input_method.is_there = false;
        app.enter_focused_text_fields();
    }
}

/// Goes with input methods that were told to go.
#[derive(Debug)]
struct Refused;

fn refuse(method: New<ZwpInputMethodV2>, data_init: &mut DataInit<'_, App>) {
    data_init.init(method, Refused).unavailable();
}

impl Dispatch<ZwpInputMethodV2, Refused> for App {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpInputMethodV2,
        request: Request,
        _: &Refused,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        // These do nothing, but have to be there.
        match request {
            Request::GetInputPopupSurface { id, .. } => {
                data_init.init(id, Refused);
            }
            Request::GrabKeyboard { keyboard } => {
                data_init.init(keyboard, Refused);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, Refused> for App {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpInputMethodKeyboardGrabV2,
        _: zwp_input_method_keyboard_grab_v2::Request,
        _: &Refused,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ZwpInputPopupSurfaceV2, Refused> for App {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpInputPopupSurfaceV2,
        _: zwp_input_popup_surface_v2::Request,
        _: &Refused,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
