//! Swipes, pinches and holds on a touchpad.

use std::time::Duration;

use smithay::utils::{Logical, Point};

use crate::{gesture::GestureEvent, state::App};

impl App {
    /// Fingers landed on a touchpad, and are `moving` or resting.
    pub fn touchpad_begin(&mut self, fingers: u32, moving: bool, time: Duration) {
        // Fewer fingers move the pointer and scroll.
        if fingers >= 3 {
            // The gesture is for the screen that the user looks at.
            let monitor = if self.cursor.visible {
                self.monitors.with_pointer()
            } else {
                self.monitors.in_use()
            };
            self.input.touchpad.set_has_panel(monitor.bar.is_there());
            self.input.touchpad_on = monitor.id;
            let action = self
                .input
                .touchpad
                .touchpad_begin(fingers as usize, moving, time);
            self.touchpad_gesture(action, time);
            self.start_long_hold_timer(true);
        }
    }

    pub fn touchpad_motion(&mut self, delta: Point<f64, Logical>, time: Duration) {
        let speed = self.settings.config.touchpad.swipe_speed;
        let delta = (delta.x * speed, delta.y * speed);
        let action = self.input.touchpad.touchpad_motion(delta, time);
        self.touchpad_gesture(action, time);
    }

    /// `zoom` is how large the pinch is, compared to when it began.
    pub fn touchpad_pinch(&mut self, zoom: f64, time: Duration) {
        let action = self.input.touchpad.touchpad_pinch(zoom, time);
        self.touchpad_gesture(action, time);
    }

    pub fn touchpad_end(&mut self, cancelled: bool, time: Duration) {
        let action = self.input.touchpad.touchpad_end(cancelled, time);
        self.touchpad_gesture(action, time);
    }

    /// The touchpad went away, perhaps in the middle of a swipe.
    pub fn touchpad_cancelled(&mut self) {
        let action = self.input.touchpad.reset();
        self.touchpad_gesture(action, self.now());
    }

    pub(super) fn touchpad_gesture(&mut self, action: GestureEvent, time: Duration) {
        if let Some(report) = self.input.touchpad.take_report() {
            self.report(&format!("Touchpad: {report}"));
        }
        self.act_on(self.input.touchpad_on, action, None, time);
    }
}
