//! Interactive compositor grabs for the overview and split separators.

use std::time::Duration;

use smithay::{
    backend::input::{Axis, AxisSource, InputBackend, PointerAxisEvent},
    input::keyboard::Keysym,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Point, Size},
};

use tracing::warn;

use super::{Holder, Shortcut};
use crate::{
    config::{ActionKind, Command},
    layers::ABOVE,
    monitors::{Monitor, MonitorId},
    overview::{self, Outcome},
    state::App,
};

/// How far from the separator's line it can be grabbed. This takes a little from
/// the apps on both sides, so it is no more than needed. A mouse is precise, and so is a pen.
const FINGER_REACH: f64 = 8.0;
const MOUSE_REACH: f64 = 3.0;
/// The handle in the middle is easier to hit: distance from its centre.
const HANDLE_REACH: (f64, f64) = (20.0, 60.0);
const HANDLE_MOUSE_REACH: (f64, f64) = (6.0, 34.0);

impl Monitor {
    /// Move what a finger, the mouse or a pen holds on this screen. Returns false if it holds nothing.
    pub(super) fn drag_held(
        &mut self,
        holder: Holder,
        pos: Point<f64, Logical>,
        now: Duration,
    ) -> bool {
        self.drag_overview(holder, pos, now)
            || self.drag_separator(holder, pos)
            || self.drag_float(holder, pos)
    }

    /// Returns false if this is not what holds the overview.
    fn drag_overview(
        &mut self,
        holder: Holder,
        mut pos: Point<f64, Logical>,
        now: Duration,
    ) -> bool {
        // The mouse can go on to the next screen, whose windows are at this side as well.
        let last = self.usable.to_f64().size - Size::from((1.0, 1.0));
        let corner = self.usable.loc.to_f64();
        pos.x = pos.x.clamp(corner.x, corner.x + last.w.max(0.0));
        pos.y = pos.y.clamp(corner.y, corner.y + last.h.max(0.0));
        let held = self.overview.drag(holder, pos, now);
        self.needs_redraw |= held;
        held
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

    /// Where the separator would be held if it were grabbed at this point: how far from its
    /// middle. `width` is that of its line.
    fn separator_at(&self, holder: Holder, pos: Point<f64, Logical>, width: i32) -> Option<f64> {
        let centre = self.strip.separator()?;
        let (along, across) = self.on_separator(pos);
        let offset = along - centre;
        let (line, handle) = match holder {
            Holder::Finger(_) => (FINGER_REACH, HANDLE_REACH),
            Holder::Mouse | Holder::Pen => (MOUSE_REACH, HANDLE_MOUSE_REACH),
        };
        let on_handle = offset.abs() <= handle.0 && across.abs() <= handle.1;
        let on_line = offset.abs() <= f64::from(width) / 2.0 + line;
        (on_handle || on_line).then_some(offset)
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

    /// Returns false if this held no separator.
    fn let_go_of_separator(&mut self, holder: Holder) -> bool {
        let held = self.separator_drag.is_some_and(|(by, _)| by == holder);
        if held {
            self.separator_drag = None;
            self.needs_redraw = true;
        }
        held
    }
}

impl App {
    /// Returns whether this press on a screen is for something of tapwm's own.
    pub(super) fn press_control(
        &mut self,
        id: MonitorId,
        holder: Holder,
        pos: Point<f64, Logical>,
    ) -> bool {
        self.press_problems(id, holder, pos)
            || self.press_overview(id, holder, pos)
            || self.grab_float(id, holder, pos)
            || self.grab_separator(id, holder, pos)
    }

    /// Let go of what is held on a screen. Returns false if that is nothing.
    pub(super) fn release_held(&mut self, id: MonitorId, holder: Holder) -> bool {
        self.release_overview(id, holder)
            || self.release_separator(id, holder)
            || self.release_float(id, holder)
    }

    /// Returns whether this press on a screen is for its overview.
    pub(super) fn press_overview(
        &mut self,
        id: MonitorId,
        holder: Holder,
        pos: Point<f64, Logical>,
    ) -> bool {
        let is_for_it = |monitor: &Monitor| {
            monitor.overview.is_open() && monitor.layer_surface_under(&ABOVE, pos).is_none()
        };
        if !self.monitors.get(id).is_some_and(is_for_it) {
            return false;
        }
        self.focused_layer = None;
        // A press outside an open launcher only closes that.
        if self.dismiss_launcher_outside(None) {
            return true;
        }
        let now = self.now();
        if let Some(monitor) = self.monitors.get_mut(id) {
            monitor.overview.press(holder, pos, now);
        }
        let timer = Timer::from_duration(overview::HOLD_TIME);
        let timer = self.loop_handle.insert_source(timer, move |_, _, app| {
            let now = app.now();
            if let Some(monitor) = app.monitors.get_mut(id) {
                monitor.needs_redraw |= monitor.overview.hold(holder, now);
            }
            TimeoutAction::Drop
        });
        if let Err(err) = timer {
            warn!(%err, "could not time a press");
        }
        true
    }

    /// The mouse wheel or two fingers on a touchpad move the row of windows. Returns false if
    /// there is none under the mouse.
    pub(super) fn scroll_overview<B: InputBackend>(&mut self, event: &B::PointerAxisEvent) -> bool {
        let speed = self.settings.config.touchpad.scroll_speed;
        let monitor = self.monitors.with_pointer_mut();
        let at = self.input.pointer.current_location() - monitor.origin();
        if !monitor.overview.is_open() || monitor.layer_surface_under(&ABOVE, at).is_some() {
            return false;
        }
        for axis in [Axis::Horizontal, Axis::Vertical] {
            if event.source() == AxisSource::Finger {
                match event.amount(axis) {
                    Some(0.0) => monitor.overview.settle(),
                    Some(amount) => monitor.overview.scroll(amount * speed),
                    None => {}
                }
            } else {
                let steps = event.amount_v120(axis).or(event.amount(axis));
                let steps = steps.filter(|steps| *steps != 0.0);
                if let Some(steps) = steps {
                    monitor.overview.step(steps.signum());
                }
            }
        }
        monitor.needs_redraw = true;
        true
    }

    pub(super) fn release_overview(&mut self, id: MonitorId, holder: Holder) -> bool {
        let now = self.now();
        let Some(monitor) = self.monitors.get_mut(id) else {
            return false;
        };
        let Some(outcome) = monitor.overview.release(holder, now) else {
            return false;
        };
        monitor.needs_redraw = true;
        match outcome {
            Outcome::Nothing => {}
            Outcome::Leave(window) => self.go_to(&window),
            Outcome::Beside(point) => {
                if !self.tap_overview_button(id, point) {
                    self.go_back_from_overview(id);
                }
            }
            Outcome::Visit(monitor) => {
                self.leave_overview(id);
                self.monitors.use_one(monitor);
            }
            Outcome::Close(window) => self.close_window(&window),
            Outcome::Move(window, monitor, to) => self.move_screenful(&window, monitor, to),
        }
        true
    }

    /// Keys that work in the overview without Super.
    pub(super) fn overview_key(&self, key: Keysym) -> Option<Shortcut> {
        let is_open = self.monitors.in_use().overview.is_open();
        if !is_open || self.input.keyboard.current_focus().is_some() {
            return None;
        }
        Some(match key {
            Keysym::Left => Shortcut::Command(Command::Action(ActionKind::FocusLeft)),
            Keysym::Right => Shortcut::Command(Command::Action(ActionKind::FocusRight)),
            Keysym::Return | Keysym::Escape => Shortcut::Pick,
            _ => return None,
        })
    }

    /// Start dragging the separator of a screen if it is at this point.
    pub(super) fn grab_separator(
        &mut self,
        id: MonitorId,
        holder: Holder,
        pos: Point<f64, Logical>,
    ) -> bool {
        let Some(monitor) = self.monitors.get_mut(id) else {
            return false;
        };
        if monitor.separator_drag.is_some()
            || self.lock.is_locked()
            || !monitor.usable.to_f64().contains(pos)
            || monitor.is_on_float(pos)
            || monitor.layer_surface_under(&ABOVE, pos).is_some()
        {
            return false;
        }
        let width = self.settings.config.separator_width;
        let Some(offset) = monitor.separator_at(holder, pos, width) else {
            return false;
        };
        monitor.separator_drag = Some((holder, offset));
        monitor.needs_redraw = true;
        self.report("Separator grabbed");
        true
    }

    pub(super) fn release_separator(&mut self, id: MonitorId, holder: Holder) -> bool {
        let monitor = self.monitors.get_mut(id);
        let held = monitor.is_some_and(|monitor| monitor.let_go_of_separator(holder));
        if held {
            self.report("Separator released");
        }
        held
    }
}
