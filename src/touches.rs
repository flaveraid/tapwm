//! Shows where fingers touch the screen, for demos and recordings. Off unless the settings
//! turn it on.
//!
//! Dots must not give away what is typed, so there are none on on-screen keyboards or while
//! the screen is locked.

use std::time::Duration;

use smithay::{
    backend::{
        allocator::Fourcc,
        input::TouchSlot,
        renderer::{element::memory::MemoryRenderBuffer, Color32F},
    },
    utils::{Logical, Point, Transform},
};

use crate::{colors::Colors, state::App};

/// From the middle of a dot to its rim, in logical pixels.
const RADIUS: f64 = 22.0;
/// Width of the bright ring, and of the dark one around it for bright backgrounds.
const RING: f64 = 2.0;
const OUTLINE: f64 = 1.0;
/// How much there is to see of the inside.
const INSIDE: f64 = 0.35;

/// How long a dot takes to fade once the finger lifts. Without this, one could miss a tap.
const FADE: Duration = Duration::from_millis(250);

#[derive(Debug)]
struct Dot {
    slot: TouchSlot,
    pos: Point<f64, Logical>,
    /// When the finger lifted.
    lifted: Option<Duration>,
    /// Each dot has its own, because the damage tracker tells things apart by it.
    picture: MemoryRenderBuffer,
}

/// The fingers on the tablet's screen, and those that just left it.
#[derive(Debug, Default)]
pub struct Touches {
    dots: Vec<Dot>,
}

/// A dot to draw.
pub struct Shown<'a> {
    pub picture: &'a MemoryRenderBuffer,
    /// Its top left corner.
    pub corner: Point<f64, Logical>,
    pub alpha: f64,
}

impl Touches {
    fn land(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, picture: MemoryRenderBuffer) {
        self.forget(slot);
        self.dots.push(Dot {
            slot,
            pos,
            lifted: None,
            picture,
        });
    }

    /// The dot of a finger that is still down.
    fn held(&mut self, slot: TouchSlot) -> Option<&mut Dot> {
        let mut dots = self.dots.iter_mut();
        dots.find(|dot| dot.slot == slot && dot.lifted.is_none())
    }

    fn forget(&mut self, slot: TouchSlot) {
        self.dots
            .retain(|dot| dot.slot != slot || dot.lifted.is_some());
    }

    /// Take all dots away at once. Fingers that are down get none until they land again.
    pub fn clear(&mut self) {
        self.dots.clear();
    }

    pub fn is_fading(&self) -> bool {
        self.dots.iter().any(|dot| dot.lifted.is_some())
    }

    /// Drop the dots that have faded.
    pub fn tick(&mut self, now: Duration) {
        self.dots.retain(|dot| dot.alpha(now) > 0.0);
    }

    pub fn shown(&self, now: Duration) -> impl Iterator<Item = Shown<'_>> {
        self.dots.iter().map(move |dot| Shown {
            picture: &dot.picture,
            corner: dot.pos - Point::from((RADIUS, RADIUS)),
            alpha: dot.alpha(now),
        })
    }
}

impl Dot {
    fn alpha(&self, now: Duration) -> f64 {
        let Some(lifted) = self.lifted else {
            return 1.0;
        };
        let gone = now.saturating_sub(lifted).as_secs_f64() / FADE.as_secs_f64();
        (1.0 - gone).max(0.0)
    }
}

impl App {
    /// A finger landed on the tablet's screen, whose turn it is.
    pub fn show_touch(&mut self, slot: TouchSlot, pos: Point<f64, Logical>) {
        if !self.config.show_touches || self.lock.is_locked() || self.is_on_keys(pos) {
            return;
        }
        let scale = self.output.as_ref();
        let scale = scale.map_or(1, |output| output.current_scale().integer_scale());
        let picture = paint(&self.colors, scale);
        self.touches.land(slot, pos, picture);
        self.needs_redraw = true;
    }

    pub fn move_shown_touch(&mut self, slot: TouchSlot, pos: Point<f64, Logical>) {
        if self.touches.held(slot).is_none() {
            return;
        }
        if self.is_on_keys(pos) {
            self.touches.forget(slot);
        } else if let Some(dot) = self.touches.held(slot) {
            dot.pos = pos;
        }
        self.needs_redraw = true;
    }

    pub fn fade_shown_touch(&mut self, slot: TouchSlot) {
        let now = self.now();
        if let Some(dot) = self.touches.held(slot) {
            dot.lifted = Some(now);
            self.needs_redraw = true;
        }
    }
}

/// A see-through disc with a bright ring and a dark one around that, so that it stands out
/// from any app.
fn paint(colors: &Colors, scale: i32) -> MemoryRenderBuffer {
    let zoom = f64::from(scale);
    let radius = RADIUS * zoom;
    let size = (2.0 * radius).ceil() as i32;
    let middle = f64::from(size) / 2.0;
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let offset = |at| f64::from(at) + 0.5 - middle;
            let distance = offset(x).hypot(offset(y));
            // How much of the pixel is within a circle.
            let within = |radius: f64| (radius - distance + 0.5).clamp(0.0, 1.0);
            let outline = within(radius);
            let ring = within(radius - OUTLINE * zoom);
            let inside = within(radius - (OUTLINE + RING) * zoom);
            let dark = outline - ring;
            let bright = ring - inside + inside * INSIDE;
            pixels.extend(mix(colors.line, dark, colors.handle_held, bright));
        }
    }
    MemoryRenderBuffer::from_slice(
        &pixels,
        Fourcc::Argb8888,
        (size, size),
        scale,
        Transform::Normal,
        None,
    )
}

/// Two opaque colors that share a pixel, as blue, green, red and alpha.
fn mix(one: Color32F, much: f64, other: Color32F, more: f64) -> [u8; 4] {
    let part = |a: f32, b: f32| {
        let sum = f64::from(a) * much + f64::from(b) * more;
        (sum * 255.0).round() as u8
    };
    [
        part(one.b(), other.b()),
        part(one.g(), other.g()),
        part(one.r(), other.r()),
        part(1.0, 1.0),
    ]
}
