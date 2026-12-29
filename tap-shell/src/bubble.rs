//! Shows a new notification. It grows out of the piece of the window that it is from.

use std::{error::Error, rc::Rc, time::Duration};

use wayland_client::{
    protocol::{wl_buffer::WlBuffer, wl_output::WlOutput, wl_surface::WlSurface},
    QueueHandle,
};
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
/// How long it stays, in milliseconds, unless the app has a wish within these bounds.
const STAY: u64 = 8000;
const STAY_BOUNDS: (i32, i32) = (3000, 20000);
/// Before a finger does something else than a tap.
const SLOP: f64 = 10.0;
/// It goes when it is pushed this far.
const FAR: f64 = 80.0;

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
    text: Option<BubbleText>,
    places: Places,
    out: Spring,
    /// How far a finger has pushed it aside.
    aside: Spring,
    finger: Option<(i32, (f64, f64), bool)>,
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
        let mut bubble = Self {
            view,
            scale,
            note,
            from,
            screen,
            card,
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
        let (_, start, moved) = self.finger?;
        self.button(start).filter(|_| !moved)
    }

    pub fn down(&mut self, id: i32, pos: (f64, f64)) {
        if self.finger.is_none() && !self.is_closing() {
            self.finger = Some((id, pos, false));
            self.card.needs_draw = true;
        }
    }

    pub fn motion(&mut self, id: i32, pos: (f64, f64)) {
        let Some((_, start, moved)) = self.finger.as_mut().filter(|finger| finger.0 == id) else {
            return;
        };
        let way = (pos.0 - start.0, pos.1 - start.1);
        if !*moved && way.0.hypot(way.1) > SLOP {
            *moved = true;
            self.card.needs_draw = true;
        }
        if *moved {
            self.aside.jump(way.0);
        }
    }

    pub fn up(&mut self, id: i32) -> Option<Act> {
        let (_, start, moved) = self.finger.take_if(|finger| finger.0 == id)?;
        self.card.needs_draw = true;
        if !moved {
            return Some(self.button(start).map_or(Act::Open, Act::Press));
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

    pub fn draw(
        &mut self,
        now: Duration,
        labels: &mut Labels,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        let _span = tap_profile::span("notification");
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
                self.card.place(size, [0, 0, ABOVE as i32, left as i32]);
                self.card.prepare();
            }
            return Ok(());
        }
        let passed = now.saturating_sub(self.ticked);
        self.ticked = now;
        self.card.needs_draw |= self.out.is_moving();
        self.out.tick(passed, 1.0, 0.004);
        self.aside.tick(passed, 1.0, 0.5);
        let margins = [0, 0, ABOVE as i32, (left + self.aside.now).round() as i32];
        self.card.place(size, margins);
        if self.is_moving() {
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
            out: self.out.now,
            lit: self.lit(),
        };
        let paint = |canvas: &mut Canvas| canvas.bubble(labels, &look);
        self.card.draw(self.scale, globals, qh, paint)
    }

    pub fn destroy(&self) {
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
}
