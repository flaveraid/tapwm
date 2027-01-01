//! Swipes, pinches and holds on a touchpad.

use std::time::Duration;

use smithay::{
    input::pointer::{
        GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent, GesturePinchEndEvent,
        GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
        GestureSwipeUpdateEvent,
    },
    utils::{Logical, Point, SERIAL_COUNTER},
};

use super::millis;
use crate::{gesture::GestureEvent, state::App};

/// What fingers on a touchpad do, which it tells apart by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchpadGesture {
    Swipe,
    Pinch,
    /// They rest.
    Hold,
}

impl App {
    /// Fingers landed on a touchpad. tapwm takes those that it has gestures for, and the app
    /// under the pointer gets the others.
    pub fn touchpad_begin(&mut self, gesture: TouchpadGesture, fingers: u32, time: Duration) {
        // A second touchpad may begin before the first has ended.
        self.end_app_gesture(true, time);
        // The gesture is for the screen that the user looks at.
        let monitor = if self.cursor.visible {
            self.monitors.with_pointer()
        } else {
            self.monitors.in_use()
        };
        self.input.touchpad.set_has_panel(monitor.bar.is_there());
        if !self.input.touchpad.takes_touchpad(fingers as usize) {
            self.begin_app_gesture(gesture, fingers, time);
            return;
        }
        self.input.touchpad_on = monitor.id;
        let moving = gesture != TouchpadGesture::Hold;
        let action = self
            .input
            .touchpad
            .touchpad_begin(fingers as usize, moving, time);
        self.touchpad_gesture(action, time);
        self.start_long_hold_timer(true);
    }

    pub fn touchpad_motion(&mut self, delta: Point<f64, Logical>, time: Duration) {
        if self.input.app_gesture.is_some() {
            let event = GestureSwipeUpdateEvent {
                time: millis(time),
                delta,
            };
            let pointer = self.input.pointer.clone();
            pointer.gesture_swipe_update(self, &event);
            return;
        }
        let speed = self.settings.config.touchpad.swipe_speed;
        let delta = (delta.x * speed, delta.y * speed);
        let action = self.input.touchpad.touchpad_motion(delta, time);
        self.touchpad_gesture(action, time);
    }

    pub fn touchpad_pinch(&mut self, event: &GesturePinchUpdateEvent, time: Duration) {
        if self.input.app_gesture.is_some() {
            let pointer = self.input.pointer.clone();
            pointer.gesture_pinch_update(self, event);
            return;
        }
        let action = self.input.touchpad.touchpad_pinch(event.scale, time);
        self.touchpad_gesture(action, time);
    }

    pub fn touchpad_end(&mut self, cancelled: bool, time: Duration) {
        if self.end_app_gesture(cancelled, time) {
            return;
        }
        let action = self.input.touchpad.touchpad_end(cancelled, time);
        self.touchpad_gesture(action, time);
    }

    /// The touchpad went away, perhaps in the middle of a swipe.
    pub fn touchpad_cancelled(&mut self) {
        let now = self.now();
        self.end_app_gesture(true, now);
        let action = self.input.touchpad.reset();
        self.touchpad_gesture(action, now);
    }

    fn begin_app_gesture(&mut self, gesture: TouchpadGesture, fingers: u32, time: Duration) {
        self.refresh_pointer_focus();
        self.input.app_gesture = Some(gesture);
        let pointer = self.input.pointer.clone();
        let serial = SERIAL_COUNTER.next_serial();
        let time = millis(time);
        match gesture {
            TouchpadGesture::Swipe => pointer.gesture_swipe_begin(
                self,
                &GestureSwipeBeginEvent {
                    serial,
                    time,
                    fingers,
                },
            ),
            TouchpadGesture::Pinch => pointer.gesture_pinch_begin(
                self,
                &GesturePinchBeginEvent {
                    serial,
                    time,
                    fingers,
                },
            ),
            TouchpadGesture::Hold => pointer.gesture_hold_begin(
                self,
                &GestureHoldBeginEvent {
                    serial,
                    time,
                    fingers,
                },
            ),
        }
    }

    /// Returns whether an app had the gesture.
    fn end_app_gesture(&mut self, cancelled: bool, time: Duration) -> bool {
        let Some(gesture) = self.input.app_gesture.take() else {
            return false;
        };
        let pointer = self.input.pointer.clone();
        let serial = SERIAL_COUNTER.next_serial();
        let time = millis(time);
        match gesture {
            TouchpadGesture::Swipe => pointer.gesture_swipe_end(
                self,
                &GestureSwipeEndEvent {
                    serial,
                    time,
                    cancelled,
                },
            ),
            TouchpadGesture::Pinch => pointer.gesture_pinch_end(
                self,
                &GesturePinchEndEvent {
                    serial,
                    time,
                    cancelled,
                },
            ),
            TouchpadGesture::Hold => pointer.gesture_hold_end(
                self,
                &GestureHoldEndEvent {
                    serial,
                    time,
                    cancelled,
                },
            ),
        }
        true
    }

    pub(super) fn touchpad_gesture(&mut self, action: GestureEvent, time: Duration) {
        if let Some(report) = self.input.touchpad.take_report() {
            self.report(&format!("Touchpad: {report}"));
        }
        self.act_on(self.input.touchpad_on, action, None, time);
    }
}
