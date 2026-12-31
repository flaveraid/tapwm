//! Lets programs bring windows to the front (the xdg-activation protocol), for example when you
//! tap a notification or start an app that is already open.
//!
//! A program shows which touch, click or key it is acting on. That only counts until the person
//! goes elsewhere: what they did before that says nothing about where they want to be now.

use std::time::Duration;

use smithay::{
    delegate_xdg_activation,
    reexports::wayland_server::{protocol::wl_surface::WlSurface, DisplayHandle},
    utils::{Serial, SERIAL_COUNTER},
    wayland::{
        seat::WaylandFocus,
        xdg_activation::{
            XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
        },
    },
};

use crate::state::App;

/// How long a program may take to start and come to the front.
const ACTIVATION_TIME: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub struct Activation {
    state: XdgActivationState,
    /// The window or panel that has the keyboard.
    place: Option<WlSurface>,
    /// Older than anything that was done in `place`, and than the touch or click that led there.
    since: Serial,
    /// Older than all input of this batch of events.
    batch: Serial,
}

impl Activation {
    pub fn new(display: &DisplayHandle) -> Self {
        let now = SERIAL_COUNTER.next_serial();
        Self {
            state: XdgActivationState::new::<App>(display),
            place: None,
            since: now,
            batch: now,
        }
    }

    /// The keyboard belongs to this window or panel now, even if a menu of it has it.
    pub fn person_is_at(&mut self, place: Option<&WlSurface>) {
        if self.place.as_ref() != place {
            self.place = place.cloned();
            self.since = self.batch;
        }
    }

    /// All events so far have been dealt with.
    pub fn end_batch(&mut self) {
        self.batch = SERIAL_COUNTER.next_serial();
    }
}

impl XdgActivationHandler for App {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.activation.state
    }

    /// This is decided when a program asks for the token, not when it is used: a launcher may
    /// close in between, which gives the keyboard back to the window below it.
    fn token_created(&mut self, _token: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        // Without a serial, nobody touched anything to ask for this.
        data.serial
            .is_some_and(|(serial, _)| serial.is_no_older_than(&self.activation.since))
    }

    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        self.activation.state.remove_token(&token);
        if data.timestamp.elapsed() > ACTIVATION_TIME {
            return;
        }
        let window = self
            .monitors
            .windows()
            .find(|w| w.wl_surface().as_deref() == Some(&surface));
        if let Some(window) = window.cloned() {
            self.go_to(&window);
        }
    }
}

delegate_xdg_activation!(App);
