//! Interactive compositor grabs for the overview and split separators.

use smithay::{
    backend::input::{Axis, AxisSource, InputBackend, PointerAxisEvent},
    input::keyboard::Keysym,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Point, Size},
};

use tracing::warn;

use super::{Holder, Shortcut, FINGER_REACH, HANDLE_MOUSE_REACH, HANDLE_REACH, MOUSE_REACH};
use crate::{
    config::{ActionKind, Command},
    layers::ABOVE,
    overview::{self, Outcome},
    state::App,
};

impl App {
    /// Returns whether this press is for the overview.
    pub(super) fn press_overview(&mut self, holder: Holder, pos: Point<f64, Logical>) -> bool {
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
    pub(super) fn drag_overview(&mut self, holder: Holder, mut pos: Point<f64, Logical>) -> bool {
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
    pub(super) fn scroll_overview<B: InputBackend>(&mut self, event: &B::PointerAxisEvent) -> bool {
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

    pub(super) fn release_overview(&mut self, holder: Holder) -> bool {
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
    pub(super) fn overview_key(&self, key: Keysym) -> Option<Shortcut> {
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
    pub(super) fn grab_separator(&mut self, holder: Holder, pos: Point<f64, Logical>) -> bool {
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
    pub(super) fn drag_separator(&mut self, holder: Holder, pos: Point<f64, Logical>) -> bool {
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

    pub(super) fn release_separator(&mut self, holder: Holder) -> bool {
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
}
