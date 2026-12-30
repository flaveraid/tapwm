//! Gesture, shortcut, keyboard, and command dispatch.

use std::time::Duration;

use smithay::{
    backend::{input::KeyState, session::Session},
    input::keyboard::{keysyms, FilterResult, Keysym, ModifiersState},
    reexports::calloop::{
        timer::{TimeoutAction, Timer},
        RegistrationToken,
    },
    utils::{Logical, Point, SERIAL_COUNTER},
};
use tapdraw::Modifier;
use tracing::{debug, warn};

use super::{works_when_locked, Shortcut, TrackedTouch, TOUCHPAD_PAGE};
use crate::{
    backend::Backend,
    bar::{GestureKind, ON_BAR},
    config::{ActionKind, Command, KeyBinding, KeyBindings},
    gesture::{ContinuousKind, GestureEvent, GesturePhase, HOLD_TIME, LONG_HOLD},
    state::App,
};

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
    pub(super) fn gesture(&mut self, action: GestureEvent, time: Duration) {
        if let Some(report) = self.recognizer.take_report() {
            self.report(&report);
        }
        let place = self.recognizer.place().map(Point::from);
        self.act_on(action, place, time);
    }

    /// `place` is where the fingers are, if they are on the screen.
    pub(super) fn act_on(
        &mut self,
        action: GestureEvent,
        place: Option<Point<f64, Logical>>,
        time: Duration,
    ) {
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
    pub(super) fn release_held_fingers(&mut self, lifted: bool, time: Duration) {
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

    pub(super) fn start_hold_timer(&mut self) {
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

    pub(super) fn hold_timer_slot(&mut self, on_touchpad: bool) -> &mut Option<RegistrationToken> {
        if on_touchpad {
            &mut self.touchpad_hold_timer
        } else {
            &mut self.touch_hold_timer
        }
    }

    /// Fingers that landed may stay where they are, which can be a gesture as well.
    pub(super) fn start_long_hold_timer(&mut self, on_touchpad: bool) {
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
