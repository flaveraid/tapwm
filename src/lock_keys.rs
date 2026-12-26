//! Lets the lock screen of tap-shell say when it needs the on-screen keyboard, by a protocol
//! of their own. Others get the on-screen keyboard as it was before locking.

use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New,
};

use crate::{
    limits::{may, Feature},
    state::App,
};
use protocol::tapwm_lock_v1::{Request, TapwmLockV1};

/// Generated from the description of the protocol.
pub mod protocol {
    #![allow(missing_docs, non_camel_case_types, non_upper_case_globals)]
    #![allow(unused, clippy::all)]

    use smithay::reexports::{wayland_server, wayland_server::protocol::*};

    pub mod __interfaces {
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/tapwm-lock-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("protocols/tapwm-lock-v1.xml");
}

pub fn create_global(display: &DisplayHandle) {
    display.create_global::<App, TapwmLockV1, _>(1, ());
}

/// What a lock screen wants from the on-screen keyboard.
#[derive(Debug, Clone, Copy)]
pub struct LockKeys {
    /// It has a field to type in now.
    typing: bool,
    /// The on-screen keyboard shows again after unlocking.
    after: bool,
}

impl App {
    fn set_lock_typing(&mut self, typing: bool) {
        let after = match self.lock.keys {
            Some(keys) => keys.after,
            None => self.is_on_screen_keyboard_wanted(),
        };
        self.lock.keys = Some(LockKeys { typing, after });
        self.show_keys_if(typing);
    }

    /// The physical keyboard came or went, and `shown` is whether the on-screen one is to show
    /// because of that. Returns whether to do so already.
    pub fn keys_on_lock_screen(&mut self, shown: bool) -> bool {
        self.lock.keys.as_mut().map_or(shown, |keys| {
            keys.after = shown;
            keys.typing && !self.keyboards.is_attached()
        })
    }

    /// The lock screen is gone.
    pub fn restore_keys(&mut self) {
        if let Some(keys) = self.lock.keys.take() {
            self.show_keys_if(keys.after);
        }
        // The text field may be gone, or it was the keyboard for another lock screen.
        self.text_field_changed();
    }

    fn show_keys_if(&mut self, wanted: bool) {
        if wanted && !self.keyboards.is_attached() {
            self.show_on_screen_keyboard();
        } else {
            self.hide_on_screen_keyboard();
        }
    }
}

impl GlobalDispatch<TapwmLockV1, ()> for App {
    fn bind(
        _app: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<TapwmLockV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _data: &()) -> bool {
        may(&client, Feature::Lock)
    }
}

impl Dispatch<TapwmLockV1, ()> for App {
    fn request(
        app: &mut Self,
        client: &Client,
        _resource: &TapwmLockV1,
        request: Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let Request::SetTyping { typing } = request {
            if app.lock.is_owned_by(client) {
                app.set_lock_typing(typing != 0);
            }
        }
    }
}
