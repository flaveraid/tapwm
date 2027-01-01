//! Gesture, shortcut, keyboard, and command dispatch.

use std::time::Duration;

use smithay::{
    backend::{
        input::{KeyState, TouchSlot},
        session::Session,
    },
    input::keyboard::{keysyms, FilterResult, Keycode, Keysym, ModifiersState},
    reexports::calloop::{
        timer::{TimeoutAction, Timer},
        RegistrationToken,
    },
    utils::{Logical, Point, SERIAL_COUNTER},
};
use tapdraw::Modifier;
use tracing::{debug, warn};

use super::Input;
use crate::{
    backend::Backend,
    bar::{GestureKind, ON_BAR},
    config::{ActionKind, Command, KeyBinding, KeyBindings},
    gesture::{ContinuousKind, GestureEvent, GesturePhase, Recognizer, HOLD_TIME, LONG_HOLD},
    monitors::MonitorId,
    state::App,
};

/// How far three fingers on a touchpad go for each screenful in the overview, before the swipe
/// speed of the settings.
const TOUCHPAD_PAGE: f64 = 200.0;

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

impl Input {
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
}

/// Whether a gesture on the tablet's screen leaves another one in use. The on-screen keyboard is
/// always on the tablet, but may be for typing into a window elsewhere.
fn leaves_monitor(command: &Command) -> bool {
    matches!(
        command,
        Command::Action(ActionKind::OnScreenKeyboard)
            | Command::Action(ActionKind::NextMonitor)
            | Command::Action(ActionKind::Lock)
    )
}

impl App {
    /// Do what fingers on the tablet's screen ask for.
    pub(super) fn gesture(&mut self, action: GestureEvent, time: Duration) {
        if let Some(report) = self.input.recognizer.take_report() {
            self.report(&report);
        }
        let place = self.input.recognizer.place().map(Point::from);
        self.act_on(self.monitors.tablet().id, action, place, time);
    }

    /// Do what a gesture that is for a screen asks for. `place` is where the fingers are, if they
    /// are on the screen.
    pub(super) fn act_on(
        &mut self,
        id: MonitorId,
        action: GestureEvent,
        place: Option<Point<f64, Logical>>,
        time: Duration,
    ) {
        if self.monitors.get(id).is_none() {
            return;
        }
        let is_for_this = match &action {
            GestureEvent::Trigger(command) => !leaves_monitor(command),
            GestureEvent::Continuous(_, GesturePhase::Begin { .. }) => true,
            _ => false,
        };
        if is_for_this && !self.lock.is_locked() {
            self.monitors.use_one(id);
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
            GestureEvent::Continuous(kind, phase) => self.follow_fingers(id, kind, phase, place),
            GestureEvent::Swallow | GestureEvent::Forward | GestureEvent::TakeOver => return,
        }
        self.monitors.redraw(id);
    }

    /// Something on a screen moves along with the fingers.
    fn follow_fingers(
        &mut self,
        id: MonitorId,
        kind: ContinuousKind,
        phase: GesturePhase,
        place: Option<Point<f64, Logical>>,
    ) {
        let now = self.now();
        let Some(monitor) = self.monitors.get_mut(id) else {
            return;
        };
        match (kind, phase) {
            (ContinuousKind::Scroll, GesturePhase::Begin { .. }) => {
                if monitor.overview.is_open() {
                    monitor.overview.swipe_begin();
                } else {
                    monitor.strip.drag_begin();
                    self.dismiss_popups();
                }
            }
            (ContinuousKind::Scroll, phase) if monitor.overview.is_swiped() => {
                // On the screen, the row stays below the fingers.
                let page = match place {
                    Some(_) => monitor.overview.pitch(),
                    None => TOUCHPAD_PAGE,
                };
                match phase {
                    GesturePhase::Begin { .. } => {}
                    GesturePhase::Update(dx) => monitor.overview.swipe_to(dx / page),
                    GesturePhase::End { velocity, .. } => {
                        monitor.overview.swipe_end(velocity / page);
                    }
                    GesturePhase::Cancel => monitor.overview.swipe_end(0.0),
                }
            }
            (ContinuousKind::Scroll, GesturePhase::Update(dx)) => monitor.strip.drag_to(dx),
            (ContinuousKind::Scroll, GesturePhase::End { velocity, .. }) => {
                monitor.strip.drag_end(velocity, now);
            }
            (ContinuousKind::Scroll, GesturePhase::Cancel) => monitor.strip.drag_cancel(now),
            (ContinuousKind::PullPanel, GesturePhase::Begin { anchor }) => {
                self.begin_bar_gesture(id, GestureKind::PanelPull, anchor);
            }
            (ContinuousKind::PullPanel, GesturePhase::Update(distance)) => {
                monitor.bar.update_gesture(GestureKind::PanelPull, distance);
            }
            (ContinuousKind::PullPanel, GesturePhase::End { velocity, .. }) => {
                monitor.bar.end_gesture(GestureKind::PanelPull, velocity);
            }
            (ContinuousKind::PullPanel, GesturePhase::Cancel) => {
                monitor.bar.cancel_gesture(GestureKind::PanelPull);
            }
            (ContinuousKind::Previews, GesturePhase::Begin { anchor }) => {
                self.begin_bar_gesture(id, GestureKind::Previews, anchor);
            }
            (ContinuousKind::Previews, GesturePhase::Update(distance)) => {
                monitor.bar.update_gesture(GestureKind::Previews, distance);
            }
            (ContinuousKind::Previews, GesturePhase::End { .. }) => {
                monitor.bar.end_gesture(GestureKind::Previews, 0.0);
            }
            (ContinuousKind::Previews, GesturePhase::Cancel) => {
                monitor.bar.cancel_gesture(GestureKind::Previews);
            }
            (ContinuousKind::Pinch(pinch), GesturePhase::Begin { .. }) => {
                self.begin_overview_pinch(id, pinch, place.is_some());
            }
            (ContinuousKind::Pinch(_), GesturePhase::Update(part)) => {
                monitor.overview.pinch_to(part);
            }
            (ContinuousKind::Pinch(_), GesturePhase::End { commit, .. }) => {
                self.end_overview_pinch(id, commit);
            }
            (ContinuousKind::Pinch(_), GesturePhase::Cancel) => self.end_overview_pinch(id, false),
        }
    }

    pub(super) fn start_hold_timer(&mut self) {
        if let Some(timer) = self.input.hold_timer.take() {
            self.loop_handle.remove(timer);
        }
        let started = self.now();
        let timer = Timer::from_duration(HOLD_TIME);
        let timer = self.loop_handle.insert_source(timer, move |_, _, app| {
            app.input.hold_timer = None;
            let action = app.input.recognizer.give_up();
            if action == GestureEvent::Release {
                app.gesture(action, started + HOLD_TIME);
                app.touch_frame();
            }
            TimeoutAction::Drop
        });
        self.input.hold_timer = timer.ok();
    }

    /// Fingers that landed may stay where they are, which can be a gesture as well.
    pub(super) fn start_long_hold_timer(&mut self, on_touchpad: bool) {
        if let Some(timer) = self.input.long_hold_timer(on_touchpad).take() {
            self.loop_handle.remove(timer);
        }
        if !self.input.recognizer_for(on_touchpad).may_hold() {
            return;
        }
        let timer = Timer::from_duration(LONG_HOLD);
        let timer = self.loop_handle.insert_source(timer, move |_, _, app| {
            *app.input.long_hold_timer(on_touchpad) = None;
            let now = app.now();
            if on_touchpad {
                let action = app.input.touchpad.held_still();
                app.touchpad_gesture(action, now);
            } else {
                let action = app.input.recognizer.held_still();
                app.gesture(action, now);
            }
            TimeoutAction::Drop
        });
        *self.input.long_hold_timer(on_touchpad) = timer.ok();
    }

    /// A key was pressed or let go, on a keyboard or by a shortcut.
    pub fn key(&mut self, code: Keycode, state: KeyState, time: u32) {
        if self.lock.is_locked() {
            // Something may have asked for the keys since the last batch of events.
            self.focus_lock_screen();
        }
        self.use_physical_keymap();
        self.use_physical_modifiers();
        let nested = matches!(self.backend, Some(Backend::Winit(_)));
        let for_app = self.app_has_shortcuts();
        let keyboard = self.input.keyboard.clone();
        let shortcut = keyboard.input(
            self,
            code,
            state,
            SERIAL_COUNTER.next_serial(),
            time,
            |app, modifiers, key| {
                if state == KeyState::Released {
                    return if app.input.take_suppressed(code) {
                        FilterResult::Intercept(Shortcut::Nothing)
                    } else {
                        FilterResult::Forward
                    };
                }
                let plain = key.raw_latin_sym_or_raw_current_sym();
                let locked = app.lock.is_locked();
                match shortcut(
                    &app.settings.config.keys,
                    modifiers,
                    key.modified_sym(),
                    plain,
                    nested,
                    for_app,
                )
                .or_else(|| app.overview_key(plain?))
                .filter(|shortcut| !locked || shortcut.works_when_locked())
                {
                    Some(shortcut) => {
                        app.input.suppressed_keys.push(code);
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
                if let Some(window) = self.monitors.in_use().focused_window().cloned() {
                    self.close_window(&window);
                }
            }
            Command::Action(ActionKind::Terminal) => {
                self.spawn(self.settings.terminal());
            }
            Command::Action(ActionKind::Launcher) if self.settings.config.launcher == ON_BAR => {
                self.toggle_search()
            }
            Command::Action(ActionKind::Launcher) => self.spawn(&self.settings.config.launcher),
            Command::Action(ActionKind::Split) => {
                let now = self.now();
                let monitor = self.monitors.in_use_mut();
                monitor.strip.toggle_split(now);
                monitor.needs_redraw = true;
            }
            Command::Action(ActionKind::Float) => {
                if let Some(window) = self.monitors.in_use().focused_window().cloned() {
                    self.toggle_float(&window);
                }
            }
            Command::Action(ActionKind::Overview) => self.toggle_overview(),
            Command::Action(ActionKind::ControlPanel) => self.toggle_control_panel(),
            Command::Action(ActionKind::NextMonitor) => self.go_to_next_monitor(),
            Command::Action(ActionKind::MoveToMonitor) => self.move_to_next_monitor(),
            Command::Action(ActionKind::Rotate) => self.rotate_right(),
            Command::Action(ActionKind::RotationLock) => self.toggle_rotation_lock(),
            Command::Action(ActionKind::OnScreenKeyboard) => self.toggle_on_screen_keyboard(),
            Command::Action(ActionKind::ToggleAppShortcuts) => self.toggle_app_shortcuts(),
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

    fn move_focus(&mut self, step: isize) {
        let now = self.now();
        self.monitors.in_use_mut().move_focus(step, now);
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
            Shortcut::Pick => self.go_back_from_overview(self.monitors.in_use().id),
            Shortcut::Nothing => {}
        }
    }
}

/// Look up a key press in `bindings`. Shortcuts that use Super (without Alt)
/// use Alt when running in a window, because the host desktop usually keeps
/// Super for itself. With `for_app`, the app gets all but the few that tapwm
/// always keeps.
pub fn shortcut(
    bindings: &KeyBindings,
    modifiers: &ModifiersState,
    modified: Keysym,
    plain: Option<Keysym>,
    nested: bool,
    for_app: bool,
) -> Option<Shortcut> {
    // xkb turns Ctrl+Alt+F1 to F12 into these.
    let vt = modified.raw().wrapping_sub(keysyms::KEY_XF86Switch_VT_1);
    if vt < 12 {
        return Some(Shortcut::SwitchVt(vt as i32 + 1));
    }
    let binding = bindings
        .iter()
        .find(|binding| matches_binding(binding, modifiers, modified, plain, nested))
        .filter(|binding| !for_app || is_kept(binding))?;
    Some(Shortcut::Bound(
        binding.command.clone(),
        binding.when_locked,
    ))
}

/// Whether a shortcut works even if the app in use has the others: the one that takes them back,
/// and the buttons of the tablet, such as those for the volume.
fn is_kept(binding: &KeyBinding) -> bool {
    // All keysyms with a name that begins with XF86.
    let is_button = (0x1008_0000..=0x1008_ffff).contains(&binding.keys.key.raw());
    is_button || binding.command == Command::Action(ActionKind::ToggleAppShortcuts)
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
