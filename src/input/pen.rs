//! A pen on the tablet's screen, or its eraser. Apps that ask for pens get all it can tell. For
//! all else it is a mouse, whose left button is the tip. It is never part of a gesture.

use std::time::Duration;

use smithay::{
    backend::input::{
        ButtonState, Device, InputBackend, TabletToolCapabilities, TabletToolDescriptor,
        TabletToolEvent,
    },
    input::pointer::{CursorImageStatus, MotionEvent},
    reexports::{
        wayland_protocols::wp::tablet::zv2::server::zwp_tablet_seat_v2::ZwpTabletSeatV2,
        wayland_server::{backend::ClientId, protocol::wl_surface::WlSurface, Resource},
    },
    utils::{Logical, Point, Serial, SERIAL_COUNTER},
    wayland::tablet_manager::{
        TabletDescriptor, TabletHandle, TabletSeatHandler, TabletSeatTrait, TabletToolHandle,
    },
};

use super::{micros, millis, Holder};
use crate::{floating::AppDrag, state::App};

/// Buttons of a mouse and of a pen, from linux/input-event-codes.h.
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
const BTN_STYLUS2: u32 = 0x14c;

type Focus = (WlSurface, Point<f64, Logical>);

/// Where a pen is, and what changed about it.
#[derive(Debug, Clone)]
pub struct PenEvent {
    pub tool: TabletToolDescriptor,
    /// The device that notices the pen.
    pub digitizer: TabletDescriptor,
    /// On the tablet's screen.
    pub pos: Point<f64, Logical>,
    pub time: Duration,
    pub axes: Axes,
}

/// What a pen can tell besides its place, as far as it changed.
#[derive(Debug, Clone, Default)]
pub struct Axes {
    pub pressure: Option<f64>,
    pub distance: Option<f64>,
    pub tilt: Option<(f64, f64)>,
    pub rotation: Option<f64>,
    pub slider: Option<f64>,
    /// In degrees and in clicks.
    pub wheel: Option<(f64, i32)>,
}

impl Axes {
    fn of<B: InputBackend>(event: &impl TabletToolEvent<B>) -> Self {
        let can = event.tool().capabilities;
        let changed = |axis, has_changed: bool| has_changed && can.contains(axis);
        use TabletToolCapabilities as Can;
        Self {
            pressure: changed(Can::PRESSURE, event.pressure_has_changed())
                .then(|| event.pressure()),
            distance: changed(Can::DISTANCE, event.distance_has_changed())
                .then(|| event.distance()),
            tilt: changed(Can::TILT, event.tilt_has_changed()).then(|| event.tilt()),
            rotation: changed(Can::ROTATION, event.rotation_has_changed())
                .then(|| event.rotation()),
            slider: changed(Can::SLIDER, event.slider_has_changed())
                .then(|| event.slider_position()),
            wheel: changed(Can::WHEEL, event.wheel_has_changed())
                .then(|| (event.wheel_delta(), event.wheel_delta_discrete())),
        }
    }

    /// They reach the app with the next motion.
    fn send(&self, handle: &TabletToolHandle) {
        if let Some(pressure) = self.pressure {
            handle.pressure(pressure);
        }
        if let Some(distance) = self.distance {
            handle.distance(distance);
        }
        if let Some(tilt) = self.tilt {
            handle.tilt(tilt);
        }
        if let Some(rotation) = self.rotation {
            handle.rotation(rotation);
        }
        if let Some(slider) = self.slider {
            handle.slider_position(slider);
        }
        if let Some((degrees, clicks)) = self.wheel {
            handle.wheel(degrees, clicks);
        }
    }
}

/// The pen that is near the screen, if there is one.
#[derive(Debug, Default)]
pub struct Pen {
    near: Option<Near>,
}

#[derive(Debug)]
struct Near {
    tool: TabletToolDescriptor,
    handle: TabletToolHandle,
    digitizer: TabletHandle,
    pos: Point<f64, Logical>,
    over: Over,
    /// What the tip pressed on, until it lifts.
    tip: Option<Tip>,
    /// Buttons that are down, and whether an app got them as those of a pen.
    buttons: Vec<(u32, bool)>,
    /// The last program below it, and whether that asked for pens.
    program: Option<(ClientId, bool)>,
    /// What that program wants the pointer to look like.
    image: CursorImageStatus,
}

/// What gets the pen while its tip is up.
#[derive(Debug, Clone, PartialEq)]
enum Over {
    Nothing,
    /// A surface of an app that asked for pens.
    App(WlSurface),
    /// Anything else, for which it moves the mouse pointer.
    Pointer,
}

#[derive(Debug, Clone)]
enum Tip {
    /// The app keeps the pen, also beyond its edge.
    App {
        focus: Focus,
        serial: Serial,
        start: Point<f64, Logical>,
    },
    Pointer,
    /// Something of tapwm's own, such as the separator.
    Control,
}

impl Near {
    /// Take the pen away from the app that has it.
    fn leave_app(&mut self, time: u32) {
        if !matches!(self.over, Over::App(_)) {
            return;
        }
        self.handle.tip_up(time);
        self.buttons.retain(|&(button, is_app)| {
            if is_app {
                let serial = SERIAL_COUNTER.next_serial();
                self.handle
                    .button(button, ButtonState::Released, serial, time);
            }
            !is_app
        });
        self.handle.proximity_out(time);
        self.over = Over::Nothing;
    }

    /// Move the pen on a surface of an app that asked for pens.
    fn move_on_app(&mut self, focus: Focus, event: &PenEvent) {
        let time = millis(event.time);
        let over = Over::App(focus.0.clone());
        if self.over != over {
            self.leave_app(time);
            self.over = over;
            // Smithay only says where the pen is when it arrives. The rest needs a motion.
            self.send_motion(focus.clone(), time);
        }
        event.axes.send(&self.handle);
        self.send_motion(focus, time);
    }

    fn send_motion(&self, focus: Focus, time: u32) {
        let serial = SERIAL_COUNTER.next_serial();
        self.handle
            .motion(self.pos, Some(focus), &self.digitizer, serial, time);
    }
}

impl Pen {
    /// Where a pen is on an app that asked for pens, and what the app wants to see there.
    pub fn cursor(&self) -> Option<(Point<f64, Logical>, &CursorImageStatus)> {
        let near = self.near.as_ref()?;
        matches!(near.over, Over::App(_)).then_some((near.pos, &near.image))
    }

    /// The surface that the tip is on, and the serial of when it landed.
    pub fn app_below_tip(&self) -> Option<(&WlSurface, Serial)> {
        match self.near.as_ref()?.tip.as_ref()? {
            Tip::App { focus, serial, .. } => Some((&focus.0, *serial)),
            _ => None,
        }
    }
}

/// What the buttons of a pen are on a mouse.
fn mouse_button(button: u32) -> u32 {
    if button == BTN_STYLUS2 {
        BTN_MIDDLE
    } else {
        BTN_RIGHT
    }
}

impl TabletSeatHandler for App {
    fn tablet_tool_image(&mut self, tool: &TabletToolDescriptor, image: CursorImageStatus) {
        if let Some(near) = self.input.pen.near.as_mut().filter(|n| n.tool == *tool) {
            near.image = image;
            self.monitors.tablet_mut().needs_redraw = true;
        }
    }
}

impl App {
    pub(super) fn pen_event<B: InputBackend>(&self, event: &impl TabletToolEvent<B>) -> PenEvent {
        PenEvent {
            tool: event.tool(),
            digitizer: TabletDescriptor::from(&event.device()),
            pos: self.place_on_tablet(event),
            time: micros(event.time()),
            axes: Axes::of(event),
        }
    }

    /// A device that notices pens was connected.
    pub fn digitizer_added(&mut self, device: &impl Device) {
        let seat = self.input.seat.tablet_seat();
        seat.add_tablet::<App>(&self.display, &TabletDescriptor::from(device));
    }

    pub fn digitizer_removed(&mut self, device: &impl Device) {
        self.pen_left(self.now());
        let seat = self.input.seat.tablet_seat();
        seat.remove_tablet(&TabletDescriptor::from(device));
        if seat.count_tablets() == 0 {
            seat.clear_tools();
        }
    }

    /// The pen came near the screen, or moved.
    pub fn pen_moved(&mut self, event: &PenEvent) {
        if !self.monitors.tablet().enabled {
            return;
        }
        let tip = self.pen_near(event).tip.clone();
        let time = millis(event.time);
        match tip {
            None => self.pen_hovers(event),
            Some(Tip::App { focus, .. }) => self.pen_near(event).move_on_app(focus, event),
            Some(Tip::Pointer) => self.move_pointer_to_pen(event.pos, time),
            Some(Tip::Control) => {
                let now = self.now();
                let tablet = self.monitors.tablet_mut();
                tablet.drag_held(Holder::Pen, event.pos, now);
            }
        }
        self.text_fields.tap.moved(Holder::Pen, event.pos);
        if self.input.pen.cursor().is_some() {
            self.monitors.tablet_mut().needs_redraw = true;
        }
    }

    /// The tip touched the screen.
    pub fn pen_down(&mut self, event: &PenEvent) {
        if !self.monitors.tablet().enabled {
            return;
        }
        self.settle_keyboard_doubt();
        self.pen_moved(event);
        if self.pen_near(event).tip.is_some() {
            return;
        }
        let pos = event.pos;
        let under = self.surface_under(self.monitors.tablet(), pos);
        let client = under.as_ref().and_then(|(surface, _)| surface.client());
        let client = client.map(|client| client.id());
        let tap = &mut self.text_fields.tap;
        tap.down(Holder::Pen, pos, event.time, client);

        let tip = self.press_pen(event, under);
        let near = self.pen_near(event);
        if matches!(tip, Tip::Control) {
            near.leave_app(millis(event.time));
        }
        near.tip = Some(tip);
    }

    /// Give the tip to whatever is below it. Returns what that is.
    fn press_pen(&mut self, event: &PenEvent, under: Option<Focus>) -> Tip {
        let (pos, time) = (event.pos, millis(event.time));
        let monitor = self.monitors.tablet();
        let tablet = monitor.id;
        if !self.is_on_keys(monitor, pos) {
            self.monitors.use_one(tablet);
        }
        if self.press_control(tablet, Holder::Pen, pos) {
            return Tip::Control;
        }
        let is_on_app = matches!(self.pen_near(event).over, Over::App(_));
        let Some(focus) = under.filter(|_| is_on_app) else {
            self.pointer_button(BTN_LEFT, ButtonState::Pressed, time);
            return Tip::Pointer;
        };
        if !self.lock.is_locked() {
            let surface = Some(&focus.0);
            self.dismiss_popups_outside(surface);
            self.focus_touched_layer(surface);
            if self.dismiss_launcher_outside(surface) {
                // This only closes the launcher.
                return Tip::Control;
            }
            self.focus_touched_window(surface);
        }
        let serial = SERIAL_COUNTER.next_serial();
        self.pen_near(event).handle.tip_down(serial, time);
        Tip::App {
            focus,
            serial,
            start: pos,
        }
    }

    /// The tip was lifted.
    pub fn pen_up(&mut self, event: &PenEvent) {
        self.pen_moved(event);
        let near = self.pen_near(event);
        let Some(tip) = near.tip.take() else {
            return;
        };
        let time = millis(event.time);
        match tip {
            Tip::App { .. } => near.handle.tip_up(time),
            Tip::Pointer => self.pointer_button(BTN_LEFT, ButtonState::Released, time),
            Tip::Control => {
                self.release_problems(Holder::Pen);
                self.release_held(self.monitors.tablet().id, Holder::Pen);
                self.text_fields.tap.cancel();
            }
        }
        if let Some(client) = self.text_fields.tap.up(Holder::Pen, event.time) {
            self.tapped_app(client);
        }
    }

    /// A button on the side of the pen.
    pub fn pen_button(&mut self, event: &PenEvent, button: u32, state: ButtonState) {
        self.pen_moved(event);
        let time = millis(event.time);
        let near = self.pen_near(event);
        let is_app = match state {
            ButtonState::Pressed => {
                if matches!(near.tip, Some(Tip::Control)) {
                    return;
                }
                let is_app = matches!(near.over, Over::App(_));
                near.buttons.push((button, is_app));
                is_app
            }
            ButtonState::Released => {
                // Nobody has it if the app lost the pen meanwhile.
                let index = near.buttons.iter().position(|(held, _)| *held == button);
                let Some(index) = index else { return };
                near.buttons.remove(index).1
            }
        };
        if is_app {
            let serial = SERIAL_COUNTER.next_serial();
            near.handle.button(button, state, serial, time);
        } else {
            self.pointer_button(mouse_button(button), state, time);
        }
    }

    /// The pen is too far away to be noticed, or nothing should get it any more. That ends
    /// whatever it was doing.
    pub fn pen_left(&mut self, time: Duration) {
        let Some(mut near) = self.input.pen.near.take() else {
            return;
        };
        let now = self.now();
        let time = millis(time);
        near.leave_app(time);
        match near.tip {
            Some(Tip::Pointer) => self.pointer_button(BTN_LEFT, ButtonState::Released, time),
            Some(Tip::Control) => {
                let tablet = self.monitors.tablet_mut();
                let id = tablet.id;
                tablet.overview.cancel(Holder::Pen, now);
                self.release_problems(Holder::Pen);
                self.release_held(id, Holder::Pen);
            }
            _ => {}
        }
        for (button, _) in near.buttons {
            self.pointer_button(mouse_button(button), ButtonState::Released, time);
        }
        if near.over == Over::Pointer {
            self.take_pointer_away(time);
        }
        if near.tip.is_some() {
            self.text_fields.tap.cancel();
        }
        self.monitors.tablet_mut().needs_redraw = true;
    }

    /// Take the pen away from the app that its tip is on, for dragging the app's window.
    pub fn take_pen_drag(&mut self) -> Option<AppDrag> {
        let time = millis(self.now());
        let near = self.input.pen.near.as_mut()?;
        let Some(Tip::App { start, .. }) = near.tip else {
            return None;
        };
        near.leave_app(time);
        near.tip = Some(Tip::Control);
        Some(AppDrag {
            holder: Holder::Pen,
            start,
            pos: near.pos,
        })
    }

    /// The pen near the screen, which is this one from now on.
    fn pen_near(&mut self, event: &PenEvent) -> &mut Near {
        let pen = &self.input.pen;
        if pen.near.as_ref().is_some_and(|n| n.tool != event.tool) {
            // Turned around to the eraser, for example.
            self.pen_left(event.time);
        }
        let near = match self.input.pen.near.take() {
            Some(near) => Near {
                pos: event.pos,
                ..near
            },
            None => {
                let display = self.display.clone();
                let seat = self.input.seat.tablet_seat();
                Near {
                    tool: event.tool.clone(),
                    handle: seat.add_tool::<App>(self, &display, &event.tool),
                    digitizer: seat.add_tablet::<App>(&display, &event.digitizer),
                    pos: event.pos,
                    over: Over::Nothing,
                    tip: None,
                    buttons: Vec::new(),
                    program: None,
                    image: CursorImageStatus::Hidden,
                }
            }
        };
        self.input.pen.near.insert(near)
    }

    /// The pen is above the screen.
    fn pen_hovers(&mut self, event: &PenEvent) {
        let time = millis(event.time);
        let under = self.surface_under(self.monitors.tablet(), event.pos);
        match under.filter(|(surface, _)| self.asked_for_pens(event, surface)) {
            Some(focus) => {
                if self.pen_near(event).over == Over::Pointer {
                    self.take_pointer_away(time);
                }
                self.show_cursor(false);
                self.pen_near(event).move_on_app(focus, event);
            }
            None => {
                let near = self.pen_near(event);
                near.leave_app(time);
                near.over = Over::Pointer;
                self.move_pointer_to_pen(event.pos, time);
            }
        }
    }

    /// Whether the program of this surface asked for pens.
    fn asked_for_pens(&mut self, event: &PenEvent, surface: &WlSurface) -> bool {
        let Some(client) = surface.client().map(|client| client.id()) else {
            return false;
        };
        match &self.pen_near(event).program {
            Some((known, asked)) if *known == client => *asked,
            _ => {
                let asked = !self.objects_of::<ZwpTabletSeatV2>(&client).is_empty();
                let near = self.pen_near(event);
                near.program = Some((client, asked));
                near.image = CursorImageStatus::Hidden;
                asked
            }
        }
    }

    fn move_pointer_to_pen(&mut self, pos: Point<f64, Logical>, time: u32) {
        let pos = self.lead_pointer(pos + self.monitors.tablet().origin());
        self.pointer_moved(pos, time);
    }

    /// Nothing is below the mouse pointer any more, as the pen that moved it is gone.
    fn take_pointer_away(&mut self, time: u32) {
        self.show_cursor(false);
        self.input.pointer_corner = None;
        let pointer = self.input.pointer.clone();
        let event = MotionEvent {
            location: pointer.current_location(),
            serial: SERIAL_COUNTER.next_serial(),
            time,
        };
        pointer.motion(self, None, &event);
        pointer.frame(self);
    }
}
