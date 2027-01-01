//! What fingers and the mouse do on the bar.
//!
//! This knows nothing about Wayland. Positions are in logical pixels on the bar's surface.
//! `at` is the time of an event in milliseconds, as the compositor has it, which is what
//! speeds and flicks are measured by. `now` is the time here, for things that happen while a
//! finger keeps still.

use std::time::Duration;

use tap_gesture::Finger;

use crate::map::{self, Look, Piece, Strip};

mod drag;
#[cfg(test)]
mod tests;

pub use drag::{Drag, DragAct};

/// Movement before a finger does something other than tap.
const SLOP: f64 = 8.0;
/// The same while the previews are open.
const OPEN_SLOP: f64 = 12.0;
/// The previews open after this long.
pub const HOLD_TIME: Duration = Duration::from_millis(500);
/// A slide that is over by then is a flick: exactly one window, and the bar stays small.
const FLICK_TIME: Duration = Duration::from_millis(190);
/// The same from when the finger landed, in milliseconds.
const FLICK_WHOLE: f64 = 230.0;
/// A flick has to go this far.
const FLICK_DISTANCE: f64 = 18.0;
/// How far the strip goes along with a finger while that could be a flick, in windows.
const FLICK_PEEK: f64 = 0.6;
/// Finger movement for one window: with short slides, and before others grow the bar.
const SHORT_STEP: f64 = 44.0;
/// The same for fingers that hold on to the windows, and the space that they need at the sides.
const HOLD_STEP: f64 = 84.0;
const HOLD_EDGE: f64 = 70.0;
const PEEK_STEP: f64 = 90.0;
/// Shortest step near the edge of the screen, and the space left there.
const LEAST_STEP: f64 = 12.0;
const EDGE: f64 = 12.0;
/// Letting go at this speed goes one window on, in pixels per second.
const NUDGE: f64 = 100.0;

/// What the bar should do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    /// Move the strip to here, in pages.
    Slide(f64),
    /// Go to a page and let go of the strip.
    Page(usize),
    /// Go to a window, by its number.
    Window(u32),
    /// Make the bar large, and bring it to the finger if this says where that is.
    Grow(Option<f64>),
    /// Make it thin again.
    Shrink,
    /// Show or hide the previews.
    Open(Option<f64>),
    Close,
    /// Go to the empty page, to start something.
    New(usize),
    /// Look for an app or a window.
    Search,
}

/// From the settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    pub start_anywhere: bool,
    pub short_slides: bool,
}

/// What is on the bar at the moment.
pub struct Scene<'a> {
    pub strip: &'a Strip,
    pub needs: &'a [f64],
    pub pieces: &'a [Piece],
    pub look: &'a Look,
    pub options: Options,
    /// The previews are open or opening.
    pub open: bool,
}

impl Scene<'_> {
    /// Whether slides count from where they begin.
    fn is_relative(&self) -> bool {
        !self.look.desktop && (self.options.start_anywhere || self.options.short_slides)
    }

    fn last(&self) -> f64 {
        self.strip.pages as f64
    }

    /// Where a slide goes that began at `from` pages with the finger at `x0`.
    fn slide(&self, x: f64, x0: f64, from: f64) -> f64 {
        if !self.is_relative() {
            return map::pointed_at(self.strip, self.needs, self.look, x);
        }
        let way = x - x0;
        let step = if self.options.short_slides {
            SHORT_STEP
        } else {
            let large = Look {
                grown: 1.0,
                ..*self.look
            };
            map::frame(&large).w / (self.last() + 1.0)
        };
        self.stepped(way, x0, from, step, EDGE)
    }

    /// How far `way` goes in steps of this size, or shorter ones so that all windows on that
    /// side are in reach before the screen ends.
    fn stepped(&self, way: f64, x0: f64, from: f64, step: f64, edge: f64) -> f64 {
        let (windows, room) = if way < 0.0 {
            (from, x0 - edge)
        } else {
            (self.last() - from, self.look.width - x0 - edge)
        };
        let step = if windows > 0.0 {
            (room / windows).clamp(LEAST_STEP, step.max(LEAST_STEP))
        } else {
            step
        };
        (from + way / step).clamp(0.0, self.last())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    /// It has not moved.
    None,
    Sideways,
    /// Up, down, or it has done what it was for.
    Other,
}

/// What the first finger does. Its gate is where it landed.
#[derive(Debug, Clone)]
struct Press {
    landed_at: f64,
    /// When, by the clock here.
    down: Duration,
    way: Way,
    /// Where the finger was when it began to slide, and the page then.
    x0: f64,
    from: f64,
    /// When the slide began.
    slide: Option<Duration>,
    /// The bar is large, so this is no flick.
    big: bool,
    /// Where the strip was last sent.
    to: f64,
    last: f64,
    /// The previews were open when it landed.
    was_open: bool,
    /// It landed on a piece, or near one.
    on_map: bool,
}

/// Fingers that hold on to the windows, not the bar.
#[derive(Debug, Clone, Copy)]
struct Hold {
    x: f64,
    /// How far they had gone when they began to slide, and the page then.
    slide: Option<(f64, f64)>,
    /// Where the strip was last sent.
    to: f64,
}

/// Follows the first finger, or the mouse.
#[derive(Debug, Default)]
pub struct Touch {
    hold: Option<Hold>,
    finger: Option<Finger<Press>>,
    /// A second one is there, too.
    second: Option<i32>,
}

impl Touch {
    pub fn is_down(&self) -> bool {
        self.finger.is_some() || self.hold.is_some()
    }

    /// Whether this finger has only touched the bar so far.
    pub fn is_tap(&self, id: i32) -> bool {
        let is_it = |finger: &Finger<Press>| finger.id() == id && finger.grab.way == Way::None;
        self.finger.as_ref().is_some_and(is_it) && self.second.is_none()
    }

    /// The page that a finger selects while the previews are open.
    #[cfg(test)]
    pub fn selected(&self) -> Option<f64> {
        let hold = self.hold.filter(|hold| hold.slide.is_some());
        let finger = self
            .finger
            .as_ref()
            .filter(|finger| finger.grab.way == Way::Sideways);
        hold.map(|hold| hold.to)
            .or(finger.map(|finger| finger.grab.to))
    }

    /// Fingers hold still on the windows. This opens the previews.
    pub fn hold(&mut self, x: f64, scene: &Scene) -> Vec<Act> {
        self.finger = None;
        self.second = None;
        self.hold = Some(Hold {
            x,
            slide: None,
            to: scene.strip.focus as f64,
        });
        if scene.open {
            return Vec::new();
        }
        let comes = scene.options.start_anywhere && !scene.look.desktop;
        vec![Act::Open(comes.then_some(x))]
    }

    /// They went so far sideways since.
    pub fn hold_to(&mut self, distance: f64, scene: &Scene) -> Vec<Act> {
        let Some(hold) = self.hold.as_mut().filter(|_| scene.open) else {
            return Vec::new();
        };
        if hold.slide.is_none() && distance.abs() > OPEN_SLOP {
            hold.slide = Some((distance, scene.strip.focus as f64));
        }
        let Some((began, from)) = hold.slide else {
            return Vec::new();
        };
        let x = hold.x + began;
        hold.to = scene.stepped(distance - began, x, from, HOLD_STEP, HOLD_EDGE);
        vec![Act::Slide(hold.to)]
    }

    /// They let go. Without a slide the previews stay open, to tap one.
    pub fn hold_end(&mut self, scene: &Scene) -> Vec<Act> {
        let hold = self.hold.take().filter(|hold| hold.slide.is_some());
        match hold {
            Some(hold) if scene.open => vec![Act::Page(hold.to.round() as usize), Act::Close],
            _ => Vec::new(),
        }
    }

    /// The hold was cancelled. Discard it without switching pages, and close previews if open.
    pub fn hold_cancel(&mut self, scene: &Scene) -> Vec<Act> {
        if self.hold.take().is_some() && scene.open {
            vec![Act::Close]
        } else {
            Vec::new()
        }
    }

    /// The bar's surface got higher by this much. It grows at the top, so everything on it is
    /// further down now.
    pub fn moved_down(&mut self, by: f64) {
        if let Some(finger) = &mut self.finger {
            let (x, y) = finger.gate.origin();
            finger.gate.set_origin((x, y + by));
        }
    }

    pub fn down(
        &mut self,
        id: i32,
        pos: (f64, f64),
        at: f64,
        now: Duration,
        scene: &Scene,
    ) -> Vec<Act> {
        if self.hold.is_some() {
            return Vec::new();
        }
        if let Some(finger) = &mut self.finger {
            if finger.grab.way == Way::None && !scene.open {
                self.second = Some(id);
            }
            return Vec::new();
        }
        self.second = None;
        let map = map::frame(scene.look);
        let on_map = (map.x - 8.0..map.right() + 8.0).contains(&pos.0);
        if scene.open {
            if map::search(scene.look).contains(pos) {
                return vec![Act::Close, Act::Search];
            }
            if !on_map || pos.1 < map.y {
                return vec![Act::Close];
            }
        }
        let from = scene.strip.focus as f64;
        let press = Press {
            landed_at: at,
            down: now,
            way: Way::None,
            x0: pos.0,
            from,
            slide: None,
            big: false,
            to: from,
            last: pos.0,
            was_open: scene.open,
            on_map,
        };
        self.finger = Some(Finger::new(id, pos, at, press));
        Vec::new()
    }

    pub fn motion(
        &mut self,
        id: i32,
        pos: (f64, f64),
        at: f64,
        now: Duration,
        scene: &Scene,
    ) -> Vec<Act> {
        let Some(finger) = Finger::track(&mut self.finger, id, pos, at) else {
            return Vec::new();
        };
        let (dx, dy) = finger.gate.delta(pos);
        let press = &mut finger.grab;
        press.last = pos.0;
        if scene.open {
            if press.way == Way::None && dx.abs() > OPEN_SLOP {
                press.way = Way::Sideways;
                press.x0 = pos.0;
                press.from = scene.strip.focus as f64;
            }
            if press.way == Way::Sideways {
                press.to = scene.slide(pos.0, press.x0, press.from);
                return vec![Act::Slide(press.to)];
            }
            return Vec::new();
        }
        if press.way == Way::None && dx.hypot(dy) > SLOP {
            press.way = Way::Other;
            if dx.abs() > dy.abs() && self.second.is_none() {
                let anywhere = scene.options.start_anywhere && !scene.look.desktop;
                if press.on_map || anywhere {
                    press.way = Way::Sideways;
                    press.x0 = pos.0;
                    press.slide = Some(now);
                }
            }
        }
        match press.way {
            Way::Sideways => vec![Act::Slide(aim(finger, pos.0, scene))],
            _ => Vec::new(),
        }
    }

    pub fn up(&mut self, id: i32, at: f64, scene: &Scene) -> Vec<Act> {
        let Some((finger, speed)) = Finger::lift(&mut self.finger, id, at) else {
            return Vec::new();
        };
        let (landed, press) = (finger.gate.origin(), finger.grab);
        if scene.open {
            return match press.way {
                Way::Sideways => vec![Act::Page(press.to.round() as usize), Act::Close],
                // A finger that only opened them can let go.
                Way::None if press.was_open => {
                    let mut acts = tapped(landed, scene);
                    acts.insert(acts.len().min(1), Act::Close);
                    acts
                }
                _ => Vec::new(),
            };
        }
        match press.way {
            Way::None => tapped(landed, scene),
            Way::Other => Vec::new(),
            Way::Sideways => {
                let dx = press.last - landed.0;
                let quick = !press.big || at - press.landed_at < FLICK_WHOLE;
                let one = if dx.abs() > FLICK_DISTANCE {
                    dx.signum()
                } else {
                    0.0
                };
                let mut page = press.to.round();
                if quick {
                    page = press.from + one;
                } else if page == press.from && speed.0 * one > NUDGE {
                    page += one;
                }
                let page = page.clamp(0.0, scene.last()) as usize;
                vec![Act::Page(page), Act::Shrink]
            }
        }
    }

    /// The compositor took the fingers away.
    pub fn cancel(&mut self, scene: &Scene) -> Vec<Act> {
        self.second = None;
        match self.finger.take() {
            Some(finger) if finger.grab.way == Way::Sideways => {
                vec![Act::Page(scene.strip.focus), Act::Close, Act::Shrink]
            }
            Some(_) if scene.open => vec![Act::Close],
            _ => Vec::new(),
        }
    }

    /// When to call `wait` if nothing else happens.
    pub fn deadline(&self, open: bool) -> Option<Duration> {
        let press = &self.finger.as_ref().filter(|_| !open)?.grab;
        match press.way {
            Way::None if self.second.is_none() => Some(press.down + HOLD_TIME),
            Way::Sideways if !press.big => Some(press.slide? + FLICK_TIME),
            _ => None,
        }
    }

    /// The time is up.
    pub fn wait(&mut self, now: Duration, scene: &Scene) -> Vec<Act> {
        if self.deadline(scene.open).is_none_or(|time| now < time) {
            return Vec::new();
        }
        let Some(finger) = &mut self.finger else {
            return Vec::new();
        };
        let come = scene.options.start_anywhere && !scene.look.desktop;
        let come = come.then_some(finger.grab.last);
        if finger.grab.way == Way::None {
            return vec![Act::Open(come)];
        }
        finger.grab.big = true;
        let to = aim(finger, finger.grab.last, scene);
        vec![Act::Grow(come), Act::Slide(to)]
    }
}

/// Where the strip should go for a finger that slides.
fn aim(finger: &mut Finger<Press>, x: f64, scene: &Scene) -> f64 {
    let landed = finger.gate.origin();
    let press = &mut finger.grab;
    let mut to = scene.slide(x, press.x0, press.from);
    if !press.big {
        if !scene.is_relative() {
            to = press.from + (x - landed.0) / PEEK_STEP;
        }
        to = to.clamp(press.from - FLICK_PEEK, press.from + FLICK_PEEK);
    }
    press.to = to.clamp(0.0, scene.last());
    press.to
}

/// Go to what is under a finger. The empty screen is for opening something.
fn tapped(pos: (f64, f64), scene: &Scene) -> Vec<Act> {
    let Some(hit) = map::piece_at(scene.pieces, pos) else {
        return Vec::new();
    };
    let piece = &scene.pieces[hit];
    match piece.window {
        Some(window) => vec![Act::Window(scene.strip.windows[window].id)],
        None => vec![Act::New(piece.page)],
    }
}
