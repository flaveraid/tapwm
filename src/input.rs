//! Routes input from any backend to gestures, shortcuts or the focused app.

use std::time::Duration;

use smithay::{
    backend::{
        input::{
            AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, GestureBeginEvent,
            GestureEndEvent, GestureSwipeUpdateEvent, InputBackend, InputEvent, KeyState,
            KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent, TouchEvent,
            TouchSlot,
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
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::compositor::get_parent,
};
use tracing::{debug, warn};

use crate::{
    backend::Backend,
    config::Command,
    gesture::{Action, HOLD_TIME},
    layers::ABOVE,
    overview::{self, Outcome},
    state::App,
};

/// How far from the separator's line it can be grabbed. This takes a little from
/// the apps on both sides, so it is no more than needed. A mouse is precise.
const FINGER_REACH: f64 = 8.0;
const MOUSE_REACH: f64 = 3.0;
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
        | InputEvent::GestureSwipeBegin { .. } => true,
        _ => false,
    }
}

fn works_when_locked(command: &Command) -> bool {
    *command == Command::OnScreenKeyboard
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
                let size = self.output_size();
                let limit = (f64::from(size.w) - 1.0, f64::from(size.h) - 1.0);
                let mut pos = self.pointer.current_location() + event.delta();
                pos.x = pos.x.clamp(0.0, limit.0.max(0.0));
                pos.y = pos.y.clamp(0.0, limit.1.max(0.0));
                let under = self.surface_under(pos);
                let pointer = self.pointer.clone();
                pointer.relative_motion(
                    self,
                    under,
                    &RelativeMotionEvent {
                        delta: event.delta(),
                        delta_unaccel: event.delta_unaccel(),
                        utime: event.time(),
                    },
                );
                self.pointer_moved(pos, event.time_msec());
            }
            InputEvent::PointerMotionAbsolute { event } => {
                let pos = self.from_panel(|size| event.position_transformed(size));
                self.pointer_moved(pos, event.time_msec());
            }
            InputEvent::PointerButton { event } => {
                let pressed = event.state() == ButtonState::Pressed;
                let at = self.pointer.current_location();
                if pressed && self.press_overview(Holder::Mouse, at) {
                    return;
                }
                if !pressed && self.release_overview(Holder::Mouse) {
                    return;
                }
                if pressed
                    && (self.grab_pip(Holder::Mouse, at)
                        || self.grab_float(Holder::Mouse, at)
                        || self.grab_separator(Holder::Mouse, at))
                {
                    return;
                }
                if !pressed && self.release_separator(Holder::Mouse) {
                    return;
                }
                if !pressed
                    && (self.release_pip(Holder::Mouse) || self.release_float(Holder::Mouse))
                    && !self.pointer.is_grabbed()
                {
                    // Otherwise the app knows about the button, because it asked for this.
                    return;
                }
                self.refresh_pointer_focus();
                let pointer = self.pointer.clone();
                pointer.button(
                    self,
                    &ButtonEvent {
                        button: event.button_code(),
                        state: event.state(),
                        serial: SERIAL_COUNTER.next_serial(),
                        time: event.time_msec(),
                    },
                );
                pointer.frame(self);
                if pressed && !self.lock.is_locked() {
                    let under = self.surface_under(pointer.current_location());
                    let surface = under.as_ref().map(|(surface, _)| surface);
                    self.focus_touched_layer(surface);
                    self.dismiss_launcher_outside(surface);
                    self.focus_touched_window(surface);
                    self.show_cursor(true);
                }
            }
            InputEvent::PointerAxis { event } => {
                self.refresh_pointer_focus();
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
                let pos = self.from_panel(|size| event.position_transformed(size));
                self.touch_down(event.slot(), pos, micros(event.time()));
            }
            InputEvent::TouchMotion { event } => {
                let pos = self.from_panel(|size| event.position_transformed(size));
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
            InputEvent::GestureHoldBegin { event } => {
                self.touchpad_begin(event.fingers(), false, micros(event.time()));
            }
            InputEvent::GestureHoldEnd { event } => {
                self.touchpad_end(event.cancelled(), micros(event.time()));
            }
            _ => {}
        }
    }

    /// Fingers landed on a touchpad, and are `moving` or resting.
    pub fn touchpad_begin(&mut self, fingers: u32, moving: bool, time: Duration) {
        // Fewer fingers move the pointer and scroll.
        if fingers >= 3 {
            self.touchpad.touchpad_begin(fingers as usize, moving, time);
        }
    }

    pub fn touchpad_motion(&mut self, delta: Point<f64, Logical>, time: Duration) {
        let speed = self.config.touchpad.swipe_speed;
        let delta = (delta.x * speed, delta.y * speed);
        let action = self.touchpad.touchpad_motion(delta, time);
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
        self.gesture(action, time);
    }

    fn pointer_moved(&mut self, pos: Point<f64, Logical>, time: u32) {
        let under = if self.drag_overview(Holder::Mouse, pos)
            || self.drag_separator(Holder::Mouse, pos)
            || self.drag_pip(Holder::Mouse, pos)
            || self.drag_float(Holder::Mouse, pos)
        {
            None
        } else {
            self.surface_under(pos)
        };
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
    /// pointer that stays still, most of all with swipes on a touchpad.
    pub fn refresh_pointer_focus(&mut self) {
        let pos = self.pointer.current_location();
        let under = self.surface_under(pos);
        let surface = under.as_ref().map(|(surface, _)| surface);
        let pointer = self.pointer.clone();
        // While a button is held, the app it was pressed in keeps the pointer.
        if pointer.is_grabbed() || pointer.current_focus().as_ref() == surface {
            return;
        }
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
            self.needs_redraw = true;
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

    pub fn touch_down(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
        self.settle_keyboard_doubt();
        if self.wake_screen() {
            return;
        }
        self.show_cursor(false);
        if self.starts_typing(pos) {
            self.typing_fingers.push((slot, pos));
            self.forward_down(slot, pos, time);
            return;
        }
        match self.recognizer.down(slot, (pos.x, pos.y), time) {
            Action::Forward => self.forward_down(slot, pos, time),
            Action::TakeOver => self.cancel_app_touches(slot, time),
            action => self.gesture(action, time),
        }
    }

    /// Fast typing can put many fingers on an on-screen keyboard at once. They
    /// are not a gesture, unless they land where edge gestures start.
    fn starts_typing(&self, pos: Point<f64, Logical>) -> bool {
        !self.recognizer.is_captured()
            && !self.recognizer.holds((pos.x, pos.y))
            && self
                .surface_under(pos)
                .is_some_and(|(surface, _)| self.is_on_screen_keyboard(&surface))
    }

    pub fn touch_motion(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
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
        let time = self.now();
        self.nudge_app_touches(None, time);
        for (slot, pos) in std::mem::take(&mut self.typing_fingers) {
            self.forward_motion(slot, pos, time);
        }
        let touch = self.touch.clone();
        touch.cancel(self);
        let action = self.recognizer.reset();
        self.gesture(action, time);
    }

    fn forward_down(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
        let mut under = self.surface_under(pos);
        if self.lock.is_locked() {
            self.send_down(slot, under, pos, time);
            return;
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
        } else if self.grab_pip(Holder::Finger(slot), pos)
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
    fn drag_overview(&mut self, holder: Holder, pos: Point<f64, Logical>) -> bool {
        let held = self.overview.drag(holder, pos, self.now());
        self.needs_redraw |= held;
        held
    }

    fn release_overview(&mut self, holder: Holder) -> bool {
        let now = self.now();
        let Some(outcome) = self.overview.release(holder, now) else {
            return false;
        };
        self.needs_redraw = true;
        match outcome {
            Outcome::Nothing => {}
            Outcome::Leave(Some(window)) => self.go_to(&window),
            Outcome::Leave(None) => self.leave_overview(),
            Outcome::Close(window) => self.close_window(&window),
            Outcome::Move(window, to) => {
                self.report("Window moved");
                if let Some(from) = self.page_with(&window) {
                    self.strip.move_page(from, to);
                }
            }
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
        let offset = pos.x - f64::from(self.usable.loc.x) - centre;
        let (line, handle) = match holder {
            Holder::Finger(_) => (FINGER_REACH, HANDLE_REACH),
            Holder::Mouse => (MOUSE_REACH, HANDLE_MOUSE_REACH),
        };
        let area = self.usable.to_f64();
        let from_middle = pos.y - area.loc.y - area.size.h / 2.0;
        let on_handle = offset.abs() <= handle.0 && from_middle.abs() <= handle.1;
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
                self.strip
                    .move_separator(pos.x - f64::from(self.usable.loc.x) - offset);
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
            self.focus_touched(&window);
        }
    }

    fn forward_up(&mut self, slot: TouchSlot, time: Duration) {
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
    }

    fn forward_motion(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) {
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
    fn cancel_app_touches(&mut self, newest: TouchSlot, time: Duration) {
        self.nudge_app_touches(Some(newest), time);
        let touch = self.touch.clone();
        touch.cancel(self);
    }

    /// The same for all fingers that are down.
    pub fn take_app_touches(&mut self) {
        self.nudge_app_touches(None, self.now());
        let touch = self.touch.clone();
        touch.cancel(self);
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

    fn gesture(&mut self, action: Action, time: Duration) {
        if let Some(report) = self.recognizer.take_report() {
            self.report(&report);
        }
        let now = self.now();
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
                self.run_command(&command);
            }
            // There is nothing to scroll on the lock screen.
            _ if self.lock.is_locked() => return,
            Action::ScrollBegin => {
                self.dismiss_popups();
                self.strip.drag_begin();
            }
            Action::ScrollUpdate(dx) => self.strip.drag_to(dx),
            Action::ScrollEnd(velocity) => self.strip.drag_end(velocity, now),
            Action::ScrollCancel => self.strip.drag_cancel(now),
            Action::Swallow | Action::Forward | Action::TakeOver => return,
        }
        self.needs_redraw = true;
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
                app.gesture(action, started + HOLD_TIME);
                app.touch_frame();
            }
            TimeoutAction::Drop
        });
        self.hold_timer = timer.ok();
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
                match shortcut(modifiers, key.modified_sym(), plain, nested)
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

    fn run_command(&mut self, command: &Command) {
        if self.lock.is_locked() && !works_when_locked(command) {
            return;
        }
        match command {
            // Handled while the fingers move.
            Command::Scroll => {}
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
            Command::Rotate => self.rotate_right(),
            Command::RotationLock => self.toggle_rotation_lock(),
            Command::OnScreenKeyboard => self.toggle_on_screen_keyboard(),
            Command::Lock => self.start_lock_program(),
            Command::Quit => self.quit(),
            Command::Run(command) => self.spawn(command),
        }
    }

    pub fn run_shortcut(&mut self, shortcut: Shortcut) {
        match shortcut {
            Shortcut::Command(command) => self.run_command(&command),
            Shortcut::SwitchVt(vt) => {
                if let Some(Backend::Tty(tty)) = &mut self.backend {
                    if let Err(err) = tty.session.change_vt(vt) {
                        warn!(%err, vt, "could not switch virtual terminal");
                    }
                }
            }
            Shortcut::Pick => self.leave_overview(),
            Shortcut::Nothing => {}
        }
    }
}

/// Look up a key press. The main modifier is Super, or Alt when running in a
/// window, because the host desktop usually keeps Super for itself.
pub fn shortcut(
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
    let main = if nested {
        modifiers.alt
    } else {
        modifiers.logo
    };
    if !main {
        return None;
    }
    let command = match plain? {
        Keysym::Left => Command::FocusLeft,
        Keysym::Right => Command::FocusRight,
        Keysym::Return => Command::Terminal,
        Keysym::d => Command::Launcher,
        Keysym::q => Command::CloseWindow,
        Keysym::s => Command::Split,
        Keysym::f => Command::Float,
        Keysym::v => Command::PictureInPicture,
        Keysym::Tab => Command::Overview,
        Keysym::r if modifiers.shift => Command::RotationLock,
        Keysym::r => Command::Rotate,
        Keysym::k => Command::OnScreenKeyboard,
        Keysym::l => Command::Lock,
        Keysym::e if modifiers.shift => Command::Quit,
        _ => return None,
    };
    Some(Shortcut::Command(command))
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
        let logo = ModifiersState { logo: true, ..NONE };
        let alt = ModifiersState { alt: true, ..NONE };
        let left =
            |m: &ModifiersState, nested| shortcut(m, Keysym::Left, Some(Keysym::Left), nested);
        assert_eq!(
            left(&logo, false),
            Some(Shortcut::Command(Command::FocusLeft))
        );
        assert_eq!(left(&alt, false), None);
        assert_eq!(
            left(&alt, true),
            Some(Shortcut::Command(Command::FocusLeft))
        );
        assert_eq!(left(&NONE, false), None);
    }

    #[test]
    fn vt_switch_keys_are_recognised() {
        let key = Keysym::new(keysyms::KEY_XF86Switch_VT_3);
        assert_eq!(
            shortcut(&NONE, key, None, false),
            Some(Shortcut::SwitchVt(3))
        );
        assert_eq!(shortcut(&NONE, Keysym::a, Some(Keysym::a), false), None);
    }
}
