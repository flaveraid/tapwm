//! Shows a new notification. It grows out of the piece of the window that it is from.

use std::{error::Error, rc::Rc, time::Duration};

use tap_gesture::DragGate;
use wayland_client::{
    protocol::{wl_buffer::WlBuffer, wl_output::WlOutput, wl_surface::WlSurface},
    QueueHandle,
};
use wayland_protocols::wp::alpha_modifier::v1::client::wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::Anchor as Edge,
};

use crate::{
    card::Card,
    draw::{BubbleText, Canvas, Labels},
    map::{Rect, SIDE},
    motion::Spring,
    notices::{Note, Urgency},
    view::Part,
    wayland::{Globals, State},
};

const WIDTH: f64 = 360.0;
const PAD: f64 = 14.0;
pub const ICON: f64 = 36.0;
/// Heights of the lines of text, and of the buttons.
pub const TITLE: f64 = 22.0;
pub const LINE: f64 = 19.0;
const BUTTON: f64 = 40.0;
const GAP: f64 = 8.0;
/// Space above the bar.
const ABOVE: f64 = 6.0;
/// How far below its resting position the bubble slides in from when compositor-animated.
const SLIDE: f64 = 16.0;
/// Minimum visibility before a bubble accepts pointer or touch input.
const HIT_OUT: f64 = 0.2;
/// How long it stays, in milliseconds, unless the app has a wish within these bounds.
const STAY: u64 = 8000;
const STAY_BOUNDS: (i32, i32) = (3000, 20000);
/// It goes when it is pushed this far.
const FAR: f64 = 80.0;

fn alpha_factor(out: f64) -> u32 {
    (out.clamp(0.0, 1.0) * f64::from(u32::MAX)).round() as u32
}

/// Computes `(margins, look_out, needs_redraw)` for the current animation frame.
/// When `compositor_alpha` is true, the card is painted once at full size (`look_out = 1.0`)
/// and `out` only drives compositor alpha and bottom margin slide.
fn frame_state(
    compositor_alpha: bool,
    out: f64,
    out_moving: bool,
    left: f64,
    aside: f64,
) -> ([i32; 4], f64, bool) {
    let clamped = out.clamp(0.0, 1.0);
    let bottom = if compositor_alpha {
        (ABOVE - SLIDE * (1.0 - clamped)).round() as i32
    } else {
        ABOVE as i32
    };
    let margins = [0, 0, bottom, (left + aside).round() as i32];
    if compositor_alpha {
        (margins, 1.0, false)
    } else {
        (margins, out, out_moving)
    }
}

/// Where everything goes on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Places {
    pub width: f64,
    pub height: f64,
    pub icon: Rect,
    /// The corner where the text begins.
    pub text: (f64, f64),
    pub buttons: Vec<Rect>,
}

/// The width that text can have on a bubble of this width.
pub fn text_room(width: f64) -> f64 {
    width - 2.0 * PAD - ICON - 12.0
}

pub fn places(width: f64, lines: usize, buttons: usize) -> Places {
    let text = TITLE + lines as f64 * LINE;
    let inner = text.max(ICON);
    let top = PAD + inner + GAP;
    let share = (width - 2.0 * PAD + GAP) / buttons.max(1) as f64;
    let button = |index| Rect {
        x: PAD + index as f64 * share,
        y: top,
        w: share - GAP,
        h: BUTTON,
    };
    let foot = if buttons > 0 { GAP + BUTTON } else { 0.0 };
    Places {
        width,
        height: 2.0 * PAD + inner + foot,
        icon: Rect {
            x: PAD,
            y: PAD,
            w: ICON,
            h: ICON,
        },
        text: (PAD + ICON + 12.0, PAD + (inner - text) / 2.0),
        buttons: (0..buttons).map(button).collect(),
    }
}

/// What someone did with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Open,
    /// One of the buttons.
    Press(usize),
}

pub struct Bubble {
    /// The screen that it is on.
    pub view: u32,
    pub scale: u32,
    pub note: Rc<Note>,
    /// The middle and the width of what it grows out of.
    from: (f64, f64),
    screen: f64,
    pub card: Card,
    alpha: Option<WpAlphaModifierSurfaceV1>,
    sent_alpha: Option<u32>,
    text: Option<BubbleText>,
    places: Places,
    out: Spring,
    /// How far a finger has pushed it aside.
    aside: Spring,
    finger: Option<(i32, DragGate)>,
    until: Option<Duration>,
    pub is_pointed: bool,
    ticked: Duration,
}

impl Bubble {
    pub fn new(
        (view, output, scale): (u32, &WlOutput, u32),
        note: Rc<Note>,
        (from, screen): ((f64, f64), f64),
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Self {
        let card = Card::new(
            (Layer::Overlay, "tap-shell-bubble", Part::Bubble),
            (output, view),
            Edge::Bottom | Edge::Left,
            globals,
            qh,
        );
        let alpha = globals
            .alpha_modifier
            .as_ref()
            .map(|modifier| modifier.get_surface(&card.surface, qh, ()));
        let mut bubble = Self {
            view,
            scale,
            note,
            from,
            screen,
            card,
            alpha,
            sent_alpha: None,
            text: None,
            places: places(WIDTH, 0, 0),
            out: Spring::default(),
            aside: Spring::default(),
            finger: None,
            until: None,
            is_pointed: false,
            ticked: Duration::ZERO,
        };
        bubble.out.to = 1.0;
        bubble
    }

    /// The app has changed what it says.
    pub fn replace(&mut self, note: Rc<Note>) {
        self.note = note;
        self.text = None;
        self.until = None;
        self.out.to = 1.0;
    }

    pub fn is_on(&self, surface: &WlSurface) -> bool {
        self.card.surface == *surface
    }

    pub fn configured(&mut self, serial: u32) {
        self.card.configured(serial);
    }

    pub fn frame_done(&mut self) {
        self.card.frame_done();
    }

    pub fn buffer_released(&mut self, buffer: &WlBuffer) {
        self.card.buffer_released(buffer);
    }

    pub fn close(&mut self) {
        self.out.to = 0.0;
    }

    /// It is on its way out.
    pub fn is_closing(&self) -> bool {
        self.out.to == 0.0 || self.aside.to.abs() > FAR
    }

    pub fn is_gone(&self) -> bool {
        self.is_closing() && !self.out.is_moving() && !self.aside.is_moving()
    }

    // ---- Fingers and the mouse ----

    /// The button at this place.
    fn button(&self, pos: (f64, f64)) -> Option<usize> {
        let mut buttons = self.places.buttons.iter();
        buttons.position(|place| place.contains(pos))
    }

    /// The button under a finger.
    fn lit(&self) -> Option<usize> {
        let (_, gate) = self.finger?;
        self.button(gate.origin()).filter(|_| !gate.is_dragging())
    }

    pub fn down(&mut self, id: i32, pos: (f64, f64)) {
        if self.finger.is_none() && !self.is_closing() && self.out.now >= HIT_OUT {
            self.finger = Some((id, DragGate::standard(pos)));
            self.card.needs_draw = true;
        }
    }

    pub fn motion(&mut self, id: i32, pos: (f64, f64)) {
        let Some((_, gate)) = self.finger.as_mut().filter(|finger| finger.0 == id) else {
            return;
        };
        let was_dragging = gate.is_dragging();
        if gate.update(pos).is_some() {
            if !was_dragging {
                self.card.needs_draw = true;
            }
            self.aside.jump(gate.delta(pos).0);
        }
    }

    pub fn up(&mut self, id: i32) -> Option<Act> {
        let (_, gate) = self.finger.take_if(|finger| finger.0 == id)?;
        self.card.needs_draw = true;
        if !gate.is_dragging() {
            return Some(self.button(gate.origin()).map_or(Act::Open, Act::Press));
        }
        let far = self.aside.now.abs() > FAR;
        self.aside.to = if far {
            self.screen.copysign(self.aside.now)
        } else {
            0.0
        };
        None
    }

    pub fn cancel(&mut self) {
        self.finger = None;
        self.aside.to = 0.0;
        self.card.needs_draw = true;
    }

    // ---- Time ----

    pub fn deadline(&self) -> Option<Duration> {
        self.until.filter(|_| !self.is_closing())
    }

    pub fn is_moving(&self) -> bool {
        self.out.is_moving() || self.aside.is_moving()
    }

    fn set_alpha(&mut self, out: f64) -> bool {
        let Some(modifier) = &self.alpha else {
            return false;
        };
        let factor = alpha_factor(out);
        if self.sent_alpha == Some(factor) {
            return false;
        }
        modifier.set_multiplier(factor);
        self.sent_alpha = Some(factor);
        true
    }

    pub fn draw(
        &mut self,
        now: Duration,
        labels: &mut Labels,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        let is_held = self.is_pointed || self.finger.is_some();
        let stays = self.note.urgency == Urgency::Critical;
        if is_held || stays {
            self.until = None;
        } else if self.until.is_none() {
            let (least, most) = STAY_BOUNDS;
            let time = self.note.time;
            let time = if time > 0 {
                time.clamp(least, most) as u64
            } else {
                STAY
            };
            self.until = Some(now + Duration::from_millis(time));
        } else if self.until.is_some_and(|time| now >= time) {
            self.close();
        }
        if self.text.is_none() {
            let width = WIDTH.min(self.screen - 2.0 * SIDE);
            let text = labels.bubble_text(&self.note, text_room(width), self.scale);
            self.places = places(width, text.lines.len(), self.note.actions.len());
            self.text = Some(text);
            self.card.needs_draw = true;
        }
        let size = (self.places.width, self.places.height);
        let most = (self.screen - size.0 - SIDE).max(SIDE);
        let left = (self.from.0 - size.0 / 2.0).clamp(SIDE, most);
        if !self.card.is_ready() {
            if !self.card.is_configured() {
                self.ticked = now;
                let (margins, _, _) = frame_state(
                    self.alpha.is_some(),
                    self.out.now,
                    false,
                    left,
                    self.aside.now,
                );
                self.card.place(size, margins);
                self.card.prepare();
            }
            return Ok(());
        }
        let passed = now.saturating_sub(self.ticked);
        self.ticked = now;
        let out_moving = self.out.is_moving();
        self.out.tick(passed, 1.0, 0.004);
        self.aside.tick(passed, 1.0, 0.5);
        let (margins, look_out, out_needs_draw) = frame_state(
            self.alpha.is_some(),
            self.out.now,
            out_moving,
            left,
            self.aside.now,
        );
        self.card.needs_draw |= out_needs_draw;
        self.card.place(size, margins);
        let alpha_changed = self.set_alpha(self.out.now);
        // Also commit once on the final tick when the spring settles on the target alpha.
        if self.is_moving() || alpha_changed {
            self.card.go_on();
        }
        let Some(text) = &self.text else {
            return Ok(());
        };
        let look = Look {
            note: &self.note,
            text,
            places: &self.places,
            from: (self.from.0 - left, self.from.1),
            out: look_out,
            lit: self.lit(),
        };
        let paint = |canvas: &mut Canvas| canvas.bubble(labels, &look);
        self.card.draw(self.scale, globals, qh, paint)
    }

    pub fn destroy(&self) {
        if let Some(alpha) = &self.alpha {
            alpha.destroy();
        }
        self.card.destroy();
    }
}

/// Everything to draw.
pub struct Look<'a> {
    pub note: &'a Note,
    pub text: &'a BubbleText,
    pub places: &'a Places,
    /// On the bubble, the middle and the width of what it grows out of.
    pub from: (f64, f64),
    /// From 0 to 1 for all of it.
    pub out: f64,
    pub lit: Option<usize>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_has_its_place() {
        let small = places(WIDTH, 0, 0);
        assert_eq!(small.height, 2.0 * PAD + ICON);
        let large = places(WIDTH, 3, 3);
        let last = large.buttons[2];
        assert!((last.right() - (WIDTH - PAD)).abs() < 0.01);
        assert_eq!(last.y + last.h, large.height - PAD);
        assert!(large.buttons[0].right() < large.buttons[1].x);
        assert!(large.text.1 + TITLE + 3.0 * LINE < last.y);
    }

    #[test]
    fn alpha_factor_clamps_to_unit_range() {
        assert_eq!(alpha_factor(-0.5), 0);
        assert_eq!(alpha_factor(0.0), 0);
        assert_eq!(alpha_factor(1.0), u32::MAX);
        assert_eq!(alpha_factor(1.5), u32::MAX);
        let half = alpha_factor(0.5);
        assert!(half.abs_diff(u32::MAX / 2) <= 1);
    }

    #[test]
    fn compositor_alpha_skips_redraw_and_slides_margin() {
        let (margins, look_out, redraw) = frame_state(true, 0.0, true, 120.0, 0.0);
        assert_eq!(margins, [0, 0, (ABOVE - SLIDE).round() as i32, 120]);
        assert_eq!(look_out, 1.0);
        assert!(!redraw);

        let (margins, look_out, redraw) = frame_state(true, 0.5, true, 120.0, 10.4);
        assert_eq!(margins, [0, 0, (ABOVE - SLIDE * 0.5).round() as i32, 130]);
        assert_eq!(look_out, 1.0);
        assert!(!redraw);

        let (margins, look_out, redraw) = frame_state(true, 1.0, false, 120.0, 0.0);
        assert_eq!(margins, [0, 0, ABOVE as i32, 120]);
        assert_eq!(look_out, 1.0);
        assert!(!redraw);

        // Overshoot clamps cleanly to resting margin.
        let (margins, _, _) = frame_state(true, 1.2, true, 120.0, 0.0);
        assert_eq!(margins[2], ABOVE as i32);
        let (margins, _, _) = frame_state(true, -0.2, true, 120.0, 0.0);
        assert_eq!(margins[2], (ABOVE - SLIDE).round() as i32);
    }

    #[test]
    fn fallback_keeps_cpu_animation_and_fixed_bottom_margin() {
        let (margins, look_out, redraw) = frame_state(false, 0.4, true, 80.0, -5.0);
        assert_eq!(margins, [0, 0, ABOVE as i32, 75]);
        assert_eq!(look_out, 0.4);
        assert!(redraw);

        let (margins, look_out, redraw) = frame_state(false, 1.0, false, 80.0, 0.0);
        assert_eq!(margins, [0, 0, ABOVE as i32, 80]);
        assert_eq!(look_out, 1.0);
        assert!(!redraw);
    }
}
