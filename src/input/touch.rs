//! Fingers on the touchscreen: who owns each one, and passing them on to apps.

use std::time::Duration;

use smithay::{
    backend::input::TouchSlot,
    input::touch::{DownEvent, MotionEvent as TouchMotion, UpEvent},
    reexports::wayland_server::{protocol::wl_surface::WlSurface, Resource},
    utils::{Logical, Point, SERIAL_COUNTER},
};
use tracing::debug;

use super::{millis, Holder, Input};
use crate::{gesture::GestureEvent, state::App};

/// Which subsystem currently owns an active touchscreen slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchOwner {
    /// Owned by the compositor's touchscreen recognizer.
    Recognizer,
    /// Forwarded to the tap-shell bar.
    Bar,
    /// Forwarded to an on-screen keyboard.
    Keyboard,
    /// Pressing the config-problems card.
    Problems,
    /// Grabbed by the overview.
    Overview,
    /// Grabbing a split separator.
    Separator,
    /// Dragging a floating window.
    Float,
    /// Forwarded to a client surface.
    App,
    /// Cancelled mid-contact; ignore motion until the finger lifts.
    Cancelled,
}

/// Last known position and owner of an active touchscreen slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackedTouch {
    pub pos: Point<f64, Logical>,
    pub owner: TouchOwner,
}

impl Input {
    /// A finger landed.
    fn track(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, owner: TouchOwner) {
        self.slots.insert(slot, TrackedTouch { pos, owner });
    }

    /// A finger moved. Returns who owns it, or `None` if it is not tracked.
    fn move_touch(&mut self, slot: TouchSlot, pos: Point<f64, Logical>) -> Option<TouchOwner> {
        let touch = self.slots.get_mut(&slot)?;
        touch.pos = pos;
        Some(touch.owner)
    }

    /// Last known position of an active (non-cancelled, non-problems) touch slot.
    pub fn active_touch_pos(&self, slot: TouchSlot) -> Option<Point<f64, Logical>> {
        self.slots
            .get(&slot)
            .filter(|touch| !matches!(touch.owner, TouchOwner::Cancelled | TouchOwner::Problems))
            .map(|touch| touch.pos)
    }

    /// Update ownership of an already tracked touch slot.
    pub fn set_touch_owner(&mut self, slot: TouchSlot, owner: TouchOwner) {
        if let Some(touch) = self.slots.get_mut(&slot) {
            touch.owner = owner;
        }
    }

    /// The middle of the fingers that make a gesture.
    pub fn middle_of_fingers(&self) -> Option<Point<f64, Logical>> {
        let (mut sum, mut count) = (Point::default(), 0);
        for touch in self.slots.values() {
            if touch.owner == TouchOwner::Recognizer {
                sum += touch.pos;
                count += 1;
            }
        }
        (count > 0).then(|| sum.downscale(f64::from(count)))
    }

    /// Fingers on the bar that are part of a gesture now, other than the newest one.
    fn captured_on_bar(&self, newest: Option<TouchSlot>) -> Vec<TouchSlot> {
        self.slots
            .iter()
            .filter(|(slot, touch)| {
                touch.owner == TouchOwner::Bar
                    && Some(**slot) != newest
                    && self.recognizer.tracks(slot)
            })
            .map(|(slot, _)| *slot)
            .collect()
    }

    /// No app has a finger any more. Returns those that have to be told, and where the fingers
    /// are.
    fn take_from_apps(
        &mut self,
        except: Option<TouchSlot>,
    ) -> Vec<(TouchSlot, Point<f64, Logical>)> {
        let mut taken = Vec::new();
        for (&slot, touch) in &mut self.slots {
            touch.owner = match touch.owner {
                TouchOwner::Bar | TouchOwner::Keyboard => TouchOwner::Cancelled,
                TouchOwner::App
                | TouchOwner::Overview
                | TouchOwner::Separator
                | TouchOwner::Float => {
                    if Some(slot) == except {
                        continue;
                    }
                    TouchOwner::Recognizer
                }
                TouchOwner::Recognizer | TouchOwner::Problems | TouchOwner::Cancelled => continue,
            };
            if Some(slot) != except {
                taken.push((slot, touch.pos));
            }
        }
        taken
    }
}

impl App {
    /// A finger landed on the tablet's screen.
    pub fn touch_down(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
        if !self.monitors.tablet().enabled {
            return;
        }
        self.settle_keyboard_doubt();
        if self.wake_screen() {
            return;
        }
        self.show_cursor(false);
        self.show_touch(slot, pos);
        let tablet = self.monitors.tablet().id;
        if self.press_problems(tablet, Holder::Finger(slot), pos) {
            self.input.track(slot, pos, TouchOwner::Problems);
            return;
        }
        if self.starts_typing(pos) {
            self.input.track(slot, pos, TouchOwner::Keyboard);
            self.forward_down(slot, pos, time);
            return;
        }
        let monitor = self.monitors.tablet();
        self.input.recognizer.set_has_panel(monitor.bar.is_there());
        let on_bar = !self.input.recognizer.is_captured() && self.is_on_bar(monitor, pos);
        let action = if on_bar {
            // Its resting strip at the bottom of the screen.
            let usable = monitor.usable;
            let on_bottom = pos.y >= f64::from(usable.loc.y + usable.size.h);
            self.input
                .recognizer
                .down_on_bar(slot, (pos.x, pos.y), time, on_bottom)
        } else {
            self.input.recognizer.down(slot, (pos.x, pos.y), time)
        };
        match action {
            GestureEvent::Forward if on_bar => {
                self.input.track(slot, pos, TouchOwner::Bar);
                self.forward_down(slot, pos, time);
            }
            GestureEvent::Forward => {
                let owner = self.forward_down(slot, pos, time);
                self.input.track(slot, pos, owner);
            }
            GestureEvent::TakeOver => {
                self.input.track(slot, pos, TouchOwner::Recognizer);
                self.take_over_from_recognizer(Some(slot), time);
            }
            action => {
                self.input.track(slot, pos, TouchOwner::Recognizer);
                self.gesture(action, time);
            }
        }
        self.start_long_hold_timer(false);
    }

    /// Fast typing can put many fingers on an on-screen keyboard at once. They
    /// are not a gesture, unless they land where edge gestures start.
    fn starts_typing(&self, pos: Point<f64, Logical>) -> bool {
        !self.input.recognizer.is_captured()
            && !self.input.recognizer.holds((pos.x, pos.y))
            && self.is_on_keys(self.monitors.tablet(), pos)
    }

    pub fn touch_motion(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
        let Some(owner) = self.input.move_touch(slot, pos) else {
            return;
        };
        if owner == TouchOwner::Cancelled {
            return;
        }
        self.move_shown_touch(slot, pos);
        match owner {
            TouchOwner::Problems | TouchOwner::Cancelled => {}
            TouchOwner::Keyboard => self.forward_motion(slot, pos, time),
            TouchOwner::Recognizer => {
                let action = self.input.recognizer.motion(slot, (pos.x, pos.y), time);
                if action != GestureEvent::Forward {
                    self.gesture(action, time);
                }
            }
            TouchOwner::Bar
            | TouchOwner::Overview
            | TouchOwner::Separator
            | TouchOwner::Float
            | TouchOwner::App => {
                let was_captured = self.input.recognizer.is_captured();
                let action = self.input.recognizer.motion(slot, (pos.x, pos.y), time);
                if !was_captured && self.input.recognizer.is_captured() {
                    self.take_over_from_recognizer(None, time);
                }
                match action {
                    GestureEvent::Forward => self.forward_motion(slot, pos, time),
                    action => self.gesture(action, time),
                }
            }
        }
    }

    pub fn touch_up(&mut self, slot: TouchSlot, time: Duration) {
        self.fade_shown_touch(slot);
        let Some(touch) = self.input.slots.remove(&slot) else {
            return;
        };
        match touch.owner {
            TouchOwner::Problems => {
                self.release_problems(Holder::Finger(slot));
            }
            TouchOwner::Cancelled => {
                if !self.input.recognizer.is_captured() {
                    let _ = self.input.recognizer.up(slot, time);
                }
            }
            TouchOwner::Keyboard => {
                self.forward_up(slot, time);
            }
            TouchOwner::Recognizer => {
                let captured = self.input.recognizer.is_captured();
                let action = self.input.recognizer.up(slot, time);
                if captured {
                    // Shows whether the touchscreen drops fingers mid-swipe.
                    debug!(?slot, ?time, ?action, "finger lifted during gesture");
                }
                if action != GestureEvent::Forward {
                    self.gesture(action, time);
                }
            }
            TouchOwner::Bar
            | TouchOwner::Overview
            | TouchOwner::Separator
            | TouchOwner::Float
            | TouchOwner::App => {
                let captured = self.input.recognizer.is_captured();
                let action = self.input.recognizer.up(slot, time);
                if captured {
                    // Shows whether the touchscreen drops fingers mid-swipe.
                    debug!(?slot, ?time, ?action, "finger lifted during gesture");
                }
                match action {
                    GestureEvent::Forward => self.forward_up(slot, time),
                    action => self.gesture(action, time),
                }
            }
        }
    }

    pub fn touch_frame(&mut self) {
        let touch = self.input.touch.clone();
        touch.frame(self);
    }

    /// The touch device gave up on its current touches or went away.
    pub fn touch_cancelled(&mut self) {
        let time = self.now();
        self.input.touches.clear();
        self.monitors.tablet_mut().needs_redraw = true;
        self.nudge_app_touches(None, time);
        self.input.slots.clear();
        let touch = self.input.touch.clone();
        touch.cancel(self);
        self.text_fields.tap.cancel();
        let action = self.input.recognizer.reset();
        self.gesture(action, time);
    }

    /// Give the app the fingers it was not told about while they might have
    /// been a gesture.
    pub(super) fn release_held_fingers(&mut self, lifted: bool, time: Duration) {
        let fingers = self.input.recognizer.held();
        for finger in &fingers {
            let landed = finger.landed.into();
            let owner = self.forward_down(finger.slot, landed, time);
            if !lifted {
                self.input.track(finger.slot, landed, owner);
            }
        }
        self.touch_frame();
        for finger in fingers {
            if lifted {
                self.forward_up(finger.slot, time);
            } else if finger.current != finger.landed {
                let current = finger.current.into();
                self.input.move_touch(finger.slot, current);
                self.forward_motion(finger.slot, current, time);
            }
        }
    }

    fn forward_down(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: Duration,
    ) -> TouchOwner {
        let monitor = self.monitors.tablet();
        let tablet = monitor.id;
        let mut under = self.surface_under(monitor, pos);
        let client = under.as_ref().and_then(|(surface, _)| surface.client());
        let client = client.map(|client| client.id());
        self.text_fields
            .tap
            .down(Holder::Finger(slot), pos, time, client);
        if self.lock.is_locked() {
            self.send_down(slot, under, pos, time);
            return TouchOwner::App;
        }
        if !self.is_on_keys(self.monitors.tablet(), pos) {
            self.monitors.use_one(tablet);
        }
        if self.press_overview(tablet, Holder::Finger(slot), pos) {
            return TouchOwner::Overview;
        }
        let surface = under.as_ref().map(|(surface, _)| surface);
        self.dismiss_popups_outside(surface);
        self.focus_touched_layer(surface);
        if self.dismiss_launcher_outside(surface) {
            // This touch only closes the launcher.
            under = None;
        } else if self.grab_float(tablet, Holder::Finger(slot), pos) {
            return TouchOwner::Float;
        } else if self.grab_separator(tablet, Holder::Finger(slot), pos) {
            return TouchOwner::Separator;
        }
        self.focus_touched_window(under.as_ref().map(|(surface, _)| surface));
        self.send_down(slot, under, pos, time);
        TouchOwner::App
    }

    fn send_down(
        &mut self,
        slot: TouchSlot,
        under: Option<(WlSurface, Point<f64, Logical>)>,
        pos: Point<f64, Logical>,
        time: Duration,
    ) {
        let touch = self.input.touch.clone();
        touch.down(
            self,
            under,
            &DownEvent {
                slot,
                location: pos,
                serial: SERIAL_COUNTER.next_serial(),
                time: millis(time),
            },
        );
    }

    fn forward_up(&mut self, slot: TouchSlot, time: Duration) {
        let tapped = self.text_fields.tap.up(Holder::Finger(slot), time);
        let tablet = self.monitors.tablet().id;
        if self.release_held(tablet, Holder::Finger(slot)) {
            return;
        }
        let touch = self.input.touch.clone();
        touch.up(
            self,
            &UpEvent {
                slot,
                serial: SERIAL_COUNTER.next_serial(),
                time: millis(time),
            },
        );
        if let Some(client) = tapped {
            self.tapped_app(client);
        }
    }

    fn forward_motion(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
        self.text_fields.tap.moved(Holder::Finger(slot), pos);
        let now = self.now();
        let tablet = self.monitors.tablet_mut();
        if tablet.drag_held(Holder::Finger(slot), pos, now) {
            return;
        }
        let under = self.surface_under(self.monitors.tablet(), pos);
        let touch = self.input.touch.clone();
        touch.motion(
            self,
            under,
            &TouchMotion {
                slot,
                location: pos,
                time: millis(time),
            },
        );
    }

    /// The compositor took over, so the app must forget its touches. Without
    /// this, a button under the first finger would count as pressed.
    pub fn cancel_app_touches(&mut self, newest: TouchSlot, time: Duration) {
        self.nudge_app_touches(Some(newest), time);
        let touch = self.input.touch.clone();
        touch.cancel(self);
        self.text_fields.tap.cancel();
    }

    /// Cancel client touches after the recognizer captures active fingers, keeping
    /// recognizer-tracked bar slots routed to the recognizer instead of inert.
    fn take_over_from_recognizer(&mut self, newest: Option<TouchSlot>, time: Duration) {
        let promoted = self.input.captured_on_bar(newest);
        self.nudge_app_touches(newest, time);
        let touch = self.input.touch.clone();
        touch.cancel(self);
        self.text_fields.tap.cancel();
        for slot in promoted {
            self.input.set_touch_owner(slot, TouchOwner::Recognizer);
        }
    }

    /// The same for all fingers that are down.
    pub fn take_app_touches(&mut self) {
        let now = self.now();
        self.nudge_app_touches(None, now);
        let touch = self.input.touch.clone();
        touch.cancel(self);
        self.text_fields.tap.cancel();
    }

    /// Repeat each finger's last position to the app.
    ///
    /// Smithay 0.7 skips `cancel` for fingers with no event since the last
    /// frame, which is the usual case when a finger is resting. This makes sure
    /// each one has an event pending.
    fn nudge_app_touches(&mut self, except: Option<TouchSlot>, time: Duration) {
        let to_nudge = self.input.take_from_apps(except);
        let now = self.now();
        let tablet = self.monitors.tablet().id;
        for (slot, pos) in to_nudge {
            self.forward_motion(slot, pos, time);
            self.release_separator(tablet, Holder::Finger(slot));
            self.release_float(tablet, Holder::Finger(slot));
            let overview = &mut self.monitors.tablet_mut().overview;
            overview.cancel(Holder::Finger(slot), now);
        }
    }

    /// Touching anything that is not part of the app with an open menu closes
    /// the menu. Smithay does this for the mouse but not for touch. Touches
    /// inside the app are left for the app to handle.
    pub(super) fn dismiss_popups_outside(&mut self, touched: Option<&WlSurface>) {
        let menu = self
            .popup_grab
            .as_ref()
            .and_then(|grab| grab.current_grab());
        let Some(menu) = menu else { return };
        if !touched.is_some_and(|surface| surface.id().same_client_as(&menu.id())) {
            self.dismiss_popups();
        }
    }
}
