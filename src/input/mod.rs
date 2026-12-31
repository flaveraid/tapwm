//! Routes input from any backend to gestures, shortcuts or the focused app.

mod dispatch;
mod grabs;

pub use dispatch::shortcut;

use std::{collections::HashMap, error::Error, time::Duration};

use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, GestureBeginEvent,
        GestureEndEvent, GesturePinchUpdateEvent, GestureSwipeUpdateEvent, InputBackend,
        InputEvent, KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent,
        PointerMotionEvent, TouchEvent, TouchSlot,
    },
    input::{
        keyboard::{KeyboardHandle, Keycode, XkbConfig},
        pointer::{AxisFrame, ButtonEvent, MotionEvent, PointerHandle, RelativeMotionEvent},
        touch::{DownEvent, MotionEvent as TouchMotion, TouchHandle, UpEvent},
        Seat, SeatState,
    },
    reexports::{
        calloop::RegistrationToken,
        wayland_server::{protocol::wl_surface::WlSurface, DisplayHandle, Resource},
    },
    utils::{Logical, Point, SERIAL_COUNTER},
};
use tracing::debug;

use crate::{
    config::{ActionKind, Command, Gestures},
    gesture::{GestureEvent, Recognizer},
    monitors::{Monitor, MonitorId},
    state::App,
    touches::Touches,
};

/// How far from the separator's line it can be grabbed. This takes a little from
/// the apps on both sides, so it is no more than needed. A mouse is precise.
pub(super) const FINGER_REACH: f64 = 8.0;
pub(super) const MOUSE_REACH: f64 = 3.0;
/// How far three fingers on a touchpad go for each screenful in the overview, before the swipe
/// speed of the settings.
pub(super) const TOUCHPAD_PAGE: f64 = 200.0;
/// The handle in the middle is easier to hit: distance from its centre.
pub(super) const HANDLE_REACH: (f64, f64) = (20.0, 60.0);
pub(super) const HANDLE_MOUSE_REACH: (f64, f64) = (6.0, 34.0);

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

/// What fingers, the mouse, the touchpad and the keyboard are doing.
pub struct Input {
    pub seat: Seat<App>,
    pub keyboard: KeyboardHandle<App>,
    pub pointer: PointerHandle<App>,
    pub touch: TouchHandle<App>,

    /// Tells gestures on the touchscreen from touches that are for apps.
    recognizer: Recognizer<TouchSlot>,
    /// The same for swipes on a touchpad.
    touchpad: Recognizer<TouchSlot>,
    /// The screen that a swipe on a touchpad is for.
    touchpad_on: MonitorId,
    /// Runs out when fingers have been held back from the app for too long.
    hold_timer: Option<RegistrationToken>,
    /// These run out when fingers have stayed where they are for long enough to be a gesture.
    touchscreen_hold_timer: Option<RegistrationToken>,
    touchpad_hold_timer: Option<RegistrationToken>,

    /// The fingers on the touchscreen, and which subsystem owns each one.
    slots: HashMap<TouchSlot, TrackedTouch>,
    /// The dots that show where fingers are.
    pub touches: Touches,

    /// Where the surface under the mouse pointer began when it was last told about that.
    pointer_corner: Option<Point<f64, Logical>>,
    /// The screen that the pointer was on when a button was pressed, until that is let go.
    pub pressed_on: Option<MonitorId>,
    /// Keys whose press was a shortcut, so the release is not sent to the app.
    suppressed_keys: Vec<Keycode>,
}

impl Input {
    /// Offer programs a seat with a keyboard, a mouse and a touchscreen.
    pub fn new(
        display: &DisplayHandle,
        seats: &mut SeatState<App>,
        gestures: &Gestures,
    ) -> Result<Self, Box<dyn Error>> {
        let mut seat = seats.new_wl_seat(display, "seat0");
        Ok(Self {
            // An empty config makes xkbcommon read the usual XKB_DEFAULT_* variables.
            keyboard: seat.add_keyboard(XkbConfig::default(), 400, 30)?,
            pointer: seat.add_pointer(),
            touch: seat.add_touch(),
            seat,
            recognizer: Recognizer::new(gestures.clone()),
            touchpad: Recognizer::touchpad(gestures.clone()),
            touchpad_on: 0,
            hold_timer: None,
            touchscreen_hold_timer: None,
            touchpad_hold_timer: None,
            slots: HashMap::new(),
            touches: Touches::default(),
            pointer_corner: None,
            pressed_on: None,
            suppressed_keys: Vec::new(),
        })
    }

    pub fn set_gestures(&mut self, gestures: &Gestures) {
        self.recognizer.set_gestures(gestures.clone());
        self.touchpad.set_gestures(gestures.clone());
    }

    /// The size of the screen that fingers touch.
    pub fn set_screen(&mut self, width: f64, height: f64) {
        self.recognizer.set_screen(width, height);
    }

    fn recognizer_for(&self, on_touchpad: bool) -> &Recognizer<TouchSlot> {
        if on_touchpad {
            &self.touchpad
        } else {
            &self.recognizer
        }
    }

    fn long_hold_timer(&mut self, on_touchpad: bool) -> &mut Option<RegistrationToken> {
        if on_touchpad {
            &mut self.touchpad_hold_timer
        } else {
            &mut self.touchscreen_hold_timer
        }
    }

    /// Whether the press of this key was a shortcut, and it is still down.
    pub fn is_suppressed(&self, key: Keycode) -> bool {
        self.suppressed_keys.contains(&key)
    }

    /// The same for a key that was let go, which ends that.
    fn take_suppressed(&mut self, key: Keycode) -> bool {
        let index = self.suppressed_keys.iter().position(|k| *k == key);
        index.map(|i| self.suppressed_keys.swap_remove(i)).is_some()
    }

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
    pub fn process_input<B: InputBackend>(&mut self, event: InputEvent<B>) {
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
                    AxisSource::Finger => self.settings.config.touchpad.scroll_speed,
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
                let pointer = self.input.pointer.clone();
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
                if self.input.recognizer.is_captured() {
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
        &self,
        event: &impl AbsolutePositionEvent<B>,
    ) -> Point<f64, Logical> {
        self.monitors
            .tablet()
            .from_panel(|size| event.position_transformed(size))
    }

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

    /// The surface under the mouse pointer, and where that starts, as the pointer has it.
    fn surface_under_pointer(
        &self,
        pos: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let monitor = self.monitors.with_pointer();
        let (surface, corner) = self.surface_under(monitor, pos - monitor.origin())?;
        Some((surface, corner + monitor.origin()))
    }

    pub fn pointer_button(&mut self, button: u32, state: ButtonState, time: u32) {
        let pressed = state == ButtonState::Pressed;
        let under_pointer = self.monitors.with_pointer().id;
        // Letting go is for the screen where it began.
        let id = if pressed {
            self.input.pressed_on = Some(under_pointer);
            under_pointer
        } else {
            self.input.pressed_on.take().unwrap_or(under_pointer)
        };
        if let Some(monitor) = self.monitors.get(id) {
            let at = self.input.pointer.current_location() - monitor.origin();
            if pressed && !self.is_on_keys(monitor, at) {
                self.monitors.use_one(id);
            }
            if self.take_button(id, pressed, at) {
                return;
            }
        }
        self.refresh_pointer_focus();
        let pointer = self.input.pointer.clone();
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

    /// Whether a mouse button is for tapwm and not for an app on this screen.
    fn take_button(&mut self, id: MonitorId, pressed: bool, at: Point<f64, Logical>) -> bool {
        let mouse = Holder::Mouse;
        if pressed {
            self.press_problems(id, mouse, at)
                || self.press_overview(id, mouse, at)
                || self.grab_float(id, mouse, at)
                || self.grab_separator(id, mouse, at)
        } else {
            self.release_problems(mouse)
                || self.release_overview(id, mouse)
                || self.release_separator(id, mouse)
                // If the app asked for this, it knows about the button.
                || (self.release_float(id, mouse) && !self.input.pointer.is_grabbed())
        }
    }

    /// Whether there is an on-screen keyboard at this point of a screen.
    pub fn is_on_keys(&self, monitor: &Monitor, pos: Point<f64, Logical>) -> bool {
        self.surface_under(monitor, pos)
            .is_some_and(|(surface, _)| self.is_on_screen_keyboard(&surface))
    }

    /// Move the mouse pointer from where it is.
    pub fn move_pointer(&mut self, event: &RelativeMotionEvent) {
        let pos = self.lead_pointer(self.input.pointer.current_location() + event.delta);
        let under = self.surface_under_pointer(pos);
        let pointer = self.input.pointer.clone();
        pointer.relative_motion(self, under, event);
        self.pointer_moved(pos, (event.utime / 1000) as u32);
    }

    fn pointer_moved(&mut self, pos: Point<f64, Logical>, time: u32) {
        // What is held stays on its screen.
        let held_on = self.input.pressed_on;
        let held_on = held_on.unwrap_or_else(|| self.monitors.with_pointer().id);
        let now = self.now();
        let is_held = self.monitors.get_mut(held_on).is_some_and(|monitor| {
            let pos = pos - monitor.origin();
            monitor.drag_held(Holder::Mouse, pos, now)
        });
        let under = if is_held {
            None
        } else {
            self.surface_under_pointer(pos)
        };
        self.input.pointer_corner = under.as_ref().map(|(_, corner)| *corner);
        let pointer = self.input.pointer.clone();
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
        let pos = self.input.pointer.current_location();
        let under = self.surface_under_pointer(pos);
        let surface = under.as_ref().map(|(surface, _)| surface);
        let pointer = self.input.pointer.clone();
        // While a button is held, the app it was pressed in keeps the pointer.
        if pointer.is_grabbed() {
            return;
        }
        let corner = under.as_ref().map(|(_, corner)| *corner);
        if pointer.current_focus().as_ref() == surface {
            let is_panel = surface.is_some_and(|surface| self.layer_of(surface).is_some());
            if corner == self.input.pointer_corner || !is_panel {
                return;
            }
        }
        self.input.pointer_corner = corner;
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
            self.monitors.with_pointer_mut().needs_redraw = true;
        }
        self.cursor.visible = visible;
    }

    /// Returns whether the screen was off. What woke it should then do nothing else,
    /// because nobody can see what they would be pressing.
    pub(super) fn wake_screen(&mut self) -> bool {
        let was_off = self.screen.is_off();
        self.switch_screen(true);
        was_off
    }

    /// A finger landed on the tablet's screen.
    pub fn touch_down(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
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
        self.text_fields.tap.down(slot, pos, time, client);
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

    /// Give focus to a window that shares the screen with the focused one when it is touched.
    pub(super) fn focus_touched_window(&mut self, touched: Option<&WlSurface>) {
        let Some(touched) = touched else { return };
        let root = crate::handlers::surface_root(touched);
        let Some(root) = self.root_window_surface(&root) else {
            return;
        };
        if let Some(window) = self.window_for(&root).cloned() {
            if let Some(monitor) = self.monitors.holding_mut(&window) {
                monitor.focus_touched(&window);
            }
        }
    }

    fn forward_up(&mut self, slot: TouchSlot, time: Duration) {
        let tapped = self.text_fields.tap.up(slot, time);
        let tablet = self.monitors.tablet().id;
        if self.release_overview(tablet, Holder::Finger(slot))
            || self.release_separator(tablet, Holder::Finger(slot))
            || self.release_float(tablet, Holder::Finger(slot))
        {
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
        self.text_fields.tap.moved(slot, pos);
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

fn micros(time: u64) -> Duration {
    Duration::from_micros(time)
}

/// Wayland timestamps are 32-bit milliseconds and are allowed to wrap.
fn millis(time: Duration) -> u32 {
    time.as_millis() as u32
}

#[cfg(test)]
mod tests {
    use smithay::input::keyboard::{keysyms, Keysym, ModifiersState};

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
        let app = App::new(&event_loop, crate::settings::Options::default()).unwrap();
        (event_loop, app)
    }

    #[test]
    fn hold_timers_are_independent_per_source() {
        let (_event_loop, mut app) = test_app();
        app.input.touchpad.set_has_panel(true);
        app.input.recognizer.set_has_panel(true);

        app.input.touchpad.touchpad_begin(3, false, Duration::ZERO);
        assert!(app.input.touchpad.may_hold());
        app.start_long_hold_timer(true);
        assert!(app.input.touchpad_hold_timer.is_some());
        assert!(app.input.touchscreen_hold_timer.is_none());

        for i in 0..3 {
            app.input.recognizer.down(
                TouchSlot::from(Some(i)),
                (100.0 * f64::from(i), 100.0),
                Duration::ZERO,
            );
        }
        assert!(app.input.recognizer.may_hold());
        app.start_long_hold_timer(false);
        assert!(app.input.touchscreen_hold_timer.is_some());
        assert!(app.input.touchpad_hold_timer.is_some());

        // Clearing one source's timer leaves the other running.
        app.input.recognizer.reset();
        app.start_long_hold_timer(false);
        assert!(app.input.touchscreen_hold_timer.is_none());
        assert!(app.input.touchpad_hold_timer.is_some());

        app.input.touchpad.reset();
        app.start_long_hold_timer(true);
        assert!(app.input.touchpad_hold_timer.is_none());
    }

    #[test]
    fn cancel_app_touches_marks_shell_slots_cancelled_and_ignores_motion() {
        let (_event_loop, mut app) = test_app();
        app.monitors.tablet_mut().usable = smithay::utils::Rectangle::from_size((1000, 600).into());
        app.monitors.tablet_mut().strip.resize((1000, 600), false);
        app.input.recognizer.set_screen(1000.0, 600.0);
        for owner in [TouchOwner::Keyboard, TouchOwner::Bar] {
            app.input.slots.clear();
            app.input.recognizer.reset();
            let shell = TouchSlot::from(Some(0));
            let newest = TouchSlot::from(Some(3));

            app.input.slots.insert(
                shell,
                TrackedTouch {
                    pos: Point::from((10.0, 10.0)),
                    owner,
                },
            );
            app.monitors.tablet_mut().separator_drag = Some((Holder::Finger(shell), 0.0));
            app.cancel_app_touches(newest, Duration::from_millis(10));
            assert_eq!(
                app.input.slots.get(&shell).map(|t| t.owner),
                Some(TouchOwner::Cancelled)
            );
            assert!(app.monitors.tablet().separator_drag.is_none());

            // Subsequent motion on a cancelled bar/keyboard slot must not forward to
            // the app (separator drag stays untouched) or into the recognizer.
            app.monitors.tablet_mut().separator_drag = Some((Holder::Finger(shell), 0.0));
            let before_pos = app.monitors.tablet().strip.position();
            app.touch_motion(
                shell,
                Point::from((500.0, 100.0)),
                Duration::from_millis(15),
            );
            assert_eq!(app.monitors.tablet().strip.position(), before_pos);
            assert!(!app.input.recognizer.is_captured());
            assert_eq!(
                app.monitors.tablet().separator_drag,
                Some((Holder::Finger(shell), 0.0))
            );
            app.monitors.tablet_mut().separator_drag = None;

            // Even with a 3-finger scroll active, moving the cancelled slot does not
            // enter recognizer.motion or record velocity samples.
            for i in 1..=3 {
                let slot = TouchSlot::from(Some(i));
                app.touch_down(
                    slot,
                    Point::from((100.0 * f64::from(i), 200.0)),
                    Duration::from_millis(20),
                );
            }
            for i in 1..=3 {
                let slot = TouchSlot::from(Some(i));
                app.touch_motion(
                    slot,
                    Point::from((100.0 * f64::from(i) + 40.0, 200.0)),
                    Duration::from_millis(30),
                );
            }
            let scroll_pos = app.monitors.tablet().strip.position();
            app.touch_motion(
                shell,
                Point::from((900.0, 200.0)),
                Duration::from_millis(40),
            );
            assert_eq!(app.monitors.tablet().strip.position(), scroll_pos);
            assert!(app.input.recognizer.is_captured());

            app.touch_up(shell, Duration::from_millis(50));
            assert!(!app.input.slots.contains_key(&shell));
            assert!(app.input.recognizer.is_captured());
            assert_eq!(
                app.input.recognizer.up(shell, Duration::from_millis(55)),
                GestureEvent::Swallow
            );

            // Even if a bar/keyboard slot equals `except`, it is marked Cancelled without nudging.
            app.input.slots.insert(
                newest,
                TrackedTouch {
                    pos: Point::from((20.0, 20.0)),
                    owner,
                },
            );
            app.monitors.tablet_mut().separator_drag = Some((Holder::Finger(newest), 0.0));
            app.cancel_app_touches(newest, Duration::from_millis(60));
            assert_eq!(
                app.input.slots.get(&newest).map(|t| t.owner),
                Some(TouchOwner::Cancelled)
            );
            assert_eq!(
                app.monitors.tablet().separator_drag,
                Some((Holder::Finger(newest), 0.0))
            );
            app.monitors.tablet_mut().separator_drag = None;
        }
    }

    #[test]
    fn touch_owner_helpers_filter_non_app_and_cancelled_slots() {
        let (_event_loop, mut app) = test_app();
        let app_slot = TouchSlot::from(Some(0));
        let cancelled_slot = TouchSlot::from(Some(3));

        app.input.slots.insert(
            app_slot,
            TrackedTouch {
                pos: Point::from((50.0, 60.0)),
                owner: TouchOwner::App,
            },
        );
        app.input.slots.insert(
            cancelled_slot,
            TrackedTouch {
                pos: Point::from((30.0, 30.0)),
                owner: TouchOwner::Cancelled,
            },
        );

        assert_eq!(
            app.input.active_touch_pos(app_slot),
            Some(Point::from((50.0, 60.0)))
        );
        assert_eq!(app.input.active_touch_pos(cancelled_slot), None);

        app.input.set_touch_owner(app_slot, TouchOwner::Float);
        assert_eq!(
            app.input.slots.get(&app_slot).map(|t| t.owner),
            Some(TouchOwner::Float)
        );
    }

    #[test]
    fn app_slot_taken_over_by_three_fingers_keeps_driving_recognizer_only() {
        let (_event_loop, mut app) = test_app();
        app.input.recognizer.set_screen(1000.0, 600.0);
        let slots = [
            TouchSlot::from(Some(0)),
            TouchSlot::from(Some(1)),
            TouchSlot::from(Some(2)),
        ];
        app.touch_down(
            slots[0],
            Point::from((100.0, 100.0)),
            Duration::from_millis(0),
        );
        app.touch_down(
            slots[1],
            Point::from((200.0, 100.0)),
            Duration::from_millis(0),
        );
        assert_eq!(
            app.input.slots.get(&slots[0]).map(|t| t.owner),
            Some(TouchOwner::App)
        );
        app.touch_down(
            slots[2],
            Point::from((300.0, 100.0)),
            Duration::from_millis(0),
        );
        for slot in slots {
            assert_eq!(
                app.input.slots.get(&slot).map(|t| t.owner),
                Some(TouchOwner::Recognizer)
            );
        }
        // Motion still flows through recognizer without calling forward_motion.
        app.monitors.tablet_mut().separator_drag = Some((Holder::Finger(slots[0]), 0.0));
        for slot in slots {
            app.touch_motion(slot, Point::from((140.0, 100.0)), Duration::from_millis(10));
        }
        assert!(app.input.recognizer.is_captured());
        assert_eq!(
            app.monitors.tablet().separator_drag,
            Some((Holder::Finger(slots[0]), 0.0))
        );
    }

    #[test]
    fn bar_slot_takeover_promotes_tracked_bar_slots_only() {
        let (_event_loop, mut app) = test_app();
        app.monitors.tablet_mut().usable = smithay::utils::Rectangle::from_size((1000, 556).into());
        app.input.recognizer.set_screen(1000.0, 600.0);

        let bar_slot = TouchSlot::from(Some(0));
        let kbd_slot = TouchSlot::from(Some(1));
        let untracked_bar = TouchSlot::from(Some(2));
        app.input.slots.insert(
            bar_slot,
            TrackedTouch {
                pos: Point::from((500.0, 570.0)),
                owner: TouchOwner::Bar,
            },
        );
        app.input.slots.insert(
            kbd_slot,
            TrackedTouch {
                pos: Point::from((200.0, 500.0)),
                owner: TouchOwner::Keyboard,
            },
        );
        app.input.slots.insert(
            untracked_bar,
            TrackedTouch {
                pos: Point::from((700.0, 570.0)),
                owner: TouchOwner::Bar,
            },
        );
        assert_eq!(
            app.input.recognizer.down_on_bar(
                bar_slot,
                (500.0, 570.0),
                Duration::from_millis(0),
                true
            ),
            GestureEvent::Forward
        );
        assert!(!app.input.recognizer.is_captured());

        // Swiping up past HOLD_SLOP captures the bar slot and promotes only tracked Bar slots.
        app.touch_motion(
            bar_slot,
            Point::from((500.0, 540.0)),
            Duration::from_millis(10),
        );
        assert!(app.input.recognizer.is_captured());
        assert_eq!(
            app.input.slots.get(&bar_slot).map(|t| t.owner),
            Some(TouchOwner::Recognizer)
        );
        assert_eq!(
            app.input.slots.get(&kbd_slot).map(|t| t.owner),
            Some(TouchOwner::Cancelled)
        );
        assert_eq!(
            app.input.slots.get(&untracked_bar).map(|t| t.owner),
            Some(TouchOwner::Cancelled)
        );

        app.touch_motion(
            bar_slot,
            Point::from((500.0, 480.0)),
            Duration::from_millis(20),
        );
        app.touch_up(bar_slot, Duration::from_millis(30));
        assert!(!app.input.slots.contains_key(&bar_slot));
        assert!(!app.input.recognizer.is_captured());
    }
}
