//! Windows that change place: they open, close, and start or stop sharing a page.

use std::time::Duration;

use super::{Area, Page, Placed, Strip};

/// Windows that get more room only take it once their app has drawn at the new size, so
/// that there is no hole. This is how long to wait for an app that takes its time.
pub const GROW_TIME: Duration = Duration::from_millis(400);
/// Part of the way at which a window that gets smaller starts to show its new look.
const NEW_LOOK: f64 = 0.5;

/// A window that is gone but still showing, until something takes its place.
#[derive(Debug)]
pub(super) struct Closing<T> {
    pub(super) item: T,
    /// Where it is on the strip, where 0 is the left edge of the first page.
    pub(super) area: Area,
    pub(super) since: Duration,
    /// It shared its page with another window, which grows over it.
    pub(super) shared: bool,
}

/// A window on its way to a new place, because it was put next to another one or got
/// its room.
#[derive(Debug)]
pub(super) struct Flight<T> {
    item: T,
    /// Both are on the strip.
    pub(super) from: Area,
    /// Where it goes to get off the screen. Others go to their place.
    pub(super) out: Option<Area>,
}

#[derive(Debug)]
pub(super) struct Rearranging<T> {
    pub(super) flights: Vec<Flight<T>>,
    /// They wait for apps to catch up until this is set.
    pub(super) start: Option<Duration>,
    /// When to stop waiting.
    pub(super) deadline: Duration,
}

impl<T: PartialEq + Clone> Strip<T> {
    /// Forget about everything that is on its way in, out or to another place.
    pub(super) fn stop_moving(&mut self) {
        self.closing.clear();
        self.opening.clear();
        self.rearranging = None;
    }

    /// Put the focused window next to its right neighbour, or its left one if
    /// it is the last. If it already shares the page, give both a page of their
    /// own again. Returns false if there is only one window.
    pub fn toggle_split(&mut self, now: Duration) -> bool {
        self.rearrange(now, Self::switch_split)
    }

    fn switch_split(&mut self) -> bool {
        let Some(page) = self.pages.get_mut(self.focus) else {
            return false;
        };
        if page.is_split() {
            let right = page.windows.remove(1);
            let right_was_active = std::mem::take(&mut page.active) == 1;
            page.share = 0.5;
            self.pages.insert(self.focus + 1, Page::single(right));
            if right_was_active {
                self.pages_shifted(1);
            }
            return true;
        }

        let from_right = self.focus + 1 < self.pages.len();
        if !from_right && self.focus == 0 {
            return false;
        }
        let neighbour = if from_right {
            self.focus + 1
        } else {
            self.focus - 1
        };
        let other = &mut self.pages[neighbour];
        let taken = other.windows.remove(if from_right {
            0
        } else {
            other.windows.len() - 1
        });
        other.active = 0;
        other.share = 0.5;
        let emptied = other.windows.is_empty();

        let page = &mut self.pages[self.focus];
        page.share = 0.5;
        if from_right {
            page.windows.push(taken);
        } else {
            page.windows.insert(0, taken);
            page.active = 1;
        }
        if emptied {
            self.pages.remove(neighbour);
            if !from_right {
                self.pages_shifted(-1);
            }
        }
        true
    }

    /// Have two windows share a page, whatever pages they were on, and make that the one with
    /// focus. Returns which page it is.
    pub fn pair(&mut self, first: &T, second: &T, now: Duration) -> Option<usize> {
        let ((page, side), (other, _)) = (self.find(first)?, self.find(second)?);
        if first == second {
            return None;
        }
        if page == other && side == 0 {
            self.focus(first, now);
            return Some(page);
        }
        self.stop_moving();
        let page = self.rearrange(now, |strip| {
            strip.take_out(second);
            let (page, was_alone) = strip.take_out(first)?;
            let page = page + usize::from(!was_alone);
            let both = Page {
                windows: vec![first.clone(), second.clone()],
                active: 0,
                share: 0.5,
            };
            strip.pages.insert(page, both);
            if page <= strip.focus {
                strip.pages_shifted(1);
            }
            Some(page)
        })?;
        self.focus = page;
        self.follow_focus(now);
        Some(page)
    }

    /// Take a window off its page without letting go of it. Returns which page that was, and
    /// whether it is gone.
    fn take_out(&mut self, item: &T) -> Option<(usize, bool)> {
        let (index, side) = self.find(item)?;
        let page = &mut self.pages[index];
        page.windows.remove(side);
        (page.active, page.share) = (0, 0.5);
        let is_gone = page.windows.is_empty();
        if is_gone {
            self.pages.remove(index);
            if index < self.focus {
                self.pages_shifted(-1);
            }
        }
        Some((index, is_gone))
    }

    /// Do something that changes how windows share pages, and let them move from where
    /// they show now to where they are afterwards.
    pub(super) fn rearrange<O>(&mut self, now: Duration, change: impl FnOnce(&mut Self) -> O) -> O {
        let before: Vec<(T, Area)> = self
            .placed()
            .map(|placed| self.in_flight(placed))
            .map(|placed| (placed.item.clone(), placed.area()))
            .collect();
        let result = change(self);
        let mut flights = Vec::new();
        for placed in self.placed() {
            let Some((_, from)) = before.iter().find(|(item, _)| item == placed.item) else {
                continue;
            };
            let to = placed.area();
            // One that comes in or goes out keeps its size. It has none to spare there. On the
            // screen it is at `place`, and from there it goes to the side that is nearest to
            // `away`, or up or down in a stack.
            let beside = |away: Area, place: Area| match (self.stacked, away.x < 0.0) {
                (false, true) => Area {
                    x: -place.w - self.gap,
                    ..place
                },
                (false, false) => Area {
                    x: self.width + self.gap,
                    ..place
                },
                (true, true) => Area {
                    y: -place.h - self.gap,
                    ..place
                },
                (true, false) => Area {
                    y: self.height + self.gap,
                    ..place
                },
            };
            let (from, out) = match (self.shows(*from), self.shows(to)) {
                (true, true) if *from != to => (*from, None),
                (false, true) => (beside(*from, to), None),
                (true, false) => (*from, Some(beside(to, *from))),
                _ => continue,
            };
            let on_strip = |area: Area| area.shifted(self.view);
            flights.push(Flight {
                item: placed.item.clone(),
                from: on_strip(from),
                out: out.map(on_strip),
            });
        }
        let wait = flights.iter().any(|flight| self.grows(flight));
        self.rearranging = (!flights.is_empty()).then_some(Rearranging {
            flights,
            start: (!wait).then_some(now),
            deadline: now + GROW_TIME,
        });
        self.now = now;
        result
    }

    fn flight(&self, item: &T) -> Option<&Flight<T>> {
        let flights = &self.rearranging.as_ref()?.flights;
        flights.iter().find(|flight| flight.item == *item)
    }

    /// How far the windows are that go to a new place, from 0 to 1.
    fn arranged(&self) -> f64 {
        match &self.rearranging {
            Some(Rearranging {
                start: Some(start), ..
            }) => self.timings.split.progress(*start, self.now),
            Some(_) => 0.0,
            None => 1.0,
        }
    }

    pub(super) fn in_flight<'a>(&'a self, placed: Placed<'a, T>) -> Placed<'a, T> {
        let Some(flight) = self.flight(placed.item) else {
            return placed;
        };
        let from = flight.from;
        let to = flight
            .out
            .unwrap_or_else(|| placed.area().shifted(self.view));
        let done = self.arranged();
        let between = |a: f64, b: f64| a + (b - a) * done;
        // Better a bit of overlap than a gap.
        let size = |a: f64, b: f64| between(a, b).ceil().max(1.0) as i32;
        Placed {
            item: placed.item,
            x: between(from.x, to.x) - self.view,
            y: between(from.y, to.y),
            width: size(from.w, to.w),
            height: size(from.h, to.h),
        }
    }

    /// How much there is to see of the picture from before a window got smaller, from 0
    /// to 1. Until then the app leaves a hole where it no longer draws.
    pub fn old_look(&self, item: &T) -> Option<f64> {
        let flight = self.flight(item).filter(|flight| flight.out.is_none())?;
        let placed = self.placed().find(|placed| placed.item == item)?;
        let to = placed.area();
        let shrinks = flight.from.w > to.w || flight.from.h > to.h;
        let left = (1.0 - self.arranged()) / (1.0 - NEW_LOOK);
        shrinks.then_some(left.min(1.0))
    }

    /// How much there is to see of a window that opens, from 0 to 1.
    pub fn opened(&self, item: &T) -> f64 {
        let opening = self.opening.iter().find(|(window, _)| window == item);
        opening.map_or(1.0, |(_, since)| {
            self.timings.open.progress(*since, self.now)
        })
    }

    /// Windows that others wait for, because they get more room.
    pub fn waiting_for(&self) -> impl Iterator<Item = &T> {
        let waiting = self.rearranging.as_ref().filter(|r| r.start.is_none());
        let flights = waiting.into_iter().flat_map(|r| &r.flights);
        flights
            .filter(|flight| self.grows(flight))
            .map(|flight| &flight.item)
    }

    fn grows(&self, flight: &Flight<T>) -> bool {
        flight.out.is_none()
            && self.placed().any(|placed| {
                let to = placed.area();
                *placed.item == flight.item && (to.w > flight.from.w || to.h > flight.from.h)
            })
    }

    /// The windows have drawn at their new sizes, so the movement can start.
    pub fn stop_waiting(&mut self, now: Duration) {
        if let Some(rearranging) = &mut self.rearranging {
            rearranging.start.get_or_insert(now);
        }
    }

    /// Closed windows that are still showing, and how much there is to see of them, from
    /// 1 to 0.
    pub fn closing(&self) -> impl Iterator<Item = (Placed<'_, T>, f64)> {
        self.closing.iter().map(|closing| {
            let placed = Placed {
                item: &closing.item,
                x: closing.area.x - self.view,
                y: closing.area.y,
                width: closing.area.w.max(1.0) as i32,
                height: closing.area.h.max(1.0) as i32,
            };
            let gone = self.timings.close.progress(closing.since, self.now);
            (placed, 1.0 - gone)
        })
    }

    /// Whether another window is about to grow over the closed ones.
    pub fn is_growing(&self) -> bool {
        self.closing.iter().any(|closing| closing.shared)
    }
}
