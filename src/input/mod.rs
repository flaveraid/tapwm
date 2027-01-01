//! Routes input from any backend to gestures, shortcuts or the focused app.

mod dispatch;
mod grabs;
mod pen;
mod pointer;
mod touch;
mod touchpad;

pub use dispatch::{shortcut, Shortcut};
pub use pen::{Axes, Pen, PenEvent};
pub use touch::TouchOwner;
pub use touchpad::TouchpadGesture;

use std::{collections::HashMap, error::Error, time::Duration};

use smithay::{
    backend::input::{
        AbsolutePositionEvent, ButtonState, Event, GestureBeginEvent, GestureEndEvent,
        GesturePinchUpdateEvent, GestureSwipeUpdateEvent, InputBackend, InputEvent, KeyState,
        KeyboardKeyEvent, PointerButtonEvent, PointerMotionEvent, ProximityState,
        TabletToolButtonEvent, TabletToolProximityEvent, TabletToolTipEvent, TabletToolTipState,
        TouchEvent, TouchSlot,
    },
    input::{
        keyboard::{KeyboardHandle, Keycode, XkbConfig},
        pointer::{GesturePinchUpdateEvent as PinchUpdate, PointerHandle, RelativeMotionEvent},
        touch::TouchHandle,
        Seat, SeatState,
    },
    reexports::{
        calloop::RegistrationToken,
        wayland_server::{protocol::wl_surface::WlSurface, DisplayHandle},
    },
    utils::{Logical, Point},
};

use crate::{
    config::Gestures,
    gesture::Recognizer,
    monitors::{Monitor, MonitorId},
    state::App,
    touches::Touches,
};
use touch::TrackedTouch;

/// What is holding something of tapwm's own, such as the separator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Holder {
    Finger(TouchSlot),
    Mouse,
    Pen,
}

/// Whether this turns the screen on again, as touching it does. Letting go of the key that turned it off
/// must not.
fn wakes<B: InputBackend>(event: &InputEvent<B>) -> bool {
    match event {
        InputEvent::Keyboard { event } => event.state() == KeyState::Pressed,
        InputEvent::PointerButton { event } => event.state() == ButtonState::Pressed,
        InputEvent::TabletToolTip { event } => event.tip_state() == TabletToolTipState::Down,
        InputEvent::PointerMotion { .. }
        | InputEvent::PointerAxis { .. }
        | InputEvent::GestureSwipeBegin { .. }
        | InputEvent::GesturePinchBegin { .. } => true,
        _ => false,
    }
}

/// Whether this is a pen that does not touch the screen. One that is kept on the side of the tablet
/// can be close enough for that.
fn hovers<B: InputBackend>(event: &InputEvent<B>) -> bool {
    matches!(
        event,
        InputEvent::TabletToolProximity { .. } | InputEvent::TabletToolAxis { .. }
    )
}

/// What fingers, a pen, the mouse, the touchpad and the keyboard are doing.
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
    /// What fingers on a touchpad do in the app under the pointer, if tapwm has no use for them.
    app_gesture: Option<TouchpadGesture>,
    /// Runs out when fingers have been held back from the app for too long.
    hold_timer: Option<RegistrationToken>,
    /// These run out when fingers have stayed where they are for long enough to be a gesture.
    touchscreen_hold_timer: Option<RegistrationToken>,
    touchpad_hold_timer: Option<RegistrationToken>,

    /// The fingers on the touchscreen, and which subsystem owns each one.
    slots: HashMap<TouchSlot, TrackedTouch>,
    /// The dots that show where fingers are.
    pub touches: Touches,

    pub pen: Pen,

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
            app_gesture: None,
            hold_timer: None,
            touchscreen_hold_timer: None,
            touchpad_hold_timer: None,
            slots: HashMap::new(),
            touches: Touches::default(),
            pen: Pen::default(),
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
}

impl App {
    pub fn process_input<B: InputBackend>(&mut self, event: InputEvent<B>) {
        if self.screen.is_off() && hovers(&event) {
            self.pen_left(self.now());
            return;
        }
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
            InputEvent::PointerAxis { event } => self.pointer_axis::<B>(&event),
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
            InputEvent::TabletToolProximity { event } => match event.state() {
                ProximityState::In => self.pen_moved(&self.pen_event(&event)),
                ProximityState::Out => self.pen_left(micros(event.time())),
            },
            InputEvent::TabletToolAxis { event } => self.pen_moved(&self.pen_event(&event)),
            InputEvent::TabletToolTip { event } => {
                let pen = self.pen_event(&event);
                match event.tip_state() {
                    TabletToolTipState::Down => self.pen_down(&pen),
                    TabletToolTipState::Up => self.pen_up(&pen),
                }
            }
            InputEvent::TabletToolButton { event } => {
                let pen = self.pen_event(&event);
                self.pen_button(&pen, event.button(), event.button_state());
            }
            InputEvent::GestureSwipeBegin { event } => {
                self.touchpad_begin(
                    TouchpadGesture::Swipe,
                    event.fingers(),
                    micros(event.time()),
                );
            }
            InputEvent::GestureSwipeUpdate { event } => {
                self.touchpad_motion(event.delta(), micros(event.time()));
            }
            InputEvent::GestureSwipeEnd { event } => {
                self.touchpad_end(event.cancelled(), micros(event.time()));
            }
            InputEvent::GesturePinchBegin { event } => {
                self.touchpad_begin(
                    TouchpadGesture::Pinch,
                    event.fingers(),
                    micros(event.time()),
                );
            }
            InputEvent::GesturePinchUpdate { event } => {
                self.touchpad_pinch(
                    &PinchUpdate {
                        time: event.time_msec(),
                        delta: event.delta(),
                        scale: event.scale(),
                        rotation: event.rotation(),
                    },
                    micros(event.time()),
                );
            }
            InputEvent::GesturePinchEnd { event } => {
                self.touchpad_end(event.cancelled(), micros(event.time()));
            }
            InputEvent::GestureHoldBegin { event } => {
                self.touchpad_begin(TouchpadGesture::Hold, event.fingers(), micros(event.time()));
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

    /// Whether there is an on-screen keyboard at this point of a screen.
    pub fn is_on_keys(&self, monitor: &Monitor, pos: Point<f64, Logical>) -> bool {
        self.surface_under(monitor, pos)
            .is_some_and(|(surface, _)| self.is_on_screen_keyboard(&surface))
    }

    /// Returns whether the screen was off. What woke it should then do nothing else,
    /// because nobody can see what they would be pressing.
    pub(super) fn wake_screen(&mut self) -> bool {
        let was_off = self.screen.is_off();
        self.switch_screen(true);
        was_off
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
}

fn micros(time: u64) -> Duration {
    Duration::from_micros(time)
}

/// Wayland timestamps are 32-bit milliseconds and are allowed to wrap.
fn millis(time: Duration) -> u32 {
    time.as_millis() as u32
}

#[cfg(test)]
mod tests;
