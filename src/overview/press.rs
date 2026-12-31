//! A finger or mouse button on the overview: taps, sliding the row, closing windows and moving
//! screenfuls.

use std::time::Duration;

use smithay::utils::{Logical, Point, Rectangle};
use tap_gesture::{Axis, VelocityTracker};

use super::{Cell, Clock, Overview, Position, Rect};
use crate::{input::Holder, monitors::MonitorId};

/// Movement in logical pixels before a press becomes a swipe.
const SLOP: f64 = 12.0;
/// How much of its height a window has to be moved up to close it.
const CLOSE_FRACTION: f64 = 0.25;
/// How long to hold a window still until it can be moved in any direction. Without that, up
/// means to close it.
pub const HOLD_TIME: Duration = Duration::from_millis(400);
/// How much larger a screenful gets when it is picked up.
const LIFT_ZOOM: f64 = 0.06;
/// Minimum elapsed window when computing overview row release speed.
const MIN_VELOCITY_DT: Duration = Duration::from_millis(8);
/// A window that is held this close to a side moves the row, at this speed in pages per second.
const EDGE: f64 = 48.0;
const EDGE_SPEED: f64 = 1.6;

/// A finger or mouse button that is down on the overview.
#[derive(Debug, Clone)]
pub(super) struct Press<T> {
    holder: Holder,
    pub(super) item: Option<T>,
    began: Point<f64, Logical>,
    since: Duration,
    /// How far up the window was pulled.
    pulled: f64,
    /// It strayed too far to be a tap.
    moved: bool,
    /// Where it is now.
    last: Point<f64, Logical>,
    /// It moves the row, which was here before.
    slides: Option<f64>,
    /// Recent positions with their times.
    trail: VelocityTracker,
    pub(super) lifted: Option<Lifted<T>>,
}

/// A screenful that is being moved to another place.
#[derive(Debug, Clone)]
pub(super) struct Lifted<T> {
    /// Its windows as they were when it was picked up.
    cells: Vec<Cell<T>>,
    pub(super) since: Duration,
    /// How far it was dragged from there.
    by: Point<f64, Logical>,
    /// Where it was, and where it goes.
    from: Position,
    pub(super) to: Position,
}

impl<T: PartialEq + Clone> Press<T> {
    /// Pick up the screenful that the window is on.
    fn lift(&mut self, cells: &[Cell<T>], now: Duration) {
        let Some(page) = cells
            .iter()
            .find(|cell| Some(&cell.item) == self.item.as_ref())
            .map(|cell| cell.page)
        else {
            return;
        };
        self.lifted = Some(Lifted {
            cells: cells.iter().filter(|c| c.page == page).cloned().collect(),
            since: now,
            by: Point::default(),
            from: page,
            to: page,
        });
    }

    /// Where a window that is held shows, if this is one.
    pub(super) fn place(&self, cell: &Cell<T>, clock: Clock) -> Option<Rect> {
        if let Some(lifted) = &self.lifted {
            let cell = lifted.cells.iter().find(|held| held.item == cell.item)?;
            let place = cell.at(clock);
            // It grows around the finger.
            let zoom = 1.0 + LIFT_ZOOM * clock.progress(lifted.since);
            let corner = self.began + (place.loc - self.began).upscale(zoom) + lifted.by;
            return Some(Rectangle::new(corner, place.size.upscale(zoom)));
        }
        if self.item.as_ref() != Some(&cell.item) {
            return None;
        }
        let mut place = cell.at(clock);
        place.loc.y -= self.pulled;
        Some(place)
    }
}

/// What letting go of the overview means.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome<T> {
    Nothing,
    /// Go to this window.
    Leave(T),
    /// There was a tap here, where no window is.
    Beside(Point<f64, Logical>),
    /// Go to this screen, where nothing in particular was tapped.
    Visit(MonitorId),
    Close(T),
    /// Make the screenful with this window the one at this position on this screen.
    Move(T, MonitorId, usize),
}

impl<T: PartialEq + Clone> Overview<T> {
    /// A finger or mouse button went down.
    pub fn press(&mut self, holder: Holder, point: Point<f64, Logical>, now: Duration) {
        if self.press.is_none() {
            // On a row that still moves, it only stops that.
            let catches = self
                .glide
                .take()
                .is_some_and(|glide| (glide.to - self.view).abs() > 0.1);
            if !catches {
                self.set_view(self.view.round());
            }
            let mut trail = VelocityTracker::new();
            trail.push(now, point.x);
            self.press = Some(Press {
                holder,
                item: self.item_at(point, now),
                began: point,
                since: now,
                pulled: 0.0,
                moved: catches,
                last: point,
                slides: catches.then_some(self.view),
                trail,
                lifted: None,
            });
        }
    }

    /// Some time has passed since a press. If it still holds a window in place, pick that up.
    /// Returns whether it did.
    pub fn hold(&mut self, holder: Holder, now: Duration) -> bool {
        let press = self.press.as_mut().filter(|press| press.holder == holder);
        // It may be a later press than the one that was timed.
        let press = press.filter(|p| !p.moved && now >= p.since + HOLD_TIME);
        let Some(press) = press.filter(|p| p.item.is_some()) else {
            return false;
        };
        press.moved = true;
        press.lift(&self.cells, now);
        true
    }

    /// Returns false if this is not what is holding the overview.
    pub fn drag(&mut self, holder: Holder, point: Point<f64, Logical>, now: Duration) -> bool {
        let Some(press) = self.press.as_mut().filter(|press| press.holder == holder) else {
            return false;
        };
        let moved = point - press.began;
        let own = self.places.first().map(|(monitor, ..)| *monitor);
        let is_guest = |cell: &Cell<T>| Some(cell.page.0) != own;
        press.last = point;
        if !press.moved && moved.x.hypot(moved.y) > SLOP {
            press.moved = true;
            // Up is to close it, and down to move it. Sideways is for the row, if it is on that.
            let cell = self
                .cells
                .iter()
                .find(|cell| Some(&cell.item) == press.item.as_ref());
            if Axis::from_delta(moved.x, moved.y) == Axis::Horizontal {
                if cell.is_some_and(is_guest) {
                    press.lift(&self.cells, now);
                } else {
                    press.slides = Some(self.view);
                }
            } else if moved.y > 0.0 {
                press.lift(&self.cells, now);
            }
        }
        if let Some(lifted) = &mut press.lifted {
            lifted.by = moved;
            self.aim();
        } else if let Some(from) = press.slides {
            press.trail.push(now, point.x);
            let view = from - moved.x / self.pitch;
            self.pull_row(view);
        } else if press.moved {
            // There is nothing to do below, so it resists.
            press.pulled = (-moved.y).max(-moved.y * 0.2);
        }
        true
    }

    /// Returns `None` if this is not what was holding the overview.
    pub fn release(&mut self, holder: Holder, now: Duration) -> Option<Outcome<T>> {
        let press = self.press.take_if(|press| press.holder == holder)?;
        if !press.moved {
            let mut zones = self.zones();
            let zone = zones.find(|(_, area, _)| area.contains(press.began));
            return Some(match (press.item, zone) {
                (None, Some((monitor, ..))) => Outcome::Visit(monitor),
                (None, None) => Outcome::Beside(press.began),
                (Some(item), _) => Outcome::Leave(item),
            });
        }
        if let Some(from) = press.slides {
            self.fling(from, self.speed_of(&press, now));
            return Some(Outcome::Nothing);
        }
        let height = self.let_go(&press, now);
        if press.lifted.is_some() {
            self.settle();
        }
        match press.item {
            Some(item) if press.lifted.is_some() => {
                let (monitor, index) = press.lifted.map_or((0, 0), |lifted| lifted.to);
                Some(Outcome::Move(item, monitor, index))
            }
            Some(item) if press.pulled > height * CLOSE_FRACTION => {
                self.dismiss(&item, now);
                Some(Outcome::Close(item))
            }
            _ => Some(Outcome::Nothing),
        }
    }

    /// How fast a finger moves the row, in screenfuls per second.
    fn speed_of(&self, press: &Press<T>, now: Duration) -> f64 {
        -press.trail.velocity_with_min_dt(now, MIN_VELOCITY_DT) / self.pitch
    }

    /// Let windows go on from where they were pulled to. Returns the height of the one that
    /// was pressed.
    fn let_go(&mut self, press: &Press<T>, now: Duration) -> f64 {
        let clock = self.clock(now);
        let mut height = 0.0;
        for cell in &mut self.cells {
            if let Some(place) = press.place(cell, clock) {
                cell.from = place;
                cell.start = now;
            }
            if Some(&cell.item) == press.item.as_ref() {
                height = cell.to.size.h;
            }
        }
        height
    }

    /// Forget a press, because it became something else.
    pub fn cancel(&mut self, holder: Holder, now: Duration) {
        if let Some(press) = self.press.take_if(|press| press.holder == holder) {
            if press.slides.is_none() {
                self.let_go(&press, now);
            }
            self.settle();
        }
    }

    pub(super) fn lifting(&self) -> Option<&Lifted<T>> {
        self.press.as_ref()?.lifted.as_ref()
    }

    /// Where the screenful goes that is being moved.
    pub(super) fn aim(&mut self) {
        let Some(press) = &mut self.press else { return };
        let (point, Some(lifted)) = (press.last, &mut press.lifted) else {
            return;
        };
        let mut areas = self.places.iter();
        if let Some((monitor, _, places)) = areas.find(|(_, area, _)| area.contains(point)) {
            if let Some(over) = places.iter().position(|p| p.contains(point)) {
                lifted.to = (*monitor, over);
            } else if lifted.to.0 != *monitor {
                // At the end, unless it is back where it came from.
                lifted.to = if lifted.from.0 == *monitor {
                    lifted.from
                } else {
                    (*monitor, places.len())
                };
            }
        }
    }

    /// How fast a window that is held at a side moves the row.
    pub(super) fn edge_speed(&self) -> f64 {
        let (Some(press), Some((_, area, _))) = (&self.press, self.places.first()) else {
            return 0.0;
        };
        if press.lifted.is_none() || !area.contains(press.last) {
            return 0.0;
        }
        let x = press.last.x - area.loc.x;
        if x < EDGE && self.view > 0.0 {
            -EDGE_SPEED
        } else if x > area.size.w - EDGE && self.view < self.last() {
            EDGE_SPEED
        } else {
            0.0
        }
    }
}
