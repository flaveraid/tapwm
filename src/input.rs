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
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::{protocol::wl_surface::WlSurface, Resource},
    },
    utils::{Logical, Point, Size, SERIAL_COUNTER},
    wayland::compositor::get_parent,
};
use tapdraw::Modifier;
use tracing::{debug, warn};

use crate::{
    backend::Backend,
    bar::LAUNCHER_ON_BAR,
    config::{Command, KeyBinding, KeyBindings},
    gesture::{Action, HOLD_TIME, LONG_HOLD},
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
        Command::OnScreenKeyboard
            | Command::Sleep
            | Command::PowerMenu
            | Command::ScreenOff
            | Command::PowerOff
    )
}

/// Whether a gesture on the tablet's screen leaves another one in use. The on-screen keyboard is
/// always on the tablet, but may be for typing into a window elsewhere.
fn leaves_monitor(command: &Command) -> bool {
    matches!(
        command,
        Command::OnScreenKeyboard | Command::NextMonitor | Command::Mirror | Command::Lock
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
            self.touchpad.set_has_panel(self.bar.is_there());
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

    fn touchpad_gesture(&mut self, action: Action, time: Duration) {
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
            self.on(self.pointer_on, |app| app.needs_redraw = true);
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
            return;
        }
        // The bar has gestures of its own.
        if self.starts_typing(pos) || (!self.recognizer.is_captured() && self.is_on_bar(pos)) {
            self.typing_fingers.push((slot, pos));
            self.forward_down(slot, pos, time);
            return;
        }
        self.recognizer.set_has_panel(self.bar.is_there());
        match self.recognizer.down(slot, (pos.x, pos.y), time) {
            Action::Forward => self.forward_down(slot, pos, time),
            Action::TakeOver => self.cancel_app_touches(slot, time),
            action => self.gesture(action, time),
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

    pub fn touch_motion(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
        self.on(self.tablet, |app| app.finger_moved(slot, pos, time));
    }

    fn finger_moved(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
        self.move_shown_touch(slot, pos);
        if self.is_on_problems(Holder::Finger(slot)) {
            return;
        }
        if let Some(finger) = self.typing_fingers.iter_mut().find(|f| f.0 == slot) {
            finger.1 = pos;
            self.forward_motion(slot, pos, time);
            return;
        }
        match self.recognizer.motion(slot, (pos.x, pos.y), time) {
            Action::Forward => self.forward_motion(slot, pos, time),
            action => self.gesture(action, time),
        }
    }

    pub fn touch_up(&mut self, slot: TouchSlot, time: Duration) {
        self.on(self.tablet, |app| app.finger_up(slot, time));
    }

    fn finger_up(&mut self, slot: TouchSlot, time: Duration) {
        self.fade_shown_touch(slot);
        if self.release_problems(Holder::Finger(slot)) {
            return;
        }
        if let Some(index) = self.typing_fingers.iter().position(|f| f.0 == slot) {
            self.typing_fingers.swap_remove(index);
            self.forward_up(slot, time);
            return;
        }
        let captured = self.recognizer.is_captured();
        let action = self.recognizer.up(slot, time);
        if captured {
            // Shows whether the touchscreen drops fingers mid-swipe.
            debug!(?slot, ?time, ?action, "finger lifted during gesture");
        }
        match action {
            Action::Forward => self.forward_up(slot, time),
            action => self.gesture(action, time),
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
        self.needs_redraw = true;
        self.nudge_app_touches(None, time);
        for (slot, pos) in std::mem::take(&mut self.typing_fingers) {
            self.forward_motion(slot, pos, time);
        }
        let touch = self.touch.clone();
        touch.cancel(self);
        self.text_fields.tap.cancel();
        let action = self.recognizer.reset();
        self.gesture(action, time);
    }

    fn forward_down(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
        let mut under = self.surface_under(pos);
        let client = under.as_ref().and_then(|(surface, _)| surface.client());
        let client = client.map(|client| client.id());
        self.text_fields.tap.down(slot, pos, time, client);
        if self.lock.is_locked() {
            self.send_down(slot, under, pos, time);
            return;
        }
        if !self.is_on_keys(pos) {
            self.use_this_monitor();
        }
        if self.press_overview(Holder::Finger(slot), pos) {
            return;
        }
        let surface = under.as_ref().map(|(surface, _)| surface);
        self.dismiss_popups_outside(surface);
        self.focus_touched_layer(surface);
        if self.dismiss_launcher_outside(surface) {
            // This touch only closes the launcher.
            under = None;
        } else if self.pinch_pip(slot, pos, time)
            || self.grab_pip(Holder::Finger(slot), pos)
            || self.grab_float(Holder::Finger(slot), pos)
            || self.grab_separator(Holder::Finger(slot), pos)
        {
            return;
        }
        self.focus_touched_window(under.as_ref().map(|(surface, _)| surface));
        self.send_down(slot, under, pos, time);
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
        if !self.overview.is_open() || self.layer_surface_under(&ABOVE, pos).is_some() {
            return false;
        }
        self.focused_layer = None;
        // A press outside an open launcher only closes that.
        if !self.dismiss_launcher_outside(None) {
            let now = self.now();
            self.overview.press(holder, pos, now);
            let timer = Timer::from_duration(overview::HOLD_TIME);
            let timer = self.loop_handle.insert_source(timer, move |_, _, app| {
                app.needs_redraw |= app.overview.hold(holder, app.now());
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
        let last = self.usable.to_f64().size - Size::from((1.0, 1.0));
        let corner = self.usable.loc.to_f64();
        pos.x = pos.x.clamp(corner.x, corner.x + last.w.max(0.0));
        pos.y = pos.y.clamp(corner.y, corner.y + last.h.max(0.0));
        let held = self.overview.drag(holder, pos, self.now());
        self.needs_redraw |= held;
        held
    }

    /// The mouse wheel or two fingers on a touchpad move the row of windows. Returns false if
    /// there is none under the mouse.
    fn scroll_overview<B: InputBackend>(&mut self, event: &B::PointerAxisEvent) -> bool {
        let at = self.pointer.current_location();
        let speed = self.config.touchpad.scroll_speed;
        self.on(self.pointer_on, |app| {
            if !app.overview.is_open()
                || app.layer_surface_under(&ABOVE, at - app.origin()).is_some()
            {
                return false;
            }
            for axis in [Axis::Horizontal, Axis::Vertical] {
                if event.source() == AxisSource::Finger {
                    match event.amount(axis) {
                        Some(0.0) => app.overview.settle(),
                        Some(amount) => app.overview.scroll(amount * speed),
                        None => {}
                    }
                } else {
                    let steps = event.amount_v120(axis).or(event.amount(axis));
                    let steps = steps.filter(|steps| *steps != 0.0);
                    if let Some(steps) = steps {
                        app.overview.step(steps.signum());
                    }
                }
            }
            app.needs_redraw = true;
            true
        })
        .unwrap_or_default()
    }

    fn release_overview(&mut self, holder: Holder) -> bool {
        let now = self.now();
        let Some(outcome) = self.overview.release(holder, now) else {
            return false;
        };
        self.needs_redraw = true;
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
        if !self.overview.is_open() || self.keyboard.current_focus().is_some() {
            return None;
        }
        Some(match key {
            Keysym::Left => Shortcut::Command(Command::FocusLeft),
            Keysym::Right => Shortcut::Command(Command::FocusRight),
            Keysym::Return | Keysym::Escape => Shortcut::Pick,
            _ => return None,
        })
    }

    /// How far a point is along the way that the separator can be dragged, and how far from the
    /// middle of its line.
    fn on_separator(&self, pos: Point<f64, Logical>) -> (f64, f64) {
        let area = self.usable.to_f64();
        let pos = pos - area.loc;
        if self.strip.is_stacked() {
            (pos.y, pos.x - area.size.w / 2.0)
        } else {
            (pos.x, pos.y - area.size.h / 2.0)
        }
    }

    /// Start dragging the separator if it is at this point.
    fn grab_separator(&mut self, holder: Holder, pos: Point<f64, Logical>) -> bool {
        if self.separator_drag.is_some()
            || self.lock.is_locked()
            || !self.usable.to_f64().contains(pos)
            || self.is_on_pip(pos)
            || self.is_on_float(pos)
            || self.layer_surface_under(&ABOVE, pos).is_some()
        {
            return false;
        }
        let Some(centre) = self.strip.separator() else {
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
        self.separator_drag = Some((holder, offset));
        self.needs_redraw = true;
        true
    }

    /// Returns false if this is not what holds the separator.
    fn drag_separator(&mut self, holder: Holder, pos: Point<f64, Logical>) -> bool {
        match self.separator_drag {
            Some((by, offset)) if by == holder => {
                let (along, _) = self.on_separator(pos);
                self.strip.move_separator(along - offset);
                self.needs_redraw = true;
                true
            }
            _ => false,
        }
    }

    fn release_separator(&mut self, holder: Holder) -> bool {
        let held = self.separator_drag.is_some_and(|(by, _)| by == holder);
        if held {
            self.report("Separator released");
            self.separator_drag = None;
            self.needs_redraw = true;
        }
        held
    }

    /// Give focus to a window that shares the screen with the focused one when it is touched.
    fn focus_touched_window(&mut self, touched: Option<&WlSurface>) {
        let Some(touched) = touched else { return };
        let mut root = touched.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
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

    /// The same for all fingers that are down.
    pub fn take_app_touches(&mut self) {
        let now = self.now();
        self.on(self.tablet, |app| app.nudge_app_touches(None, now));
        let touch = self.touch.clone();
        touch.cancel(self);
        self.text_fields.tap.cancel();
    }

    /// Repeat each finger's last position to the app.
    ///
    /// Smithay 0.7 skips `cancel` for fingers with no event since the last
    /// frame, which is the usual case when a finger is resting. This makes sure
    /// each one has an event pending.
    fn nudge_app_touches(&mut self, except: Option<TouchSlot>, time: Duration) {
        let fingers: Vec<_> = self
            .recognizer
            .fingers()
            .filter(|(slot, _)| Some(*slot) != except)
            .collect();
        for (slot, pos) in fingers {
            self.forward_motion(slot, pos.into(), time);
            self.release_separator(Holder::Finger(slot));
            self.release_pip(Holder::Finger(slot));
            self.release_float(Holder::Finger(slot));
            self.overview.cancel(Holder::Finger(slot), self.now());
        }
    }

    /// Do what fingers on the tablet's screen ask for.
    fn gesture(&mut self, action: Action, time: Duration) {
        if let Some(report) = self.recognizer.take_report() {
            self.report(&report);
        }
        let place = self.recognizer.place().map(Point::from);
        self.act_on(action, place, time);
    }

    /// `place` is where the fingers are, if they are on the screen.
    fn act_on(&mut self, action: Action, place: Option<Point<f64, Logical>>, time: Duration) {
        let now = self.now();
        let is_for_this = match &action {
            Action::Trigger(command) => !leaves_monitor(command),
            Action::ScrollBegin
            | Action::PullBegin(_)
            | Action::PinchBegin(_)
            | Action::PreviewsBegin(_) => true,
            _ => false,
        };
        if is_for_this && !self.lock.is_locked() {
            self.use_this_monitor();
        }
        match action {
            Action::Hold => {
                self.start_hold_timer();
                return;
            }
            Action::Release | Action::ReleaseTap => {
                self.release_held_fingers(action == Action::ReleaseTap, time);
                return;
            }
            Action::Trigger(command) => {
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
            Action::ScrollBegin if self.overview.is_open() => self.overview.swipe_begin(),
            Action::ScrollUpdate(dx) if self.overview.is_swiped() => {
                self.overview.swipe_to(dx / self.swipe_per_page(place));
            }
            Action::ScrollEnd(velocity) if self.overview.is_swiped() => {
                self.overview
                    .swipe_end(velocity / self.swipe_per_page(place));
            }
            Action::ScrollCancel if self.overview.is_swiped() => self.overview.swipe_end(0.0),
            Action::ScrollBegin => {
                self.dismiss_popups();
                self.strip.drag_begin();
            }
            Action::ScrollUpdate(dx) => self.strip.drag_to(dx),
            Action::ScrollEnd(velocity) => self.strip.drag_end(velocity, now),
            Action::ScrollCancel => self.strip.drag_cancel(now),
            Action::PullBegin(x) => self.pull_control_panel(x),
            Action::PullUpdate(distance) => self.move_control_panel(distance),
            Action::PullEnd(speed) => self.let_go_of_control_panel(speed),
            Action::PreviewsBegin(x) => self.hold_bar(x),
            Action::PreviewsUpdate(distance) => self.move_held_bar(distance),
            Action::PreviewsEnd => self.let_go_of_held_bar(),
            Action::PinchBegin(pinch) => self.begin_overview_pinch(pinch),
            Action::PinchUpdate(part) => self.overview.pinch_to(part),
            Action::PinchEnd(enough) => self.end_overview_pinch(enough),
            Action::Swallow | Action::Forward | Action::TakeOver => return,
        }
        self.needs_redraw = true;
    }

    /// How far fingers go for each screenful in the overview. On the screen, the row stays below
    /// them.
    fn swipe_per_page(&self, place: Option<Point<f64, Logical>>) -> f64 {
        match place {
            Some(_) => self.overview.pitch(),
            None => TOUCHPAD_PAGE,
        }
    }

    /// Give the app the fingers it was not told about while they might have
    /// been a gesture.
    fn release_held_fingers(&mut self, lifted: bool, time: Duration) {
        let fingers = self.recognizer.held();
        for finger in &fingers {
            self.forward_down(finger.slot, finger.landed.into(), time);
        }
        self.touch_frame();
        for finger in fingers {
            if lifted {
                self.forward_up(finger.slot, time);
            } else if finger.current != finger.landed {
                self.forward_motion(finger.slot, finger.current.into(), time);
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
            if action == Action::Release {
                app.on(app.tablet, |app| app.gesture(action, started + HOLD_TIME));
                app.touch_frame();
            }
            TimeoutAction::Drop
        });
        self.hold_timer = timer.ok();
    }

    /// Fingers that landed may stay where they are, which can be a gesture as well.
    fn start_long_hold_timer(&mut self, on_touchpad: bool) {
        if let Some(timer) = self.long_hold_timer.take() {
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
            app.long_hold_timer = None;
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
        self.long_hold_timer = timer.ok();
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
            Command::Scroll | Command::Previews => {}
            Command::FocusLeft => self.move_focus(-1),
            Command::FocusRight => self.move_focus(1),
            Command::CloseWindow => {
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
            Command::Terminal => {
                let configured = &self.config.terminal;
                self.spawn(self.options.terminal.as_ref().unwrap_or(configured));
            }
            Command::Launcher if self.config.launcher == LAUNCHER_ON_BAR => self.toggle_search(),
            Command::Launcher => self.spawn(&self.config.launcher),
            Command::Split => {
                let now = self.now();
                self.strip.toggle_split(now);
                self.needs_redraw = true;
            }
            Command::Float => {
                if let Some(window) = self.focused_window().cloned() {
                    self.toggle_float(&window);
                }
            }
            Command::PictureInPicture => self.move_pip_on(),
            Command::Overview => self.toggle_overview(),
            Command::ControlPanel => self.toggle_control_panel(),
            Command::NextMonitor => self.go_to_next_monitor(),
            Command::MoveToMonitor => self.move_to_next_monitor(),
            Command::Mirror => self.toggle_mirroring(),
            Command::Rotate => self.rotate_right(),
            Command::RotationLock => self.toggle_rotation_lock(),
            Command::OnScreenKeyboard => self.toggle_on_screen_keyboard(),
            Command::Lock => self.start_lock_program(),
            Command::Sleep => self.ask_logind("Suspend"),
            // It would not show on the lock screen, and only tap-shell has one.
            Command::PowerMenu if self.lock.is_locked() || !self.toggle_power_menu() => {
                self.ask_logind("Suspend");
            }
            Command::PowerMenu => {}
            Command::ScreenOff => self.switch_screen(false),
            Command::PowerOff => self.ask_logind("PowerOff"),
            Command::Quit => self.quit(),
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
            Some(Shortcut::Bound(Command::FocusLeft, false))
        );
        assert_eq!(left(&alt, false), None);
        assert_eq!(
            left(&alt, true),
            Some(Shortcut::Bound(Command::FocusLeft, false))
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
            Some(Shortcut::Bound(Command::FocusLeft, false))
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
}
