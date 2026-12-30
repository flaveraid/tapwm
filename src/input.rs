//! Routes input from any backend to gestures, shortcuts or the focused app.

use std::time::Duration;

use smithay::{
    backend::{
        input::{
            AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, GestureBeginEvent,
            GestureEndEvent, GesturePinchUpdateEvent, GestureSwipeUpdateEvent, InputBackend,
            InputEvent, KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent,
            PointerMotionEvent, TouchEvent, TouchSlot,
        },
        session::Session,
    },
    input::{
        keyboard::{keysyms, FilterResult, Keysym, ModifiersState},
        pointer::{AxisFrame, ButtonEvent, MotionEvent, RelativeMotionEvent},
        touch::{DownEvent, MotionEvent as TouchMotion, UpEvent},
    },
    reexports::{
        calloop::{
            timer::{TimeoutAction, Timer},
            RegistrationToken,
        },
        wayland_server::{protocol::wl_surface::WlSurface, Resource},
    },
    utils::{Logical, Point, Size, SERIAL_COUNTER},
};
use tapdraw::Modifier;
use tracing::{debug, warn};

use crate::{
    backend::Backend,
    bar::{GestureKind, ON_BAR},
    config::{ActionKind, Command, KeyBinding, KeyBindings},
    gesture::{ContinuousKind, GestureEvent, GesturePhase, HOLD_TIME, LONG_HOLD},
    layers::ABOVE,
    overview::{self, Outcome},
    state::App,
};

/// How far from the separator's line it can be grabbed. This takes a little from
/// the apps on both sides, so it is no more than needed. A mouse is precise.
const FINGER_REACH: f64 = 8.0;
const MOUSE_REACH: f64 = 3.0;
/// How far three fingers on a touchpad go for each screenful in the overview, before the swipe
/// speed of the settings.
const TOUCHPAD_PAGE: f64 = 200.0;
/// The handle in the middle is easier to hit: distance from its centre.
const HANDLE_REACH: (f64, f64) = (20.0, 60.0);
const HANDLE_MOUSE_REACH: (f64, f64) = (6.0, 34.0);

/// What is holding the separator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Holder {
    Finger(TouchSlot),
    Mouse,
}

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
    /// Dragging or pinching a picture-in-picture window.
    Pip,
    /// Dragging a floating window.
    Float,
    /// Forwarded to a client surface.
    App,
    /// Cancelled mid-contact; ignore motion until the finger lifts.
    Cancelled,
}

impl TouchOwner {
    fn can_pinch_pip(self) -> bool {
        matches!(
            self,
            Self::App | Self::Pip | Self::Float | Self::Separator | Self::Overview
        )
    }
}

/// Last known position and owner of an active touchscreen slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackedTouch {
    pub pos: Point<f64, Logical>,
    pub owner: TouchOwner,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shortcut {
    Command(Command),
    /// A binding from the settings, and whether it works while locked.
    Bound(Command, bool),
    SwitchVt(i32),
    /// In the overview: go to the window that has focus.
    Pick,
    /// Release of a key whose press was a shortcut.
    Nothing,
}

impl Shortcut {
    pub fn works_when_locked(&self) -> bool {
        match self {
            Self::Command(command) => works_when_locked(command),
            Self::Bound(_, when_locked) => *when_locked,
            // Logging in on another terminal is the way out if the lock program
            // does not work.
            Self::SwitchVt(_) | Self::Nothing => true,
            Self::Pick => false,
        }
    }
}

/// Whether this turns the screen on again, as touching it does. Letting go of the key that turned it off
/// must not.
fn wakes<B: InputBackend>(event: &InputEvent<B>) -> bool {
    match event {
        InputEvent::Keyboard { event } => event.state() == KeyState::Pressed,
        InputEvent::PointerButton { event } => event.state() == ButtonState::Pressed,
        InputEvent::PointerMotion { .. }
        | InputEvent::PointerAxis { .. }
        | InputEvent::GestureSwipeBegin { .. }
        | InputEvent::GesturePinchBegin { .. } => true,
        _ => false,
    }
}

fn works_when_locked(command: &Command) -> bool {
    matches!(
        command,
        Command::Action(ActionKind::OnScreenKeyboard)
            | Command::Action(ActionKind::Sleep)
            | Command::Action(ActionKind::PowerMenu)
            | Command::Action(ActionKind::ScreenOff)
            | Command::Action(ActionKind::PowerOff)
    )
}

/// Whether a gesture on the tablet's screen leaves another one in use. The on-screen keyboard is
/// always on the tablet, but may be for typing into a window elsewhere.
fn leaves_monitor(command: &Command) -> bool {
    matches!(
        command,
        Command::Action(ActionKind::OnScreenKeyboard)
            | Command::Action(ActionKind::NextMonitor)
            | Command::Action(ActionKind::Mirror)
            | Command::Action(ActionKind::Lock)
    )
}

impl App {
    pub fn process_input<B: InputBackend>(&mut self, event: InputEvent<B>) {
        let _span = tap_profile::span("input");
        if !matches!(
            event,
            InputEvent::DeviceAdded { .. } | InputEvent::DeviceRemoved { .. }
        ) {
            self.notify_activity();
        }
        if wakes(&event) && self.wake_screen() {
            return;
        }
        match event {
            InputEvent::Keyboard { event } => {
                self.key(event.key_code(), event.state(), event.time_msec());
            }
            InputEvent::PointerMotion { event } => {
                self.move_pointer(&RelativeMotionEvent {
                    delta: event.delta(),
                    delta_unaccel: event.delta_unaccel(),
                    utime: event.time(),
                });
            }
            InputEvent::PointerMotionAbsolute { event } => {
                let pos = self.place_on_tablet(&event);
                let pos = self.lead_pointer(pos);
                self.pointer_moved(pos, event.time_msec());
            }
            InputEvent::PointerButton { event } => {
                self.pointer_button(event.button_code(), event.state(), event.time_msec());
            }
            InputEvent::PointerAxis { event } => {
                self.refresh_pointer_focus();
                if self.scroll_overview::<B>(&event) {
                    return;
                }
                let speed = match event.source() {
                    AxisSource::Finger => self.config.touchpad.scroll_speed,
                    _ => 1.0,
                };
                let mut frame = AxisFrame::new(event.time_msec()).source(event.source());
                for axis in [Axis::Horizontal, Axis::Vertical] {
                    let steps = event.amount_v120(axis);
                    // Wheels report steps; one step is about 15 pixels.
                    let amount = event
                        .amount(axis)
                        .unwrap_or_else(|| steps.unwrap_or(0.0) * 15.0 / 120.0)
                        * speed;
                    if amount != 0.0 {
                        frame = frame.value(axis, amount);
                        if let Some(steps) = steps {
                            frame = frame.v120(axis, steps as i32);
                        }
                    } else if event.source() == AxisSource::Finger && event.amount(axis).is_some() {
                        // Zero means the fingers lifted. Without an amount, this event is
                        // just not about this axis.
                        frame = frame.stop(axis);
                    }
                }
                let pointer = self.pointer.clone();
                pointer.axis(self, frame);
                pointer.frame(self);
            }
            InputEvent::TouchDown { event } => {
                let pos = self.place_on_tablet(&event);
                self.touch_down(event.slot(), pos, micros(event.time()));
            }
            InputEvent::TouchMotion { event } => {
                let pos = self.place_on_tablet(&event);
                self.touch_motion(event.slot(), pos, micros(event.time()));
            }
            InputEvent::TouchUp { event } => self.touch_up(event.slot(), micros(event.time())),
            InputEvent::TouchFrame { .. } => self.touch_frame(),
            InputEvent::TouchCancel { event } => {
                // The device gave up on one finger. During a gesture that is no
                // different from losing it, so the others keep going.
                if self.recognizer.is_captured() {
                    self.touch_up(event.slot(), micros(event.time()));
                } else {
                    self.touch_cancelled();
                }
            }
            InputEvent::GestureSwipeBegin { event } => {
                self.touchpad_begin(event.fingers(), true, micros(event.time()));
            }
            InputEvent::GestureSwipeUpdate { event } => {
                self.touchpad_motion(event.delta(), micros(event.time()));
            }
            InputEvent::GestureSwipeEnd { event } => {
                self.touchpad_end(event.cancelled(), micros(event.time()));
            }
            InputEvent::GesturePinchBegin { event } => {
                self.touchpad_begin(event.fingers(), true, micros(event.time()));
            }
            InputEvent::GesturePinchUpdate { event } => {
                self.touchpad_pinch(event.scale(), micros(event.time()));
            }
            InputEvent::GesturePinchEnd { event } => {
                self.touchpad_end(event.cancelled(), micros(event.time()));
            }
            InputEvent::GestureHoldBegin { event } => {
                self.touchpad_begin(event.fingers(), false, micros(event.time()));
            }
            InputEvent::GestureHoldEnd { event } => {
                self.touchpad_end(event.cancelled(), micros(event.time()));
            }
            _ => {}
        }
    }

    /// Where on the tablet's screen a finger landed, or a pen or the like.
    fn place_on_tablet<B: InputBackend>(
        &mut self,
        event: &impl AbsolutePositionEvent<B>,
    ) -> Point<f64, Logical> {
        let place = |app: &mut Self| app.from_panel(|size| event.position_transformed(size));
        self.on(self.tablet, place).unwrap_or_default()
    }

    /// Fingers landed on a touchpad, and are `moving` or resting.
    pub fn touchpad_begin(&mut self, fingers: u32, moving: bool, time: Duration) {
        // Fewer fingers move the pointer and scroll.
        if fingers >= 3 {
            self.touchpad.set_has_panel(self.monitor.bar.is_there());
            // The gesture is for the screen that the user looks at.
            self.touchpad_on = if self.cursor.visible {
                self.pointer_on
            } else {
                self.in_use
            };
            let action = self.touchpad.touchpad_begin(fingers as usize, moving, time);
            self.touchpad_gesture(action, time);
            self.start_long_hold_timer(true);
        }
    }

    pub fn touchpad_motion(&mut self, delta: Point<f64, Logical>, time: Duration) {
        let speed = self.config.touchpad.swipe_speed;
        let delta = (delta.x * speed, delta.y * speed);
        let action = self.touchpad.touchpad_motion(delta, time);
        self.touchpad_gesture(action, time);
    }

    /// `zoom` is how large the pinch is, compared to when it began.
    pub fn touchpad_pinch(&mut self, zoom: f64, time: Duration) {
        let action = self.touchpad.touchpad_pinch(zoom, time);
        self.touchpad_gesture(action, time);
    }

    pub fn touchpad_end(&mut self, cancelled: bool, time: Duration) {
        let action = self.touchpad.touchpad_end(cancelled, time);
        self.touchpad_gesture(action, time);
    }

    /// The touchpad went away, perhaps in the middle of a swipe.
    pub fn touchpad_cancelled(&mut self) {
        let action = self.touchpad.reset();
        self.touchpad_gesture(action, self.now());
    }

    fn touchpad_gesture(&mut self, action: GestureEvent, time: Duration) {
        if let Some(report) = self.touchpad.take_report() {
            self.report(&format!("Touchpad: {report}"));
        }
        self.on(self.touchpad_on, |app| app.act_on(action, None, time));
    }

    /// The surface under the mouse pointer, and where that starts, as the pointer has it.
    fn surface_under_pointer(
        &mut self,
        pos: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let found = self.on(self.pointer_on, |app| {
            let (surface, corner) = app.surface_under(pos - app.origin())?;
            Some((surface, corner + app.origin()))
        });
        found.flatten()
    }

    pub fn pointer_button(&mut self, button: u32, state: ButtonState, time: u32) {
        let pressed = state == ButtonState::Pressed;
        if pressed {
            self.pressed_on = Some(self.pointer_on);
        }
        // Letting go is for the screen where it began.
        let monitor = if pressed {
            self.pointer_on
        } else {
            self.pressed_on.take().unwrap_or(self.pointer_on)
        };
        let taken = self.on(monitor, |app| {
            let at = app.pointer.current_location() - app.origin();
            if pressed && !app.is_on_keys(at) {
                app.use_this_monitor();
            }
            app.take_button(pressed, at)
        });
        if taken == Some(true) {
            return;
        }
        self.refresh_pointer_focus();
        let pointer = self.pointer.clone();
        pointer.button(
            self,
            &ButtonEvent {
                button,
                state,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);
        if pressed && !self.lock.is_locked() {
            let under = self.surface_under_pointer(pointer.current_location());
            let surface = under.as_ref().map(|(surface, _)| surface);
            self.focus_touched_layer(surface);
            self.dismiss_launcher_outside(surface);
            self.focus_touched_window(surface);
            self.show_cursor(true);
        }
    }

    /// Whether a mouse button is for tapwm and not for an app.
    fn take_button(&mut self, pressed: bool, at: Point<f64, Logical>) -> bool {
        let mouse = Holder::Mouse;
        if pressed {
            self.press_problems(mouse, at)
                || self.press_overview(mouse, at)
                || self.grab_pip(mouse, at)
                || self.grab_float(mouse, at)
                || self.grab_separator(mouse, at)
        } else {
            self.release_problems(mouse)
                || self.release_overview(mouse)
                || self.release_separator(mouse)
                // If the app asked for this, it knows about the button.
                || ((self.release_pip(mouse) || self.release_float(mouse))
                    && !self.pointer.is_grabbed())
        }
    }

    /// Whether there is an on-screen keyboard at this point.
    pub fn is_on_keys(&self, pos: Point<f64, Logical>) -> bool {
        self.surface_under(pos)
            .is_some_and(|(surface, _)| self.is_on_screen_keyboard(&surface))
    }

    /// Move the mouse pointer from where it is.
    pub fn move_pointer(&mut self, event: &RelativeMotionEvent) {
        let pos = self.lead_pointer(self.pointer.current_location() + event.delta);
        let under = self.surface_under_pointer(pos);
        let pointer = self.pointer.clone();
        pointer.relative_motion(self, under, event);
        self.pointer_moved(pos, (event.utime / 1000) as u32);
    }

    fn pointer_moved(&mut self, pos: Point<f64, Logical>, time: u32) {
        // What is held stays on its screen.
        let monitor = self.pressed_on.unwrap_or(self.pointer_on);
        let held = self.on(monitor, |app| {
            let pos = pos - app.origin();
            app.drag_overview(Holder::Mouse, pos)
                || app.drag_separator(Holder::Mouse, pos)
                || app.drag_pip(Holder::Mouse, pos)
                || app.drag_float(Holder::Mouse, pos)
        });
        let under = if held == Some(true) {
            None
        } else {
            self.surface_under_pointer(pos)
        };
        self.pointer_corner = under.as_ref().map(|(_, corner)| *corner);
        let pointer = self.pointer.clone();
        pointer.motion(
            self,
            under,
            &MotionEvent {
                location: pos,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);
        self.show_cursor(true);
    }

    /// Point the mouse at whatever is under it now. Windows can move beneath a
    /// pointer that stays still, most of all with swipes on a touchpad. Panels can also
    /// grow or shrink, and then have to hear where on them the pointer is.
    pub fn refresh_pointer_focus(&mut self) {
        let pos = self.pointer.current_location();
        let under = self.surface_under_pointer(pos);
        let surface = under.as_ref().map(|(surface, _)| surface);
        let pointer = self.pointer.clone();
        // While a button is held, the app it was pressed in keeps the pointer.
        if pointer.is_grabbed() {
            return;
        }
        let corner = under.as_ref().map(|(_, corner)| *corner);
        if pointer.current_focus().as_ref() == surface {
            let is_panel = surface.is_some_and(|surface| self.layer_of(surface).is_some());
            if corner == self.pointer_corner || !is_panel {
                return;
            }
        }
        self.pointer_corner = corner;
        let event = MotionEvent {
            location: pos,
            serial: SERIAL_COUNTER.next_serial(),
            time: millis(self.now()),
        };
        pointer.motion(self, under, &event);
        pointer.frame(self);
    }

    fn show_cursor(&mut self, visible: bool) {
        if visible || self.cursor.visible {
            self.on(self.pointer_on, |app| app.monitor.needs_redraw = true);
        }
        self.cursor.visible = visible;
    }

    /// Returns whether the screen was off. What woke it should then do nothing else,
    /// because nobody can see what they would be pressing.
    fn wake_screen(&mut self) -> bool {
        let was_off = self.screen.is_off();
        self.switch_screen(true);
        was_off
    }

    /// A finger landed on the tablet's screen.
    pub fn touch_down(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
        self.on(self.tablet, |app| app.finger_down(slot, pos, time));
    }

    fn finger_down(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
        self.settle_keyboard_doubt();
        if self.wake_screen() {
            return;
        }
        self.show_cursor(false);
        self.show_touch(slot, pos);
        if self.press_problems(Holder::Finger(slot), pos) {
            self.touch_slots.insert(
                slot,
                TrackedTouch {
                    pos,
                    owner: TouchOwner::Problems,
                },
            );
            return;
        }
        if self.starts_typing(pos) {
            self.touch_slots.insert(
                slot,
                TrackedTouch {
                    pos,
                    owner: TouchOwner::Keyboard,
                },
            );
            self.forward_down(slot, pos, time);
            return;
        }
        self.recognizer.set_has_panel(self.monitor.bar.is_there());
        let on_bar = !self.recognizer.is_captured() && self.is_on_bar(pos);
        let action = if on_bar {
            let on_bottom = self.is_on_bottom_bar(pos);
            self.recognizer
                .down_on_bar(slot, (pos.x, pos.y), time, on_bottom)
        } else {
            self.recognizer.down(slot, (pos.x, pos.y), time)
        };
        match action {
            GestureEvent::Forward if on_bar => {
                self.touch_slots.insert(
                    slot,
                    TrackedTouch {
                        pos,
                        owner: TouchOwner::Bar,
                    },
                );
                self.forward_down(slot, pos, time);
            }
            GestureEvent::Forward => {
                let owner = self.forward_down(slot, pos, time);
                self.touch_slots.insert(slot, TrackedTouch { pos, owner });
            }
            GestureEvent::TakeOver => {
                self.touch_slots.insert(
                    slot,
                    TrackedTouch {
                        pos,
                        owner: TouchOwner::Recognizer,
                    },
                );
                self.take_over_from_recognizer(Some(slot), time);
            }
            action => {
                self.touch_slots.insert(
                    slot,
                    TrackedTouch {
                        pos,
                        owner: TouchOwner::Recognizer,
                    },
                );
                self.gesture(action, time);
            }
        }
        self.start_long_hold_timer(false);
    }

    /// Fast typing can put many fingers on an on-screen keyboard at once. They
    /// are not a gesture, unless they land where edge gestures start.
    fn starts_typing(&self, pos: Point<f64, Logical>) -> bool {
        !self.recognizer.is_captured()
            && !self.recognizer.holds((pos.x, pos.y))
            && self.is_on_keys(pos)
    }

    /// Whether `pos` lies on the bar's resting strip at the bottom of the screen.
    fn is_on_bottom_bar(&self, pos: Point<f64, Logical>) -> bool {
        pos.y >= f64::from(self.monitor.usable.loc.y + self.monitor.usable.size.h)
    }

    pub fn touch_motion(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
        self.on(self.tablet, |app| app.finger_moved(slot, pos, time));
    }

    fn finger_moved(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
        let Some(touch) = self.touch_slots.get_mut(&slot) else {
            return;
        };
        touch.pos = pos;
        let owner = touch.owner;
        if owner == TouchOwner::Cancelled {
            return;
        }
        self.move_shown_touch(slot, pos);
        match owner {
            TouchOwner::Problems | TouchOwner::Cancelled => {}
            TouchOwner::Keyboard => self.forward_motion(slot, pos, time),
            TouchOwner::Recognizer => {
                let action = self.recognizer.motion(slot, (pos.x, pos.y), time);
                if action != GestureEvent::Forward {
                    self.gesture(action, time);
                }
            }
            TouchOwner::Bar
            | TouchOwner::Overview
            | TouchOwner::Separator
            | TouchOwner::Pip
            | TouchOwner::Float
            | TouchOwner::App => {
                let was_captured = self.recognizer.is_captured();
                let action = self.recognizer.motion(slot, (pos.x, pos.y), time);
                if !was_captured && self.recognizer.is_captured() {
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
        self.on(self.tablet, |app| app.finger_up(slot, time));
    }

    fn finger_up(&mut self, slot: TouchSlot, time: Duration) {
        self.fade_shown_touch(slot);
        let Some(touch) = self.touch_slots.remove(&slot) else {
            return;
        };
        match touch.owner {
            TouchOwner::Problems => {
                self.release_problems(Holder::Finger(slot));
            }
            TouchOwner::Cancelled => {
                if !self.recognizer.is_captured() {
                    let _ = self.recognizer.up(slot, time);
                }
            }
            TouchOwner::Keyboard => {
                self.forward_up(slot, time);
            }
            TouchOwner::Recognizer => {
                let captured = self.recognizer.is_captured();
                let action = self.recognizer.up(slot, time);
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
            | TouchOwner::Pip
            | TouchOwner::Float
            | TouchOwner::App => {
                let captured = self.recognizer.is_captured();
                let action = self.recognizer.up(slot, time);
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
        let touch = self.touch.clone();
        touch.frame(self);
    }

    /// The touch device gave up on its current touches or went away.
    pub fn touch_cancelled(&mut self) {
        self.on(self.tablet, Self::cancel_touches);
    }

    fn cancel_touches(&mut self) {
        let time = self.now();
        self.touches.clear();
        self.monitor.needs_redraw = true;
        self.nudge_app_touches(None, time);
        self.touch_slots.clear();
        let touch = self.touch.clone();
        touch.cancel(self);
        self.text_fields.tap.cancel();
        let action = self.recognizer.reset();
        self.gesture(action, time);
    }

    fn forward_down(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: Duration,
    ) -> TouchOwner {
        let mut under = self.surface_under(pos);
        let client = under.as_ref().and_then(|(surface, _)| surface.client());
        let client = client.map(|client| client.id());
        self.text_fields.tap.down(slot, pos, time, client);
        if self.lock.is_locked() {
            self.send_down(slot, under, pos, time);
            return TouchOwner::App;
        }
        if !self.is_on_keys(pos) {
            self.use_this_monitor();
        }
        if self.press_overview(Holder::Finger(slot), pos) {
            return TouchOwner::Overview;
        }
        let surface = under.as_ref().map(|(surface, _)| surface);
        self.dismiss_popups_outside(surface);
        self.focus_touched_layer(surface);
        if self.dismiss_launcher_outside(surface) {
            // This touch only closes the launcher.
            under = None;
        } else if self.pinch_pip(slot, pos, time) || self.grab_pip(Holder::Finger(slot), pos) {
            return TouchOwner::Pip;
        } else if self.grab_float(Holder::Finger(slot), pos) {
            return TouchOwner::Float;
        } else if self.grab_separator(Holder::Finger(slot), pos) {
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
        let touch = self.touch.clone();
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

    /// Returns whether this press is for the overview.
    fn press_overview(&mut self, holder: Holder, pos: Point<f64, Logical>) -> bool {
        if !self.monitor.overview.is_open() || self.layer_surface_under(&ABOVE, pos).is_some() {
            return false;
        }
        self.focused_layer = None;
        // A press outside an open launcher only closes that.
        if !self.dismiss_launcher_outside(None) {
            let now = self.now();
            self.monitor.overview.press(holder, pos, now);
            let timer = Timer::from_duration(overview::HOLD_TIME);
            let timer = self.loop_handle.insert_source(timer, move |_, _, app| {
                app.monitor.needs_redraw |= app.monitor.overview.hold(holder, app.now());
                TimeoutAction::Drop
            });
            if let Err(err) = timer {
                warn!(%err, "could not time a press");
            }
        }
        true
    }

    /// Returns false if this is not what holds the overview.
    fn drag_overview(&mut self, holder: Holder, mut pos: Point<f64, Logical>) -> bool {
        // The mouse can go on to the next screen, whose windows are at this side as well.
        let last = self.monitor.usable.to_f64().size - Size::from((1.0, 1.0));
        let corner = self.monitor.usable.loc.to_f64();
        pos.x = pos.x.clamp(corner.x, corner.x + last.w.max(0.0));
        pos.y = pos.y.clamp(corner.y, corner.y + last.h.max(0.0));
        let held = self.monitor.overview.drag(holder, pos, self.now());
        self.monitor.needs_redraw |= held;
        held
    }

    /// The mouse wheel or two fingers on a touchpad move the row of windows. Returns false if
    /// there is none under the mouse.
    fn scroll_overview<B: InputBackend>(&mut self, event: &B::PointerAxisEvent) -> bool {
        let at = self.pointer.current_location();
        let speed = self.config.touchpad.scroll_speed;
        self.on(self.pointer_on, |app| {
            if !app.monitor.overview.is_open()
                || app.layer_surface_under(&ABOVE, at - app.origin()).is_some()
            {
                return false;
            }
            for axis in [Axis::Horizontal, Axis::Vertical] {
                if event.source() == AxisSource::Finger {
                    match event.amount(axis) {
                        Some(0.0) => app.monitor.overview.settle(),
                        Some(amount) => app.monitor.overview.scroll(amount * speed),
                        None => {}
                    }
                } else {
                    let steps = event.amount_v120(axis).or(event.amount(axis));
                    let steps = steps.filter(|steps| *steps != 0.0);
                    if let Some(steps) = steps {
                        app.monitor.overview.step(steps.signum());
                    }
                }
            }
            app.monitor.needs_redraw = true;
            true
        })
        .unwrap_or_default()
    }

    fn release_overview(&mut self, holder: Holder) -> bool {
        let now = self.now();
        let Some(outcome) = self.monitor.overview.release(holder, now) else {
            return false;
        };
        self.monitor.needs_redraw = true;
        match outcome {
            Outcome::Nothing => {}
            Outcome::Leave(window) => self.go_to(&window),
            Outcome::Beside(point) => {
                if !self.tap_overview_button(point) {
                    self.go_back_from_overview();
                }
            }
            Outcome::Visit(monitor) => {
                self.leave_overview();
                self.use_monitor(monitor);
            }
            Outcome::Close(window) => self.close_window(&window),
            Outcome::Move(window, monitor, to) => self.move_screenful(&window, monitor, to),
        }
        true
    }

    /// Keys that work in the overview without Super.
    fn overview_key(&self, key: Keysym) -> Option<Shortcut> {
        if !self.monitor.overview.is_open() || self.keyboard.current_focus().is_some() {
            return None;
        }
        Some(match key {
            Keysym::Left => Shortcut::Command(Command::Action(ActionKind::FocusLeft)),
            Keysym::Right => Shortcut::Command(Command::Action(ActionKind::FocusRight)),
            Keysym::Return | Keysym::Escape => Shortcut::Pick,
            _ => return None,
        })
    }

    /// How far a point is along the way that the separator can be dragged, and how far from the
    /// middle of its line.
    fn on_separator(&self, pos: Point<f64, Logical>) -> (f64, f64) {
        let area = self.monitor.usable.to_f64();
        let pos = pos - area.loc;
        if self.monitor.strip.is_stacked() {
            (pos.y, pos.x - area.size.w / 2.0)
        } else {
            (pos.x, pos.y - area.size.h / 2.0)
        }
    }

    /// Start dragging the separator if it is at this point.
    fn grab_separator(&mut self, holder: Holder, pos: Point<f64, Logical>) -> bool {
        if self.monitor.separator_drag.is_some()
            || self.lock.is_locked()
            || !self.monitor.usable.to_f64().contains(pos)
            || self.is_on_pip(pos)
            || self.is_on_float(pos)
            || self.layer_surface_under(&ABOVE, pos).is_some()
        {
            return false;
        }
        let Some(centre) = self.monitor.strip.separator() else {
            return false;
        };
        let (along, across) = self.on_separator(pos);
        let offset = along - centre;
        let (line, handle) = match holder {
            Holder::Finger(_) => (FINGER_REACH, HANDLE_REACH),
            Holder::Mouse => (MOUSE_REACH, HANDLE_MOUSE_REACH),
        };
        let on_handle = offset.abs() <= handle.0 && across.abs() <= handle.1;
        let on_line = offset.abs() <= f64::from(self.config.separator_width) / 2.0 + line;
        if !on_handle && !on_line {
            return false;
        }
        self.report("Separator grabbed");
        self.monitor.separator_drag = Some((holder, offset));
        self.monitor.needs_redraw = true;
        true
    }

    /// Returns false if this is not what holds the separator.
    fn drag_separator(&mut self, holder: Holder, pos: Point<f64, Logical>) -> bool {
        match self.monitor.separator_drag {
            Some((by, offset)) if by == holder => {
                let (along, _) = self.on_separator(pos);
                self.monitor.strip.move_separator(along - offset);
                self.monitor.needs_redraw = true;
                true
            }
            _ => false,
        }
    }

    fn release_separator(&mut self, holder: Holder) -> bool {
        let held = self
            .monitor
            .separator_drag
            .is_some_and(|(by, _)| by == holder);
        if held {
            self.report("Separator released");
            self.monitor.separator_drag = None;
            self.monitor.needs_redraw = true;
        }
        held
    }

    /// Give focus to a window that shares the screen with the focused one when it is touched.
    fn focus_touched_window(&mut self, touched: Option<&WlSurface>) {
        let Some(touched) = touched else { return };
        let root = crate::handlers::surface_root(touched);
        let Some(root) = self.root_window_surface(&root) else {
            return;
        };
        self.focus_touched_pip(&root);
        if let Some(window) = self.window_for(&root).cloned() {
            self.where_window_is(&window, |app| app.focus_touched(&window));
        }
    }

    fn forward_up(&mut self, slot: TouchSlot, time: Duration) {
        let tapped = self.text_fields.tap.up(slot, time);
        if self.release_overview(Holder::Finger(slot))
            || self.release_separator(Holder::Finger(slot))
            || self.release_pip(Holder::Finger(slot))
            || self.release_float(Holder::Finger(slot))
        {
            return;
        }
        let touch = self.touch.clone();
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
        self.text_fields.tap.moved(slot, pos);
        if self.drag_overview(Holder::Finger(slot), pos)
            || self.drag_separator(Holder::Finger(slot), pos)
            || self.drag_pip(Holder::Finger(slot), pos)
            || self.drag_float(Holder::Finger(slot), pos)
        {
            return;
        }
        let under = self.surface_under(pos);
        let touch = self.touch.clone();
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
        let touch = self.touch.clone();
        touch.cancel(self);
        self.text_fields.tap.cancel();
    }

    /// Cancel client touches after the recognizer captures active fingers, keeping
    /// recognizer-tracked bar slots routed to the recognizer instead of inert.
    fn take_over_from_recognizer(&mut self, newest: Option<TouchSlot>, time: Duration) {
        let promoted: Vec<TouchSlot> = self
            .touch_slots
            .iter()
            .filter(|(slot, touch)| {
                touch.owner == TouchOwner::Bar
                    && Some(**slot) != newest
                    && self.recognizer.tracks(slot)
            })
            .map(|(slot, _)| *slot)
            .collect();
        self.nudge_app_touches(newest, time);
        let touch = self.touch.clone();
        touch.cancel(self);
        self.text_fields.tap.cancel();
        for slot in promoted {
            self.set_touch_owner(slot, TouchOwner::Recognizer);
        }
    }

    /// The same for all fingers that are down.
    pub fn take_app_touches(&mut self) {
        let now = self.now();
        self.on(self.tablet, |app| app.nudge_app_touches(None, now));
        let touch = self.touch.clone();
        touch.cancel(self);
        self.text_fields.tap.cancel();
    }

    /// If exactly one other active app/grab touch exists, return its slot and position.
    pub fn other_touch_for_pip(&self, slot: TouchSlot) -> Option<(TouchSlot, Point<f64, Logical>)> {
        let mut others = self
            .touch_slots
            .iter()
            .filter(|(other, touch)| **other != slot && touch.owner.can_pinch_pip());
        match (others.next(), others.next()) {
            (Some((other, touch)), None) => Some((*other, touch.pos)),
            _ => None,
        }
    }

    /// Last known position of an active (non-cancelled, non-problems) touch slot.
    pub fn active_touch_pos(&self, slot: TouchSlot) -> Option<Point<f64, Logical>> {
        self.touch_slots
            .get(&slot)
            .filter(|touch| !matches!(touch.owner, TouchOwner::Cancelled | TouchOwner::Problems))
            .map(|touch| touch.pos)
    }

    /// Update ownership of an already tracked touch slot.
    pub fn set_touch_owner(&mut self, slot: TouchSlot, owner: TouchOwner) {
        if let Some(touch) = self.touch_slots.get_mut(&slot) {
            touch.owner = owner;
        }
    }

    /// Repeat each finger's last position to the app.
    ///
    /// Smithay 0.7 skips `cancel` for fingers with no event since the last
    /// frame, which is the usual case when a finger is resting. This makes sure
    /// each one has an event pending.
    fn nudge_app_touches(&mut self, except: Option<TouchSlot>, time: Duration) {
        let mut to_nudge = Vec::new();
        for (&slot, touch) in &mut self.touch_slots {
            let next_owner = match touch.owner {
                TouchOwner::Bar | TouchOwner::Keyboard => TouchOwner::Cancelled,
                TouchOwner::App
                | TouchOwner::Overview
                | TouchOwner::Separator
                | TouchOwner::Pip
                | TouchOwner::Float => {
                    if Some(slot) == except {
                        continue;
                    }
                    TouchOwner::Recognizer
                }
                TouchOwner::Recognizer | TouchOwner::Problems | TouchOwner::Cancelled => continue,
            };
            touch.owner = next_owner;
            if Some(slot) != except {
                to_nudge.push((slot, touch.pos));
            }
        }
        for (slot, pos) in to_nudge {
            self.forward_motion(slot, pos, time);
            self.release_separator(Holder::Finger(slot));
            self.release_pip(Holder::Finger(slot));
            self.release_float(Holder::Finger(slot));
            self.monitor
                .overview
                .cancel(Holder::Finger(slot), self.now());
        }
    }

    /// Do what fingers on the tablet's screen ask for.
    fn gesture(&mut self, action: GestureEvent, time: Duration) {
        if let Some(report) = self.recognizer.take_report() {
            self.report(&report);
        }
        let place = self.recognizer.place().map(Point::from);
        self.act_on(action, place, time);
    }

    /// `place` is where the fingers are, if they are on the screen.
    fn act_on(&mut self, action: GestureEvent, place: Option<Point<f64, Logical>>, time: Duration) {
        let now = self.now();
        let is_for_this = match &action {
            GestureEvent::Trigger(command) => !leaves_monitor(command),
            GestureEvent::Continuous(_, GesturePhase::Begin { .. }) => true,
            _ => false,
        };
        if is_for_this && !self.lock.is_locked() {
            self.use_this_monitor();
        }
        match action {
            GestureEvent::Hold => {
                self.start_hold_timer();
                return;
            }
            GestureEvent::Release | GestureEvent::ReleaseTap => {
                self.release_held_fingers(action == GestureEvent::ReleaseTap, time);
                return;
            }
            GestureEvent::Trigger(command) => {
                debug!(?command, "gesture");
                match (&command, place) {
                    (Command::Shortcut(shortcut), Some(place)) if !self.lock.is_locked() => {
                        let outcome = self.send_shortcut(shortcut);
                        self.show_shortcut_label(shortcut, outcome, place);
                    }
                    _ => self.run_command(&command),
                }
            }
            // There is nothing to scroll on the lock screen.
            _ if self.lock.is_locked() => return,
            GestureEvent::Continuous(kind, phase) => match (kind, phase) {
                (ContinuousKind::Scroll, GesturePhase::Begin { .. })
                    if self.monitor.overview.is_open() =>
                {
                    self.monitor.overview.swipe_begin();
                }
                (ContinuousKind::Scroll, GesturePhase::Update(dx))
                    if self.monitor.overview.is_swiped() =>
                {
                    self.monitor
                        .overview
                        .swipe_to(dx / self.swipe_per_page(place));
                }
                (ContinuousKind::Scroll, GesturePhase::End { velocity, .. })
                    if self.monitor.overview.is_swiped() =>
                {
                    self.monitor
                        .overview
                        .swipe_end(velocity / self.swipe_per_page(place));
                }
                (ContinuousKind::Scroll, GesturePhase::Cancel)
                    if self.monitor.overview.is_swiped() =>
                {
                    self.monitor.overview.swipe_end(0.0);
                }
                (ContinuousKind::Scroll, GesturePhase::Begin { .. }) => {
                    self.dismiss_popups();
                    self.monitor.strip.drag_begin();
                }
                (ContinuousKind::Scroll, GesturePhase::Update(dx)) => {
                    self.monitor.strip.drag_to(dx)
                }
                (ContinuousKind::Scroll, GesturePhase::End { velocity, .. }) => {
                    self.monitor.strip.drag_end(velocity, now);
                }
                (ContinuousKind::Scroll, GesturePhase::Cancel) => {
                    self.monitor.strip.drag_cancel(now)
                }
                (ContinuousKind::PullPanel, GesturePhase::Begin { anchor }) => {
                    self.begin_bar_gesture(GestureKind::PanelPull, anchor);
                }
                (ContinuousKind::PullPanel, GesturePhase::Update(distance)) => {
                    self.update_bar_gesture(GestureKind::PanelPull, distance);
                }
                (ContinuousKind::PullPanel, GesturePhase::End { velocity, .. }) => {
                    self.end_bar_gesture(GestureKind::PanelPull, velocity);
                }
                (ContinuousKind::PullPanel, GesturePhase::Cancel) => {
                    self.cancel_bar_gesture(GestureKind::PanelPull);
                }
                (ContinuousKind::Previews, GesturePhase::Begin { anchor }) => {
                    self.begin_bar_gesture(GestureKind::Previews, anchor);
                }
                (ContinuousKind::Previews, GesturePhase::Update(distance)) => {
                    self.update_bar_gesture(GestureKind::Previews, distance);
                }
                (ContinuousKind::Previews, GesturePhase::End { .. }) => {
                    self.end_bar_gesture(GestureKind::Previews, 0.0);
                }
                (ContinuousKind::Previews, GesturePhase::Cancel) => {
                    self.cancel_bar_gesture(GestureKind::Previews);
                }
                (ContinuousKind::Pinch(pinch), GesturePhase::Begin { .. }) => {
                    self.begin_overview_pinch(pinch, place.is_some());
                }
                (ContinuousKind::Pinch(_), GesturePhase::Update(part)) => {
                    self.monitor.overview.pinch_to(part);
                }
                (ContinuousKind::Pinch(_), GesturePhase::End { commit, .. }) => {
                    self.end_overview_pinch(commit);
                }
                (ContinuousKind::Pinch(_), GesturePhase::Cancel) => self.end_overview_pinch(false),
            },
            GestureEvent::Swallow | GestureEvent::Forward | GestureEvent::TakeOver => return,
        }
        self.monitor.needs_redraw = true;
    }

    /// How far fingers go for each screenful in the overview. On the screen, the row stays below
    /// them.
    fn swipe_per_page(&self, place: Option<Point<f64, Logical>>) -> f64 {
        match place {
            Some(_) => self.monitor.overview.pitch(),
            None => TOUCHPAD_PAGE,
        }
    }

    /// Give the app the fingers it was not told about while they might have
    /// been a gesture.
    fn release_held_fingers(&mut self, lifted: bool, time: Duration) {
        let fingers = self.recognizer.held();
        for finger in &fingers {
            let landed = finger.landed.into();
            let owner = self.forward_down(finger.slot, landed, time);
            if !lifted {
                self.touch_slots
                    .insert(finger.slot, TrackedTouch { pos: landed, owner });
            }
        }
        self.touch_frame();
        for finger in fingers {
            if lifted {
                self.forward_up(finger.slot, time);
            } else if finger.current != finger.landed {
                let current = finger.current.into();
                if let Some(touch) = self.touch_slots.get_mut(&finger.slot) {
                    touch.pos = current;
                }
                self.forward_motion(finger.slot, current, time);
            }
        }
    }

    fn start_hold_timer(&mut self) {
        if let Some(timer) = self.hold_timer.take() {
            self.loop_handle.remove(timer);
        }
        let started = self.now();
        let timer = Timer::from_duration(HOLD_TIME);
        let timer = self.loop_handle.insert_source(timer, move |_, _, app| {
            app.hold_timer = None;
            let action = app.recognizer.give_up();
            if action == GestureEvent::Release {
                app.on(app.tablet, |app| app.gesture(action, started + HOLD_TIME));
                app.touch_frame();
            }
            TimeoutAction::Drop
        });
        self.hold_timer = timer.ok();
    }

    fn hold_timer_slot(&mut self, on_touchpad: bool) -> &mut Option<RegistrationToken> {
        if on_touchpad {
            &mut self.touchpad_hold_timer
        } else {
            &mut self.touch_hold_timer
        }
    }

    /// Fingers that landed may stay where they are, which can be a gesture as well.
    fn start_long_hold_timer(&mut self, on_touchpad: bool) {
        if let Some(timer) = self.hold_timer_slot(on_touchpad).take() {
            self.loop_handle.remove(timer);
        }
        let recognizer = if on_touchpad {
            &self.touchpad
        } else {
            &self.recognizer
        };
        if !recognizer.may_hold() {
            return;
        }
        let timer = Timer::from_duration(LONG_HOLD);
        let timer = self.loop_handle.insert_source(timer, move |_, _, app| {
            *app.hold_timer_slot(on_touchpad) = None;
            let now = app.now();
            if on_touchpad {
                let action = app.touchpad.held_still();
                app.touchpad_gesture(action, now);
            } else {
                let action = app.recognizer.held_still();
                app.on(app.tablet, |app| app.gesture(action, now));
            }
            TimeoutAction::Drop
        });
        *self.hold_timer_slot(on_touchpad) = timer.ok();
    }

    /// Touching anything that is not part of the app with an open menu closes
    /// the menu. Smithay does this for the mouse but not for touch. Touches
    /// inside the app are left for the app to handle.
    fn dismiss_popups_outside(&mut self, touched: Option<&WlSurface>) {
        let menu = self
            .popup_grab
            .as_ref()
            .and_then(|grab| grab.current_grab());
        let Some(menu) = menu else { return };
        if !touched.is_some_and(|surface| surface.id().same_client_as(&menu.id())) {
            self.dismiss_popups();
        }
    }

    pub fn key(&mut self, code: smithay::input::keyboard::Keycode, state: KeyState, time: u32) {
        if self.lock.is_locked() {
            // Something may have asked for the keys since the last batch of events.
            self.focus_lock_screen();
        }
        self.use_physical_keymap();
        self.use_physical_modifiers();
        let nested = matches!(self.backend, Some(Backend::Winit(_)));
        let keyboard = self.keyboard.clone();
        let shortcut = keyboard.input(
            self,
            code,
            state,
            SERIAL_COUNTER.next_serial(),
            time,
            |app, modifiers, key| {
                if state == KeyState::Released {
                    return match app.suppressed_keys.iter().position(|k| *k == code) {
                        Some(index) => {
                            app.suppressed_keys.swap_remove(index);
                            FilterResult::Intercept(Shortcut::Nothing)
                        }
                        None => FilterResult::Forward,
                    };
                }
                let plain = key.raw_latin_sym_or_raw_current_sym();
                let locked = app.lock.is_locked();
                match shortcut(
                    &app.config.keys,
                    modifiers,
                    key.modified_sym(),
                    plain,
                    nested,
                )
                .or_else(|| app.overview_key(plain?))
                .filter(|shortcut| !locked || shortcut.works_when_locked())
                {
                    Some(shortcut) => {
                        app.suppressed_keys.push(code);
                        FilterResult::Intercept(shortcut)
                    }
                    None => FilterResult::Forward,
                }
            },
        );
        if let Some(shortcut) = shortcut {
            self.run_shortcut(shortcut);
        }
    }

    pub fn run_command(&mut self, command: &Command) {
        if self.lock.is_locked() && !works_when_locked(command) {
            return;
        }
        self.execute_command(command);
    }

    /// Runs a command without checking `works_when_locked`. Callers must enforce
    /// the binding's own lock-screen policy first.
    pub(crate) fn execute_command(&mut self, command: &Command) {
        match command {
            // Handled while the fingers move.
            Command::Action(ActionKind::Scroll) | Command::Action(ActionKind::Previews) => {}
            Command::Action(ActionKind::FocusLeft) => self.move_focus(-1),
            Command::Action(ActionKind::FocusRight) => self.move_focus(1),
            Command::Action(ActionKind::CloseWindow) => {
                // An open launcher is on top, so it goes first.
                if self.dismiss_launcher_outside(None) {
                    return;
                }
                if self.close_pip() {
                    return;
                }
                if let Some(window) = self.focused_window().cloned() {
                    self.close_window(&window);
                }
            }
            Command::Action(ActionKind::Terminal) => {
                let configured = &self.config.terminal;
                self.spawn(self.options.terminal.as_ref().unwrap_or(configured));
            }
            Command::Action(ActionKind::Launcher) if self.config.launcher == ON_BAR => {
                self.toggle_search()
            }
            Command::Action(ActionKind::Launcher) => self.spawn(&self.config.launcher),
            Command::Action(ActionKind::Split) => {
                let now = self.now();
                self.monitor.strip.toggle_split(now);
                self.monitor.needs_redraw = true;
            }
            Command::Action(ActionKind::Float) => {
                if let Some(window) = self.focused_window().cloned() {
                    self.toggle_float(&window);
                }
            }
            Command::Action(ActionKind::PictureInPicture) => self.move_pip_on(),
            Command::Action(ActionKind::Overview) => self.toggle_overview(),
            Command::Action(ActionKind::ControlPanel) => self.toggle_control_panel(),
            Command::Action(ActionKind::NextMonitor) => self.go_to_next_monitor(),
            Command::Action(ActionKind::MoveToMonitor) => self.move_to_next_monitor(),
            Command::Action(ActionKind::Mirror) => self.toggle_mirroring(),
            Command::Action(ActionKind::Rotate) => self.rotate_right(),
            Command::Action(ActionKind::RotationLock) => self.toggle_rotation_lock(),
            Command::Action(ActionKind::OnScreenKeyboard) => self.toggle_on_screen_keyboard(),
            Command::Action(ActionKind::Lock) => self.start_lock_program(),
            Command::Action(ActionKind::Sleep) => self.ask_logind("Suspend"),
            // It would not show on the lock screen, and only tap-shell has one.
            Command::Action(ActionKind::PowerMenu)
                if self.lock.is_locked() || !self.toggle_power_menu() =>
            {
                self.ask_logind("Suspend");
            }
            Command::Action(ActionKind::PowerMenu) => {}
            Command::Action(ActionKind::ScreenOff) => self.switch_screen(false),
            Command::Action(ActionKind::PowerOff) => self.ask_logind("PowerOff"),
            Command::Action(ActionKind::Quit) => self.quit(),
            Command::Shortcut(shortcut) => {
                self.send_shortcut(shortcut);
            }
            Command::Run(command) => self.spawn(command),
        }
    }

    pub fn run_shortcut(&mut self, shortcut: Shortcut) {
        match shortcut {
            Shortcut::Command(command) => self.run_command(&command),
            Shortcut::Bound(command, true) => self.execute_command(&command),
            Shortcut::Bound(command, false) => self.run_command(&command),
            Shortcut::SwitchVt(vt) => {
                if let Some(Backend::Tty(tty)) = &mut self.backend {
                    if let Err(err) = tty.session.change_vt(vt) {
                        warn!(%err, vt, "could not switch virtual terminal");
                    }
                }
            }
            Shortcut::Pick => self.go_back_from_overview(),
            Shortcut::Nothing => {}
        }
    }
}

/// Look up a key press in `bindings`. Shortcuts that use Super (without Alt)
/// use Alt when running in a window, because the host desktop usually keeps
/// Super for itself.
pub fn shortcut(
    bindings: &KeyBindings,
    modifiers: &ModifiersState,
    modified: Keysym,
    plain: Option<Keysym>,
    nested: bool,
) -> Option<Shortcut> {
    // xkb turns Ctrl+Alt+F1 to F12 into these.
    let vt = modified.raw().wrapping_sub(keysyms::KEY_XF86Switch_VT_1);
    if vt < 12 {
        return Some(Shortcut::SwitchVt(vt as i32 + 1));
    }
    let binding = bindings
        .iter()
        .find(|binding| matches_binding(binding, modifiers, modified, plain, nested))?;
    Some(Shortcut::Bound(
        binding.command.clone(),
        binding.when_locked,
    ))
}

fn matches_binding(
    binding: &KeyBinding,
    modifiers: &ModifiersState,
    modified: Keysym,
    plain: Option<Keysym>,
    nested: bool,
) -> bool {
    let keys = binding.keys;
    let swap_super = nested && keys.holds(Modifier::Super) && !keys.holds(Modifier::Alt);
    let want_ctrl = keys.holds(Modifier::Ctrl);
    let want_shift = keys.holds(Modifier::Shift);
    let want_alt = keys.holds(Modifier::Alt) || swap_super;
    let want_logo = keys.holds(Modifier::Super) && !swap_super;
    if modifiers.ctrl != want_ctrl
        || modifiers.shift != want_shift
        || modifiers.alt != want_alt
        || modifiers.logo != want_logo
    {
        return false;
    }
    plain == Some(keys.key) || modified == keys.key
}

fn micros(time: u64) -> Duration {
    Duration::from_micros(time)
}

/// Wayland timestamps are 32-bit milliseconds and are allowed to wrap.
fn millis(time: Duration) -> u32 {
    time.as_millis() as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    const NONE: ModifiersState = ModifiersState {
        ctrl: false,
        alt: false,
        shift: false,
        caps_lock: false,
        logo: false,
        num_lock: false,
        iso_level3_shift: false,
        iso_level5_shift: false,
        serialized: smithay::input::keyboard::SerializedMods {
            depressed: 0,
            latched: 0,
            locked: 0,
            layout_effective: 0,
        },
    };

    #[test]
    fn super_drives_shortcuts_on_the_tablet_and_alt_when_nested() {
        let bindings = Config::default().keys;
        let logo = ModifiersState { logo: true, ..NONE };
        let alt = ModifiersState { alt: true, ..NONE };
        let left = |m: &ModifiersState, nested| {
            shortcut(&bindings, m, Keysym::Left, Some(Keysym::Left), nested)
        };
        assert_eq!(
            left(&logo, false),
            Some(Shortcut::Bound(
                Command::Action(ActionKind::FocusLeft),
                false
            ))
        );
        assert_eq!(left(&alt, false), None);
        assert_eq!(
            left(&alt, true),
            Some(Shortcut::Bound(
                Command::Action(ActionKind::FocusLeft),
                false
            ))
        );
        assert_eq!(left(&NONE, false), None);
    }

    #[test]
    fn vt_switch_keys_are_recognised() {
        let bindings = Config::default().keys;
        let key = Keysym::new(keysyms::KEY_XF86Switch_VT_3);
        assert_eq!(
            shortcut(&bindings, &NONE, key, None, false),
            Some(Shortcut::SwitchVt(3))
        );
        assert_eq!(
            shortcut(&bindings, &NONE, Keysym::a, Some(Keysym::a), false),
            None
        );
    }

    #[test]
    fn volume_keys_match_and_work_while_locked() {
        let bindings = Config::default().keys;
        let up = shortcut(
            &bindings,
            &NONE,
            Keysym::XF86_AudioRaiseVolume,
            Some(Keysym::XF86_AudioRaiseVolume),
            false,
        );
        assert!(matches!(up, Some(Shortcut::Bound(Command::Run(_), true))));
    }

    #[test]
    fn custom_bindings_override_defaults() {
        let (config, problems) = Config::parse(
            "[[key]]\nkeys = 'Super+Left'\naction = 'none'\n\
             [[key]]\nkeys = 'Super+Shift+Left'\naction = 'focus-left'\n\
             [[key]]\nkeys = 'Volume up'\nrun = 'echo up'\nwhen-locked = false",
        );
        assert_eq!(problems, Vec::<String>::new());
        let logo = ModifiersState { logo: true, ..NONE };
        let logo_shift = ModifiersState {
            logo: true,
            shift: true,
            ..NONE
        };
        assert_eq!(
            shortcut(&config.keys, &logo, Keysym::Left, Some(Keysym::Left), false),
            None
        );
        assert_eq!(
            shortcut(
                &config.keys,
                &logo_shift,
                Keysym::Left,
                Some(Keysym::Left),
                false
            ),
            Some(Shortcut::Bound(
                Command::Action(ActionKind::FocusLeft),
                false
            ))
        );
        assert_eq!(
            shortcut(
                &config.keys,
                &NONE,
                Keysym::XF86_AudioRaiseVolume,
                None,
                false
            ),
            Some(Shortcut::Bound(Command::Run("echo up".into()), false))
        );
    }

    fn test_app() -> (smithay::reexports::calloop::EventLoop<'static, App>, App) {
        use std::sync::OnceLock;
        static RUNTIME_DIR: OnceLock<std::path::PathBuf> = OnceLock::new();
        if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
            let dir = RUNTIME_DIR
                .get_or_init(|| {
                    let dir = tempfile::tempdir().unwrap().keep();
                    std::env::set_var("XDG_RUNTIME_DIR", &dir);
                    dir
                })
                .clone();
            let _ = dir;
        }
        let event_loop = smithay::reexports::calloop::EventLoop::try_new().unwrap();
        let app = App::new(&event_loop, crate::state::Options::default()).unwrap();
        (event_loop, app)
    }

    #[test]
    fn hold_timers_are_independent_per_source() {
        let (_event_loop, mut app) = test_app();
        app.touchpad.set_has_panel(true);
        app.recognizer.set_has_panel(true);

        app.touchpad.touchpad_begin(3, false, Duration::ZERO);
        assert!(app.touchpad.may_hold());
        app.start_long_hold_timer(true);
        assert!(app.touchpad_hold_timer.is_some());
        assert!(app.touch_hold_timer.is_none());

        for i in 0..3 {
            app.recognizer.down(
                TouchSlot::from(Some(i)),
                (100.0 * f64::from(i), 100.0),
                Duration::ZERO,
            );
        }
        assert!(app.recognizer.may_hold());
        app.start_long_hold_timer(false);
        assert!(app.touch_hold_timer.is_some());
        assert!(app.touchpad_hold_timer.is_some());

        // Clearing one source's timer leaves the other running.
        app.recognizer.reset();
        app.start_long_hold_timer(false);
        assert!(app.touch_hold_timer.is_none());
        assert!(app.touchpad_hold_timer.is_some());

        app.touchpad.reset();
        app.start_long_hold_timer(true);
        assert!(app.touchpad_hold_timer.is_none());
    }

    #[test]
    fn cancel_app_touches_marks_shell_slots_cancelled_and_ignores_motion() {
        let (_event_loop, mut app) = test_app();
        app.monitor.usable = smithay::utils::Rectangle::from_size((1000, 600).into());
        app.monitor.strip.resize((1000, 600), false);
        app.recognizer.set_screen(1000.0, 600.0);
        for owner in [TouchOwner::Keyboard, TouchOwner::Bar] {
            app.touch_slots.clear();
            app.recognizer.reset();
            let shell = TouchSlot::from(Some(0));
            let newest = TouchSlot::from(Some(3));

            app.touch_slots.insert(
                shell,
                TrackedTouch {
                    pos: Point::from((10.0, 10.0)),
                    owner,
                },
            );
            app.monitor.separator_drag = Some((Holder::Finger(shell), 0.0));
            app.cancel_app_touches(newest, Duration::from_millis(10));
            assert_eq!(
                app.touch_slots.get(&shell).map(|t| t.owner),
                Some(TouchOwner::Cancelled)
            );
            assert!(app.monitor.separator_drag.is_none());

            // Subsequent motion on a cancelled bar/keyboard slot must not forward to
            // the app (separator drag stays untouched) or into the recognizer.
            app.monitor.separator_drag = Some((Holder::Finger(shell), 0.0));
            let before_pos = app.monitor.strip.position();
            app.finger_moved(
                shell,
                Point::from((500.0, 100.0)),
                Duration::from_millis(15),
            );
            assert_eq!(app.monitor.strip.position(), before_pos);
            assert!(!app.recognizer.is_captured());
            assert_eq!(
                app.monitor.separator_drag,
                Some((Holder::Finger(shell), 0.0))
            );
            app.monitor.separator_drag = None;

            // Even with a 3-finger scroll active, moving the cancelled slot does not
            // enter recognizer.motion or record velocity samples.
            for i in 1..=3 {
                let slot = TouchSlot::from(Some(i));
                app.finger_down(
                    slot,
                    Point::from((100.0 * f64::from(i), 200.0)),
                    Duration::from_millis(20),
                );
            }
            for i in 1..=3 {
                let slot = TouchSlot::from(Some(i));
                app.finger_moved(
                    slot,
                    Point::from((100.0 * f64::from(i) + 40.0, 200.0)),
                    Duration::from_millis(30),
                );
            }
            let scroll_pos = app.monitor.strip.position();
            app.finger_moved(
                shell,
                Point::from((900.0, 200.0)),
                Duration::from_millis(40),
            );
            assert_eq!(app.monitor.strip.position(), scroll_pos);
            assert!(app.recognizer.is_captured());

            app.finger_up(shell, Duration::from_millis(50));
            assert!(!app.touch_slots.contains_key(&shell));
            assert!(app.recognizer.is_captured());
            assert_eq!(
                app.recognizer.up(shell, Duration::from_millis(55)),
                GestureEvent::Swallow
            );

            // Even if a bar/keyboard slot equals `except`, it is marked Cancelled without nudging.
            app.touch_slots.insert(
                newest,
                TrackedTouch {
                    pos: Point::from((20.0, 20.0)),
                    owner,
                },
            );
            app.monitor.separator_drag = Some((Holder::Finger(newest), 0.0));
            app.cancel_app_touches(newest, Duration::from_millis(60));
            assert_eq!(
                app.touch_slots.get(&newest).map(|t| t.owner),
                Some(TouchOwner::Cancelled)
            );
            assert_eq!(
                app.monitor.separator_drag,
                Some((Holder::Finger(newest), 0.0))
            );
            app.monitor.separator_drag = None;
        }
    }

    #[test]
    fn touch_owner_helpers_filter_non_app_and_cancelled_slots() {
        let (_event_loop, mut app) = test_app();
        let app_slot = TouchSlot::from(Some(0));
        let bar_slot = TouchSlot::from(Some(1));
        let kbd_slot = TouchSlot::from(Some(2));
        let cancelled_slot = TouchSlot::from(Some(3));
        let incoming = TouchSlot::from(Some(4));

        app.touch_slots.insert(
            app_slot,
            TrackedTouch {
                pos: Point::from((50.0, 60.0)),
                owner: TouchOwner::App,
            },
        );
        app.touch_slots.insert(
            bar_slot,
            TrackedTouch {
                pos: Point::from((10.0, 590.0)),
                owner: TouchOwner::Bar,
            },
        );
        app.touch_slots.insert(
            kbd_slot,
            TrackedTouch {
                pos: Point::from((20.0, 500.0)),
                owner: TouchOwner::Keyboard,
            },
        );
        app.touch_slots.insert(
            cancelled_slot,
            TrackedTouch {
                pos: Point::from((30.0, 30.0)),
                owner: TouchOwner::Cancelled,
            },
        );

        assert_eq!(
            app.other_touch_for_pip(incoming),
            Some((app_slot, Point::from((50.0, 60.0))))
        );
        assert_eq!(
            app.active_touch_pos(app_slot),
            Some(Point::from((50.0, 60.0)))
        );
        assert_eq!(app.active_touch_pos(cancelled_slot), None);

        app.set_touch_owner(app_slot, TouchOwner::Pip);
        assert_eq!(
            app.touch_slots.get(&app_slot).map(|t| t.owner),
            Some(TouchOwner::Pip)
        );
    }

    #[test]
    fn app_slot_taken_over_by_three_fingers_keeps_driving_recognizer_only() {
        let (_event_loop, mut app) = test_app();
        app.recognizer.set_screen(1000.0, 600.0);
        let slots = [
            TouchSlot::from(Some(0)),
            TouchSlot::from(Some(1)),
            TouchSlot::from(Some(2)),
        ];
        app.finger_down(
            slots[0],
            Point::from((100.0, 100.0)),
            Duration::from_millis(0),
        );
        app.finger_down(
            slots[1],
            Point::from((200.0, 100.0)),
            Duration::from_millis(0),
        );
        assert_eq!(
            app.touch_slots.get(&slots[0]).map(|t| t.owner),
            Some(TouchOwner::App)
        );
        app.finger_down(
            slots[2],
            Point::from((300.0, 100.0)),
            Duration::from_millis(0),
        );
        for slot in slots {
            assert_eq!(
                app.touch_slots.get(&slot).map(|t| t.owner),
                Some(TouchOwner::Recognizer)
            );
        }
        // Motion still flows through recognizer without calling forward_motion.
        app.monitor.separator_drag = Some((Holder::Finger(slots[0]), 0.0));
        for slot in slots {
            app.finger_moved(slot, Point::from((140.0, 100.0)), Duration::from_millis(10));
        }
        assert!(app.recognizer.is_captured());
        assert_eq!(
            app.monitor.separator_drag,
            Some((Holder::Finger(slots[0]), 0.0))
        );
    }

    #[test]
    fn bar_slot_takeover_promotes_tracked_bar_slots_only() {
        let (_event_loop, mut app) = test_app();
        app.monitor.usable = smithay::utils::Rectangle::from_size((1000, 556).into());
        app.recognizer.set_screen(1000.0, 600.0);

        let bar_slot = TouchSlot::from(Some(0));
        let kbd_slot = TouchSlot::from(Some(1));
        let untracked_bar = TouchSlot::from(Some(2));
        app.touch_slots.insert(
            bar_slot,
            TrackedTouch {
                pos: Point::from((500.0, 570.0)),
                owner: TouchOwner::Bar,
            },
        );
        app.touch_slots.insert(
            kbd_slot,
            TrackedTouch {
                pos: Point::from((200.0, 500.0)),
                owner: TouchOwner::Keyboard,
            },
        );
        app.touch_slots.insert(
            untracked_bar,
            TrackedTouch {
                pos: Point::from((700.0, 570.0)),
                owner: TouchOwner::Bar,
            },
        );
        assert_eq!(
            app.recognizer
                .down_on_bar(bar_slot, (500.0, 570.0), Duration::from_millis(0), true),
            GestureEvent::Forward
        );
        assert!(!app.recognizer.is_captured());

        // Swiping up past HOLD_SLOP captures the bar slot and promotes only tracked Bar slots.
        app.finger_moved(
            bar_slot,
            Point::from((500.0, 540.0)),
            Duration::from_millis(10),
        );
        assert!(app.recognizer.is_captured());
        assert_eq!(
            app.touch_slots.get(&bar_slot).map(|t| t.owner),
            Some(TouchOwner::Recognizer)
        );
        assert_eq!(
            app.touch_slots.get(&kbd_slot).map(|t| t.owner),
            Some(TouchOwner::Cancelled)
        );
        assert_eq!(
            app.touch_slots.get(&untracked_bar).map(|t| t.owner),
            Some(TouchOwner::Cancelled)
        );

        app.finger_moved(
            bar_slot,
            Point::from((500.0, 480.0)),
            Duration::from_millis(20),
        );
        app.finger_up(bar_slot, Duration::from_millis(30));
        assert!(!app.touch_slots.contains_key(&bar_slot));
        assert!(!app.recognizer.is_captured());
    }
}
