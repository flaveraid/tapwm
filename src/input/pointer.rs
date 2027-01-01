//! The mouse pointer: moving it, its buttons and scrolling.

use smithay::{
    backend::input::{Axis, AxisSource, ButtonState, Event, InputBackend, PointerAxisEvent},
    input::pointer::{AxisFrame, ButtonEvent, MotionEvent, RelativeMotionEvent},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, SERIAL_COUNTER},
};

use super::{millis, Holder};
use crate::{monitors::MonitorId, state::App};

impl App {
    /// The surface under the mouse pointer, and where that starts, as the pointer has it.
    pub(super) fn surface_under_pointer(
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
            self.press_control(id, mouse, at)
        } else {
            self.release_problems(mouse)
                || self.release_overview(id, mouse)
                || self.release_separator(id, mouse)
                // If the app asked for this, it knows about the button.
                || (self.release_float(id, mouse) && !self.input.pointer.is_grabbed())
        }
    }

    /// Move the mouse pointer from where it is.
    pub fn move_pointer(&mut self, event: &RelativeMotionEvent) {
        let pointer = self.input.pointer.clone();
        let from = pointer.current_location();
        let under = self.surface_under_pointer(from);
        pointer.relative_motion(self, under, event);
        if !self.move_pointer_to(from + event.delta, (event.utime / 1000) as u32) {
            pointer.frame(self);
        }
    }

    /// Move the mouse pointer to a point, or as close as it can get. Returns false if an app
    /// has locked it.
    pub(super) fn move_pointer_to(&mut self, pos: Point<f64, Logical>, time: u32) -> bool {
        let Some(pos) = self.constrain_pointer(pos) else {
            // Nothing changes on the screen, unless a touch has hidden the pointer.
            if !self.cursor.visible {
                self.show_cursor(true);
            }
            return false;
        };
        let pos = self.lead_pointer(pos);
        self.pointer_moved(pos, time);
        true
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

    pub(super) fn show_cursor(&mut self, visible: bool) {
        if visible || self.cursor.visible {
            self.monitors.with_pointer_mut().needs_redraw = true;
        }
        self.cursor.visible = visible;
    }

    /// The mouse wheel turned, or two fingers scroll on a touchpad.
    pub(super) fn pointer_axis<B: InputBackend>(&mut self, event: &B::PointerAxisEvent) {
        self.refresh_pointer_focus();
        if self.scroll_overview::<B>(event) {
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
}
