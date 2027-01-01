//! Apps that take the keyboard shortcuts of tapwm for themselves, such as virtual machines and
//! remote desktops (the keyboard-shortcuts-inhibit protocol).
//!
//! An app gets them without a question, but only while its surface has the keyboard. Gestures
//! always work, and a shortcut takes the others back.

use smithay::{
    delegate_keyboard_shortcuts_inhibit,
    wayland::keyboard_shortcuts_inhibit::{
        KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState, KeyboardShortcutsInhibitor,
        KeyboardShortcutsInhibitorSeat,
    },
};

use crate::state::App;

impl App {
    /// What the surface with the keyboard asked for, whether or not the user took it back.
    fn focused_inhibitor(&self) -> Option<KeyboardShortcutsInhibitor> {
        let focused = self.input.keyboard.current_focus()?;
        self.input
            .seat
            .keyboard_shortcuts_inhibitor_for_surface(&focused)
    }

    /// Whether shortcuts go to the app. Never on the lock screen.
    pub fn app_has_shortcuts(&self) -> bool {
        !self.lock.is_locked()
            && self
                .focused_inhibitor()
                .is_some_and(|inhibitor| inhibitor.is_active())
    }

    /// Take the shortcuts back from the app in use, or let it have them again.
    pub(super) fn toggle_app_shortcuts(&self) {
        match self.focused_inhibitor() {
            Some(inhibitor) if inhibitor.is_active() => inhibitor.inactivate(),
            Some(inhibitor) => inhibitor.activate(),
            None => {}
        }
    }
}

impl KeyboardShortcutsInhibitHandler for App {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.protocols.shortcuts_inhibit
    }

    fn new_inhibitor(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        inhibitor.activate();
    }
}

delegate_keyboard_shortcuts_inhibit!(App);
