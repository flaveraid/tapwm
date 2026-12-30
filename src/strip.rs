//! The scrolling strip: windows laid out side by side, one screen each. Two can share a
//! screen, side by side or one above the other.
//!
//! This is plain arithmetic with no Wayland types, so it can be tested on its
//! own. Time is always passed in rather than read from a clock.

use std::time::Duration;

use crate::animation::{Curve, Timing};

/// Fraction of the screen a swipe has to cover to move to the next window.
const COMMIT_FRACTION: f64 = 0.1;
/// How far ahead, in seconds, the release velocity is projected.
const PROJECTION: f64 = 0.25;
/// How much of the finger's movement is kept past either end of the strip.
const RUBBER_BAND: f64 = 0.3;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Motion {
    Idle,
    /// Following the fingers. `origin` is the view position when they landed.
    Dragging {
        origin: f64,
    },
    /// On the way to the focused window, normally on a critically damped spring.
    Settling {
        /// Distance from the target at `start`.
        distance: f64,
        velocity: f64,
        start: Duration,
    },
    /// Moved by a bar, see `slide_to` and `fling`: on a firm spring that goes a little too
    /// far and comes back.
    Springing {
        velocity: f64,
        /// While windows coast past, how many seconds the rest of the way takes at this speed.
        coast: Option<f64>,
        damping: f64,
        /// Where a finger wants the view. Without one, it goes to the focused page.
        held: Option<f64>,
    },
}

/// The spring for a bar. Higher damping takes the bounce out.
const STIFFNESS: f64 = 480.0;
const DAMPING_HELD: f64 = 46.0;
const DAMPING: f64 = 34.0;
/// After windows coasted. The spring then only has the last bit of the way to go.
const DAMPING_AFTER_COAST: f64 = 29.0;
/// Seconds of the release speed that windows coast on for. Fast ones go further than that.
const COAST: f64 = 0.42;
const COAST_EXTRA: f64 = 0.15;
/// Shortest and longest time constant for slowing down, in seconds.
const COAST_TIME: (f64, f64) = (0.16, 0.5);
/// The spring takes over this far from the end, in pages.
const COAST_END: f64 = 0.35;
/// A fling at this speed in pages per second leaves the page, however short it is.
const LEAVE_SPEED: f64 = 0.35;
/// The spring is worked out in steps no longer than this, in seconds.
const STEP: f64 = 0.002;
/// A pause between frames counts as no more than this.
const LONGEST_FRAME: Duration = tap_gesture::MAX_DT;

/// Separators this far outside the screen still count as on it, because their
/// handle reaches that far from its centre.
const HANDLE_ROOM: f64 = 50.0;

/// Least a window can get next to another one, as a fraction of the screen.
const MIN_SHARE: f64 = 0.2;

/// One screenful: a single window, or two that share it.
#[derive(Debug)]
pub struct Page<T> {
    windows: Vec<T>,
    /// Which of the windows has focus.
    active: usize,
    /// How much of the room goes to the first of two windows, on the left or on top.
    share: f64,
}

impl<T> Page<T> {
    pub fn single(item: T) -> Self {
        Self {
            windows: vec![item],
            active: 0,
            share: 0.5,
        }
    }

    fn is_split(&self) -> bool {
        self.windows.len() == 2
    }

    pub fn windows(&self) -> impl Iterator<Item = &T> {
        self.windows.iter()
    }
}

/// A window and where it goes on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed<'a, T> {
    pub item: &'a T,
    /// Left and top edge, relative to the screen.
    pub x: f64,
    pub y: f64,
    pub width: i32,
    pub height: i32,
}

impl<T> Placed<'_, T> {
    fn area(&self) -> Area {
        Area {
            x: self.x,
            y: self.y,
            w: self.width.into(),
            h: self.height.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Area {
    /// The same, further to the right.
    fn shifted(self, by: f64) -> Self {
        Self {
            x: self.x + by,
            ..self
        }
    }
}

/// Windows that get more room only take it once their app has drawn at the new size, so
/// that there is no hole. This is how long to wait for an app that takes its time.
const GROW_TIME: Duration = Duration::from_millis(400);
/// Part of the way at which a window that gets smaller starts to show its new look.
const NEW_LOOK: f64 = 0.5;

/// How long the movements take.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Timings {
    pub slide: Timing,
    pub split: Timing,
    pub open: Timing,
    pub close: Timing,
}

/// A window that is gone but still showing, until something takes its place.
#[derive(Debug)]
struct Closing<T> {
    item: T,
    /// Where it is on the strip, where 0 is the left edge of the first page.
    area: Area,
    since: Duration,
    /// It shared its page with another window, which grows over it.
    shared: bool,
}

/// A window on its way to a new place, because it was put next to another one or got
/// its room.
#[derive(Debug)]
struct Flight<T> {
    item: T,
    /// Both are on the strip.
    from: Area,
    /// Where it goes to get off the screen. Others go to their place.
    out: Option<Area>,
}

#[derive(Debug)]
struct Rearranging<T> {
    flights: Vec<Flight<T>>,
    /// They wait for apps to catch up until this is set.
    start: Option<Duration>,
    /// When to stop waiting.
    deadline: Duration,
}

/// Pages in left-to-right order plus the current scroll position.
#[derive(Debug)]
pub struct Strip<T> {
    pages: Vec<Page<T>>,
    /// The page to show. One past the last is an empty screen, for the next window.
    focus: usize,
    /// Scroll position in logical pixels. 0 shows the first page.
    view: f64,
    motion: Motion,
    width: f64,
    height: f64,
    gap: f64,
    /// Two windows that share a page are one above the other.
    stacked: bool,
    closing: Vec<Closing<T>>,
    /// Windows that have just opened, and when.
    opening: Vec<(T, Duration)>,
    rearranging: Option<Rearranging<T>>,
    timings: Timings,
    /// The time of the last tick.
    now: Duration,
}

impl<T: PartialEq + Clone> Strip<T> {
    pub fn new((width, height): (i32, i32), gap: i32) -> Self {
        Self {
            pages: Vec::new(),
            focus: 0,
            view: 0.0,
            motion: Motion::Idle,
            width: width.into(),
            height: height.into(),
            gap: gap.into(),
            stacked: false,
            closing: Vec::new(),
            opening: Vec::new(),
            rearranging: None,
            timings: Timings::default(),
            now: Duration::ZERO,
        }
    }

    pub fn set_timings(&mut self, timings: Timings) {
        self.timings = timings;
    }

    /// All windows, left to right.
    pub fn items(&self) -> impl Iterator<Item = &T> {
        self.pages.iter().flat_map(|page| &page.windows)
    }

    pub fn focused(&self) -> Option<&T> {
        let page = self.pages.get(self.focus)?;
        page.windows.get(page.active)
    }

    pub fn is_dragging(&self) -> bool {
        matches!(
            self.motion,
            Motion::Dragging { .. } | Motion::Springing { held: Some(_), .. }
        )
    }

    /// Whether the view is still moving on its own.
    pub fn is_settling(&self) -> bool {
        match self.motion {
            Motion::Idle | Motion::Dragging { .. } => false,
            Motion::Settling { .. } => true,
            // The finger may keep still.
            Motion::Springing { velocity, held, .. } => {
                velocity != 0.0 || held.is_none_or(|held| held != self.view)
            }
        }
    }

    /// Whether the next frame will differ even if nothing else happens.
    pub fn is_moving(&self) -> bool {
        self.is_settling()
            || self.rearranging.is_some()
            || !self.closing.is_empty()
            || !self.opening.is_empty()
    }

    /// Forget about everything that is on its way in, out or to another place.
    fn stop_moving(&mut self) {
        self.closing.clear();
        self.opening.clear();
        self.rearranging = None;
    }

    /// Distance between the left edges of neighbouring pages.
    fn stride(&self) -> f64 {
        self.width + self.gap
    }

    /// Where the view is, in pages from the first one.
    pub fn position(&self) -> f64 {
        self.view / self.stride()
    }

    fn target(&self) -> f64 {
        self.focus as f64 * self.stride()
    }

    /// Left edge of a page, relative to the screen. The empty screen at the end counts.
    pub fn offset(&self, page: usize) -> f64 {
        page as f64 * self.stride() - self.view
    }

    /// The size of the screen in the direction in which two windows share it.
    fn length(&self) -> f64 {
        if self.stacked {
            self.height
        } else {
            self.width
        }
    }

    /// How much of that the first window on a split page gets.
    fn first_length(&self, page: &Page<T>) -> f64 {
        ((self.length() - self.gap) * page.share).round().max(1.0)
    }

    /// Every window with its position and size.
    pub fn placed(&self) -> impl Iterator<Item = Placed<'_, T>> {
        self.pages
            .iter()
            .enumerate()
            .flat_map(move |(index, page)| {
                let x = self.offset(index);
                let first = self.first_length(page);
                page.windows.iter().enumerate().map(move |(side, item)| {
                    let (start, length) = match (page.is_split(), side) {
                        (false, _) => (0.0, self.length()),
                        (true, 0) => (0.0, first),
                        (true, _) => (first + self.gap, self.length() - self.gap - first),
                    };
                    let (x, y, width, height) = if self.stacked {
                        (x, start, self.width, length)
                    } else {
                        (x + start, 0.0, length, self.height)
                    };
                    Placed {
                        item,
                        x,
                        y,
                        width: width.max(1.0) as i32,
                        height: height.max(1.0) as i32,
                    }
                })
            })
    }

    /// The windows of every page, with their places on it.
    pub fn pages(&self) -> Vec<Vec<Placed<'_, T>>> {
        let mut pages: Vec<Vec<_>> = self.pages.iter().map(|_| Vec::new()).collect();
        for mut placed in self.placed() {
            if let Some((index, _)) = self.find(placed.item) {
                placed.x -= self.offset(index);
                pages[index].push(placed);
            }
        }
        pages
    }

    /// Which page a window is on.
    pub fn page_of(&self, item: &T) -> Option<usize> {
        self.find(item).map(|(index, _)| index)
    }

    /// Counts the empty screen at the end only while it shows.
    pub fn page_count(&self) -> usize {
        self.pages.len().max(self.focus + 1)
    }

    /// The number of the empty page after the last one.
    pub fn empty_page(&self) -> usize {
        self.pages.len()
    }

    /// Which page has focus.
    pub fn focused_page(&self) -> usize {
        self.focus
    }

    /// Go to a page.
    pub fn focus_page(&mut self, page: usize, now: Duration) {
        if page <= self.pages.len() {
            self.focus = page;
            self.follow_focus(now);
        }
    }

    /// Move a page to position `to`. The same window keeps focus.
    /// Nothing slides, as this is for when the strip does not show.
    pub fn move_page(&mut self, from: usize, to: usize) {
        if from >= self.pages.len() {
            return;
        }
        let page = self.pages.remove(from);
        let to = to.min(self.pages.len());
        self.pages.insert(to, page);
        self.focus = match self.focus {
            focus if focus == from => to,
            focus if from < focus && focus <= to => focus - 1,
            focus if to <= focus && focus < from => focus + 1,
            focus => focus,
        };
        self.jump();
    }

    /// Whether another window is on the same page.
    pub fn shares_page(&self, item: &T) -> bool {
        self.find(item)
            .is_some_and(|(index, _)| self.pages[index].is_split())
    }

    /// Whether another window on the same page is below this one.
    pub fn is_above_another(&self, item: &T) -> bool {
        self.stacked && self.shares_page(item) && self.find(item).is_some_and(|(_, side)| side == 0)
    }

    /// The position for a new page.
    pub fn next_page(&self) -> usize {
        self.pages.len().min(self.focus + 1)
    }

    /// Take a page away to put it on another strip. The others close ranks.
    pub fn take_page(&mut self, index: usize, now: Duration) -> Option<Page<T>> {
        if index >= self.pages.len() {
            return None;
        }
        self.stop_moving();
        let page = self.pages.remove(index);
        if index < self.focus {
            self.pages_shifted(-1);
        } else if index == self.focus {
            // The one on the left comes in, or the one on the right if there is none.
            if index > 0 {
                self.focus -= 1;
            } else if !self.is_dragging() {
                self.view -= self.stride();
            }
            self.follow_focus(now);
        }
        Some(page)
    }

    /// Put a page at a position and go to it.
    pub fn put_page(&mut self, page: Page<T>, index: usize, now: Duration) {
        self.stop_moving();
        let opening = page.windows.iter().map(|item| (item.clone(), now));
        self.opening.extend(opening);
        let index = index.min(self.pages.len());
        let was_empty = self.pages.is_empty();
        self.pages.insert(index, page);
        if index <= self.focus && !was_empty {
            self.pages_shifted(1);
        }
        self.focus = index;
        self.follow_focus(now);
    }

    /// Put a page after all others.
    pub fn append(&mut self, page: Page<T>) {
        self.pages.push(page);
    }

    /// Be where the animation is going.
    pub fn jump(&mut self) {
        self.motion = Motion::Idle;
        self.view = self.target();
        self.stop_moving();
    }

    fn shows(&self, area: Area) -> bool {
        area.x < self.width
            && area.x + area.w > 0.0
            && area.y < self.height
            && area.y + area.h > 0.0
    }

    fn is_on_screen(&self, placed: &Placed<T>) -> bool {
        self.shows(placed.area())
    }

    /// Windows that are at least partly on screen, in their places on the strip.
    pub fn visible(&self) -> impl Iterator<Item = Placed<'_, T>> {
        self.placed().filter(|placed| self.is_on_screen(placed))
    }

    /// Windows that are at least partly on screen, where they show at the moment. They
    /// may still be on their way to their places.
    pub fn drawn(&self) -> impl Iterator<Item = Placed<'_, T>> {
        self.placed()
            .map(|placed| self.in_flight(placed))
            .filter(|placed| self.is_on_screen(placed))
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

    fn in_flight<'a>(&'a self, placed: Placed<'a, T>) -> Placed<'a, T> {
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

    /// Do something that changes how windows share pages, and let them move from where
    /// they show now to where they are afterwards.
    fn rearrange<O>(&mut self, now: Duration, change: impl FnOnce(&mut Self) -> O) -> O {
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

    /// Change the space between windows. Those on screen stay where they are.
    pub fn set_gap(&mut self, gap: i32) {
        if self.gap == f64::from(gap) {
            return;
        }
        self.stop_moving();
        let before = self.target();
        self.gap = gap.into();
        let moved = self.target() - before;
        self.view += moved;
        self.shift_held(moved);
    }

    /// The gaps on screen, between windows that share a page and between pages.
    pub fn gaps(&self) -> impl Iterator<Item = Area> + '_ {
        let areas = || self.placed().map(|placed| self.in_flight(placed).area());
        areas()
            .zip(areas().skip(1))
            .map(|(before, area)| {
                // Below the one before rather than next to it.
                if self.stacked && area.x < before.x + before.w / 2.0 {
                    Area {
                        y: area.y - self.gap,
                        h: self.gap,
                        ..area
                    }
                } else {
                    Area {
                        x: area.x - self.gap,
                        y: 0.0,
                        w: self.gap,
                        h: self.height,
                    }
                }
            })
            .filter(|gap| self.shows(*gap))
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

    /// Centres of the separators between windows that share a page, for pages
    /// on screen.
    pub fn separators(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        let right = self.pages.iter().filter_map(|page| page.windows.get(1));
        right
            .filter_map(|item| self.placed().find(|placed| placed.item == item))
            .map(|placed| {
                let area = self.in_flight(placed).area();
                if self.stacked {
                    (area.x + area.w / 2.0, area.y - self.gap / 2.0)
                } else {
                    (area.x - self.gap / 2.0, area.h / 2.0)
                }
            })
            .filter(|(x, _)| *x > -HANDLE_ROOM && *x < self.width + HANDLE_ROOM)
    }

    /// The window that has focus, or gets it once its page does, on each page on screen
    /// where two share the room.
    pub fn active_of_two(&self) -> impl Iterator<Item = Placed<'_, T>> {
        self.drawn().filter(|placed| {
            self.find(placed.item).is_some_and(|(page, side)| {
                let page = &self.pages[page];
                page.is_split() && page.active == side
            })
        })
    }

    /// Whether two windows that share a page are one above the other.
    pub fn is_stacked(&self) -> bool {
        self.stacked
    }

    /// Centre of the separator that can be dragged right now, from the left or from the top.
    pub fn separator(&self) -> Option<f64> {
        if self.motion != Motion::Idle || self.rearranging.is_some() {
            return None;
        }
        let page = self.pages.get(self.focus).filter(|page| page.is_split())?;
        Some(self.first_length(page) + self.gap / 2.0)
    }

    /// Move the centre of the focused page's separator to `at`.
    pub fn move_separator(&mut self, at: f64) {
        let share = (at - self.gap / 2.0) / (self.length() - self.gap).max(1.0);
        if let Some(page) = self.pages.get_mut(self.focus) {
            page.share = share.clamp(MIN_SHARE, 1.0 - MIN_SHARE);
        }
    }

    /// Fit everything to a screen of this size, with two windows that share it one above the
    /// other if `stacked`.
    pub fn resize(&mut self, (width, height): (i32, i32), stacked: bool) {
        self.set_height(height.into());
        if self.width == f64::from(width) && self.stacked == stacked {
            return;
        }
        self.width = width.into();
        self.stacked = stacked;
        self.stop_moving();
        self.motion = Motion::Idle;
        self.view = self.target();
    }

    /// Movements to the side go on, for example while the on-screen keyboard comes up.
    fn set_height(&mut self, height: f64) {
        if self.height == height {
            return;
        }
        if self.stacked {
            self.rearranging = None;
        }
        let before = std::mem::replace(&mut self.height, height);
        let flights = self.rearranging.iter_mut().flat_map(|r| &mut r.flights);
        let flights = flights.flat_map(|flight| [Some(&mut flight.from), flight.out.as_mut()]);
        let closing = self.closing.iter_mut().map(|closing| &mut closing.area);
        for area in flights.flatten().chain(closing) {
            if area.h == before {
                area.h = height;
            }
        }
    }

    /// Insert a window to the right of the focused page and move to it, or put it on the
    /// empty screen if that is showing.
    pub fn insert(&mut self, item: T, now: Duration) {
        // It comes in where a closed one may be going out.
        self.closing.clear();
        self.opening.push((item.clone(), now));
        if self.pages.is_empty() {
            self.pages.push(Page::single(item));
            return;
        }
        if self.focus < self.pages.len() {
            self.focus += 1;
        }
        self.pages.insert(self.focus, Page::single(item));
        self.follow_focus(now);
    }

    /// Remove a window. The other window on its page gets the whole page. If it
    /// was alone and had focus, focus moves to the left, which is normally
    /// where the window that opened it is.
    pub fn remove(&mut self, item: &T, now: Duration) -> bool {
        let Some((index, side)) = self.find(item) else {
            return false;
        };
        self.opening.retain(|(opening, _)| opening != item);
        if self.pages[index].is_split() {
            let shown = self.drawn().find(|placed| placed.item == item);
            if let Some(placed) = shown {
                let closing = Closing {
                    item: placed.item.clone(),
                    area: placed.area().shifted(self.view),
                    since: now,
                    shared: true,
                };
                self.closing.push(closing);
            }
            self.rearrange(now, |strip| {
                let page = &mut strip.pages[index];
                page.windows.remove(side);
                page.active = 0;
                page.share = 0.5;
            });
            return true;
        }
        let start = index as f64 * self.stride();
        let item = self.pages.remove(index).windows.remove(side);
        if index < self.focus {
            self.pages_shifted(-1);
        } else if index == self.focus {
            // It leaves together with whatever slides in: to the right for the
            // window on the left, or to the left if there is none.
            let mut x = start;
            if index > 0 {
                self.focus -= 1;
            } else if !self.is_dragging() {
                x -= self.stride();
                self.view -= self.stride();
            }
            if self.timings.slide.is_instant() && !self.is_dragging() {
                // The other one is there at once, so this one goes away on top of it.
                x = self.target();
            }
            self.closing.push(Closing {
                item,
                area: Area {
                    x,
                    y: 0.0,
                    w: self.width,
                    h: self.height,
                },
                since: now,
                shared: false,
            });
            self.follow_focus(now);
        }
        true
    }

    /// Pages were added or removed left of the focused one. Move the view along
    /// so that the user sees no movement.
    fn pages_shifted(&mut self, by: isize) {
        let distance = by as f64 * self.stride();
        self.focus = self.focus.saturating_add_signed(by);
        self.view += distance;
        for closing in &mut self.closing {
            closing.area.x += distance;
        }
        for flight in self.rearranging.iter_mut().flat_map(|r| &mut r.flights) {
            flight.from.x += distance;
            if let Some(out) = &mut flight.out {
                out.x += distance;
            }
        }
        self.shift_held(distance);
    }

    /// Everything on the strip moved by this much under a finger.
    fn shift_held(&mut self, distance: f64) {
        match &mut self.motion {
            Motion::Dragging { origin } => *origin += distance,
            Motion::Springing {
                held: Some(held), ..
            } => *held += distance,
            _ => {}
        }
    }

    fn find(&self, item: &T) -> Option<(usize, usize)> {
        self.pages.iter().enumerate().find_map(|(index, page)| {
            let side = page.windows.iter().position(|w| w == item)?;
            Some((index, side))
        })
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

    /// Move focus by `step` windows, stopping at the first one and at the empty screen
    /// after the last.
    pub fn move_focus(&mut self, step: isize, now: Duration) {
        let before = self.pages.iter().take(self.focus);
        let before: usize = before.map(|page| page.windows.len()).sum();
        let active = self.pages.get(self.focus).map_or(0, |page| page.active);
        let mut wanted = (before + active).saturating_add_signed(step);
        self.focus = self.pages.len();
        for (index, page) in self.pages.iter_mut().enumerate() {
            if wanted < page.windows.len() {
                page.active = wanted;
                self.focus = index;
                break;
            }
            wanted -= page.windows.len();
        }
        self.settle(0.0, now);
    }

    /// Go to a window.
    pub fn focus(&mut self, item: &T, now: Duration) {
        if let Some((index, side)) = self.find(item) {
            self.pages[index].active = side;
            self.focus = index;
            self.follow_focus(now);
        }
    }

    /// Give focus to a window that was touched. This does nothing for windows
    /// on other pages, which are only on screen while they slide out.
    pub fn focus_touched(&mut self, item: &T) {
        if let Some((index, side)) = self.find(item) {
            if index == self.focus {
                self.pages[index].active = side;
            }
        }
    }

    /// Make this the active window of its page, without going there.
    pub fn focus_on_page(&mut self, item: &T) {
        if let Some((index, side)) = self.find(item) {
            self.pages[index].active = side;
        }
    }

    /// Animate to the focused page, unless fingers are holding the strip. In
    /// that case the animation starts when they let go.
    fn follow_focus(&mut self, now: Duration) {
        if !self.is_dragging() {
            self.settle(0.0, now);
        }
    }

    fn settle(&mut self, velocity: f64, now: Duration) {
        self.motion = Motion::Settling {
            distance: self.view - self.target(),
            velocity,
            start: now,
        };
    }

    pub fn drag_begin(&mut self) {
        self.motion = Motion::Dragging { origin: self.view };
    }

    /// Update a drag. `dx` is the finger movement since it began, positive to
    /// the right.
    pub fn drag_to(&mut self, dx: f64) {
        let Motion::Dragging { origin } = self.motion else {
            return;
        };
        let end = self.pages.len() as f64 * self.stride();
        let wanted = origin - dx;
        let inside = wanted.clamp(0.0, end);
        self.view = inside + (wanted - inside) * RUBBER_BAND;
    }

    /// Let go of the strip. `velocity` is the finger speed in pixels per
    /// second, positive to the right. Moves by at most one page.
    pub fn drag_end(&mut self, velocity: f64, now: Duration) {
        if !self.is_dragging() {
            return;
        }
        let projected = self.view - velocity * PROJECTION - self.target();
        let threshold = self.width * COMMIT_FRACTION;
        let step = if projected > threshold {
            1
        } else if projected < -threshold {
            -1
        } else {
            0
        };
        self.focus = self.focus.saturating_add_signed(step).min(self.pages.len());
        self.settle(-velocity, now);
    }

    // ---- For a bar ----

    /// Follow a finger that slides along a bar, where a little way stands for a whole window,
    /// so the view goes to `position` softly.
    pub fn slide_to(&mut self, position: f64, now: Duration) {
        self.wake(now);
        let position = position.clamp(0.0, self.pages.len() as f64);
        let velocity = match self.motion {
            Motion::Springing { velocity, .. } => velocity,
            _ => 0.0,
        };
        self.motion = Motion::Springing {
            velocity,
            coast: None,
            damping: DAMPING_HELD,
            held: Some(position * self.stride()),
        };
    }

    /// Let go of the strip, with the finger speed in pixels per second, positive to the
    /// right. Unlike with `drag_end`, windows coast past for as long as the speed takes them.
    pub fn fling(&mut self, velocity: f64, now: Duration) {
        if !self.is_dragging() {
            return;
        }
        let stride = self.stride();
        let (position, speed) = (self.position(), -velocity / stride);
        let before = self.focus as f64;
        let far = speed * COAST * (1.0 + speed.abs() * COAST_EXTRA);
        let mut page = (position + far).round();
        if page == before && speed.abs() > LEAVE_SPEED && (position - before) * speed > 0.0 {
            page += speed.signum();
        }
        let page = page.clamp(0.0, self.pages.len() as f64);
        self.focus = page as usize;
        let left = page - position;
        let coasts = left * speed > 0.0 && left.abs() > COAST_END;
        self.spring(
            speed * stride,
            coasts.then(|| (left / speed).clamp(COAST_TIME.0, COAST_TIME.1)),
            DAMPING_AFTER_COAST,
            now,
        );
    }

    /// Time that passed while nothing moved does not count.
    fn wake(&mut self, now: Duration) {
        if !self.is_settling() {
            self.now = now;
        }
    }

    /// Go to a page with the spring for bars.
    pub fn spring_to_page(&mut self, page: usize, now: Duration) {
        let velocity = match self.motion {
            Motion::Springing { velocity, .. } => velocity,
            _ => 0.0,
        };
        self.focus = page.min(self.pages.len());
        self.spring(velocity, None, DAMPING, now);
    }

    fn spring(&mut self, velocity: f64, coast: Option<f64>, damping: f64, now: Duration) {
        if self.timings.slide.is_instant() {
            return self.settle(0.0, now);
        }
        self.wake(now);
        self.motion = Motion::Springing {
            velocity,
            coast,
            damping,
            held: None,
        };
    }

    /// Advance the spring for bars.
    fn bounce(&mut self, passed: Duration) {
        let (stride, end) = (self.stride(), self.target());
        let instant = self.timings.slide.is_instant();
        let Motion::Springing {
            velocity,
            coast,
            damping,
            held,
        } = &mut self.motion
        else {
            return;
        };
        let to = held.unwrap_or(end);
        let passed = passed.min(LONGEST_FRAME).as_secs_f64();
        let (steps, step) = tap_gesture::Spring::substeps(passed, STEP);
        let mut spring = tap_gesture::Spring {
            value: self.view,
            target: to,
            velocity: *velocity,
            stiffness: STIFFNESS,
            damping: *damping,
            max_step: STEP,
        };
        for _ in 0..steps {
            if let Some(time) = *coast {
                spring.velocity = (to - spring.value) / time;
                spring.value += spring.velocity * step;
                if (to - spring.value).abs() < COAST_END * stride {
                    *coast = None;
                }
            } else {
                spring.step_euler(step);
            }
        }
        self.view = spring.value;
        *velocity = spring.velocity;
        if instant || spring.is_settled(0.5, 10.0) {
            self.view = to;
            *velocity = 0.0;
            if held.is_none() {
                self.motion = Motion::Idle;
            }
        }
    }

    /// Give up on a drag and return to the focused page.
    pub fn drag_cancel(&mut self, now: Duration) {
        if self.is_dragging() {
            self.settle(0.0, now);
        }
    }

    /// Advance the animations to `now`.
    pub fn tick(&mut self, now: Duration) {
        self.bounce(now.saturating_sub(self.now));
        self.now = now;
        self.slide(now);
        let Timings {
            split, open, close, ..
        } = self.timings;
        self.opening.retain(|(_, since)| !open.is_over(*since, now));
        if let Some(rearranging) = &mut self.rearranging {
            if now >= rearranging.deadline {
                rearranging.start.get_or_insert(now);
            }
            if rearranging
                .start
                .is_some_and(|start| split.is_over(start, now))
            {
                self.rearranging = None;
            }
        }
        let (still, rearranged) = (self.motion == Motion::Idle, self.rearranging.is_none());
        self.closing.retain(|closing| {
            if closing.shared {
                !rearranged
            } else {
                !still || !close.is_over(closing.since, now)
            }
        });
    }

    /// Move the view towards the focused window.
    fn slide(&mut self, now: Duration) {
        let Motion::Settling {
            distance,
            velocity,
            start,
        } = self.motion
        else {
            return;
        };
        let timing = self.timings.slide;
        let left = if timing.is_instant() {
            None
        } else if timing.curve == Curve::Spring {
            let t = now.saturating_sub(start).as_secs_f64();
            let stiffness = timing.stiffness();
            let decay = (-stiffness * t).exp();
            let b = velocity + stiffness * distance;
            let position = (distance + b * t) * decay;
            let speed = (velocity - stiffness * b * t) * decay;
            (position.abs() >= 0.5 || speed.abs() >= 10.0).then_some(position)
        } else {
            let left = distance * (1.0 - timing.progress(start, now));
            (!timing.is_over(start, now)).then_some(left)
        };
        self.view = self.target() + left.unwrap_or_default();
        if left.is_none() {
            self.motion = Motion::Idle;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: Duration = Duration::from_secs(100);

    fn settle(strip: &mut Strip<u32>) {
        let mut now = T0;
        for _ in 0..240 {
            now += Duration::from_millis(16);
            strip.tick(now);
        }
        assert!(!strip.is_settling(), "animation never finished");
    }

    fn timings() -> Timings {
        Timings {
            slide: Timing {
                duration: Duration::from_millis(400),
                curve: Curve::Spring,
            },
            split: Timing {
                duration: Duration::from_millis(200),
                curve: Curve::Linear,
            },
            ..Timings::default()
        }
    }

    fn strip(n: u32) -> Strip<u32> {
        let mut s = Strip::new((1000, 500), 20);
        s.set_timings(timings());
        for i in 0..n {
            s.insert(i, T0);
        }
        settle(&mut s);
        s
    }

    fn on_screen(s: &Strip<u32>) -> Vec<(u32, f64)> {
        s.visible().map(|p| (*p.item, p.x)).collect()
    }

    #[test]
    fn new_windows_open_right_of_focus_and_fill_the_screen() {
        let mut s = strip(3);
        assert_eq!(on_screen(&s), [(2, 0.0)]);
        s.move_focus(-2, T0);
        s.insert(9, T0);
        settle(&mut s);
        assert_eq!(s.items().collect::<Vec<_>>(), [&0, &9, &1, &2]);
        assert_eq!(on_screen(&s), [(9, 0.0)]);
    }

    #[test]
    fn moving_a_page_keeps_focus_on_the_same_window() {
        for focus in 0..4 {
            for from in 0..4 {
                for to in 0..5 {
                    let mut s = strip(4);
                    s.focus(&focus, T0);
                    s.move_page(from, to);
                    let mut wanted: Vec<u32> = (0..4).collect();
                    let moved = wanted.remove(from);
                    wanted.insert(to.min(3), moved);
                    assert!(s.items().eq(&wanted));
                    assert_eq!(s.focused(), Some(&focus));
                    assert_eq!(on_screen(&s), [(focus, 0.0)]);
                }
            }
        }
        // Windows side by side stay together, and the empty screen stays last.
        let mut s = strip(3);
        s.toggle_split(T0);
        s.move_page(1, 0);
        assert!(s.items().eq(&[1, 2, 0]));
        s.move_focus(5, T0);
        s.move_page(1, 0);
        assert_eq!((s.focused(), s.focused_page()), (None, 2));
    }

    #[test]
    fn drag_follows_the_fingers() {
        let mut s = strip(2);
        s.drag_begin();
        s.drag_to(300.0);
        assert_eq!(on_screen(&s), [(0, -720.0), (1, 300.0)]);
    }

    #[test]
    fn long_drag_moves_one_window_and_short_drag_returns() {
        let mut s = strip(3);
        s.drag_begin();
        s.drag_to(80.0);
        s.drag_end(0.0, T0);
        settle(&mut s);
        assert_eq!(s.focused(), Some(&2));

        s.drag_begin();
        s.drag_to(900.0);
        s.drag_end(3000.0, T0);
        settle(&mut s);
        assert_eq!(on_screen(&s), [(1, 0.0)]);
    }

    /// Let go of a drag at this speed. Returns the furthest and the last position.
    fn flung(s: &mut Strip<u32>, dx: f64, velocity: f64) -> (f64, f64) {
        s.tick(T0);
        s.drag_begin();
        s.drag_to(dx);
        s.fling(velocity, T0);
        let mut furthest = s.position();
        for frame in 1..240 {
            s.tick(T0 + Duration::from_millis(16) * frame);
            furthest = furthest.max(s.position());
        }
        assert!(!s.is_settling(), "animation never finished");
        (furthest, s.position())
    }

    #[test]
    fn a_fling_coasts_past_windows_and_snaps_with_a_small_bounce() {
        for (dx, velocity, page) in [
            (-600.0, 0.0, 1.0),
            (-400.0, 0.0, 0.0),
            (-100.0, -500.0, 1.0),
            (-300.0, -4000.0, 3.0),
            (-300.0, -20_000.0, 9.0),
        ] {
            let mut s = strip(9);
            s.focus_page(0, T0);
            settle(&mut s);
            let (furthest, last) = flung(&mut s, dx, velocity);
            assert_eq!((last, s.focused_page() as f64), (page, page), "{velocity}");
            let bounce = furthest - page;
            assert!(page == 0.0 || (0.001..0.05).contains(&bounce), "{bounce}");
        }
    }

    #[test]
    fn a_bar_moves_the_strip_softly() {
        let mut s = strip(4);
        let from = s.position();
        s.tick(T0);
        s.slide_to(1.0, T0);
        s.tick(T0 + Duration::from_millis(16));
        assert!(s.position() < from && s.position() > from - 0.5);
        for frame in 2..100 {
            s.tick(T0 + Duration::from_millis(16) * frame);
        }
        assert_eq!((s.position(), s.focused_page()), (1.0, 3));
        // The finger is still there, but nothing moves.
        assert!(s.is_dragging() && !s.is_moving());
        s.slide_to(9.0, T0);
        s.fling(0.0, T0);
        settle(&mut s);
        assert_eq!(s.focused_page(), 1);
        s.spring_to_page(3, T0);
        settle(&mut s);
        assert_eq!((s.position(), s.focused()), (3.0, Some(&3)));
    }

    #[test]
    fn slow_short_swipe_is_enough() {
        let mut s = strip(2);
        s.drag_begin();
        s.drag_to(130.0);
        s.drag_end(0.0, T0);
        assert_eq!(s.focused(), Some(&0));
    }

    #[test]
    fn quick_flick_moves_even_when_short() {
        let mut s = strip(2);
        s.drag_begin();
        s.drag_to(60.0);
        s.drag_end(1500.0, T0);
        assert_eq!(s.focused(), Some(&0));
    }

    #[test]
    fn flicking_back_cancels_a_drag() {
        let mut s = strip(2);
        s.drag_begin();
        s.drag_to(350.0);
        s.drag_end(-1500.0, T0);
        assert_eq!(s.focused(), Some(&1));
    }

    #[test]
    fn ends_resist_and_spring_back() {
        let mut s = strip(2);
        s.move_focus(1, T0);
        settle(&mut s);
        s.drag_begin();
        s.drag_to(-500.0);
        assert_eq!(s.offset(2), -150.0);
        s.drag_end(-4000.0, T0);
        settle(&mut s);
        assert_eq!(s.offset(2), 0.0);

        s.move_focus(-2, T0);
        settle(&mut s);
        s.drag_begin();
        s.drag_to(500.0);
        assert_eq!(s.offset(0), 150.0);
        s.drag_end(4000.0, T0);
        settle(&mut s);
        assert_eq!(on_screen(&s), [(0, 0.0)]);
    }

    #[test]
    fn there_is_an_empty_screen_after_the_last_window() {
        let mut s = strip(2);
        let swipe = |s: &mut Strip<u32>, dx: f64| {
            s.drag_begin();
            s.drag_to(dx);
            s.drag_end(0.0, T0);
            settle(s);
        };
        swipe(&mut s, -500.0);
        assert_eq!((on_screen(&s), s.focused()), (vec![], None));
        assert_eq!((s.page_count(), s.focused_page()), (3, 2));
        assert!(!s.toggle_split(T0));
        // Only one, and it is gone after leaving it.
        swipe(&mut s, -500.0);
        assert_eq!(s.focused_page(), 2);
        swipe(&mut s, 500.0);
        assert_eq!((on_screen(&s), s.page_count()), (vec![(1, 0.0)], 2));

        // It stays while others close, and a new window goes there without sliding.
        s.move_focus(1, T0);
        settle(&mut s);
        s.remove(&0, T0);
        assert_eq!(on_screen(&s), []);
        s.insert(7, T0);
        assert_eq!(on_screen(&s), [(7, 0.0)]);
        assert_eq!(s.items().collect::<Vec<_>>(), [&1, &7]);

        s.move_focus(1, T0);
        settle(&mut s);
        s.remove(&1, T0);
        s.remove(&7, T0);
        assert_eq!((s.page_count(), s.focused_page()), (1, 0));
        s.insert(8, T0);
        settle(&mut s);
        assert_eq!(on_screen(&s), [(8, 0.0)]);
    }

    #[test]
    fn closing_focused_window_returns_to_the_left() {
        let mut s = strip(3);
        s.remove(&2, T0);
        settle(&mut s);
        assert_eq!(on_screen(&s), [(1, 0.0)]);
        s.remove(&1, T0);
        s.remove(&0, T0);
        assert_eq!(s.focused(), None);
        s.insert(7, T0);
        settle(&mut s);
        assert_eq!(on_screen(&s), [(7, 0.0)]);
    }

    #[test]
    fn closing_the_first_window_shows_the_next() {
        let mut s = strip(2);
        s.move_focus(-1, T0);
        settle(&mut s);
        s.remove(&0, T0);
        settle(&mut s);
        assert_eq!(on_screen(&s), [(1, 0.0)]);
    }

    #[test]
    fn closing_a_window_off_screen_does_not_move_the_view() {
        let mut s = strip(3);
        s.remove(&0, T0);
        assert_eq!(on_screen(&s), [(2, 0.0)]);
        s.drag_begin();
        s.drag_to(100.0);
        s.remove(&1, T0);
        s.drag_to(100.0);
        assert!(s.is_dragging());
        assert_eq!(s.offset(0), 30.0);
    }

    #[test]
    fn window_opening_mid_drag_waits_for_release() {
        let mut s = strip(2);
        s.drag_begin();
        s.drag_to(50.0);
        s.insert(5, T0);
        assert!(s.is_dragging());
        assert_eq!(s.offset(1), 50.0);
    }

    #[test]
    fn empty_strip_survives_everything() {
        let mut s: Strip<u32> = Strip::new((1000, 500), 20);
        s.move_focus(1, T0);
        s.move_focus(-1, T0);
        s.drag_begin();
        s.drag_to(400.0);
        s.drag_end(5000.0, T0);
        settle(&mut s);
        assert!(!s.remove(&1, T0));
        assert_eq!(s.focused(), None);
    }

    #[test]
    fn resize_keeps_the_focused_window_on_screen() {
        let mut s = strip(3);
        s.resize((600, 500), false);
        assert_eq!(on_screen(&s), [(2, 0.0)]);
    }

    fn widths(s: &Strip<u32>) -> Vec<(u32, f64, i32)> {
        s.visible().map(|p| (*p.item, p.x, p.width)).collect()
    }

    fn gaps(s: &Strip<u32>) -> Vec<f64> {
        s.gaps().map(|gap| gap.x).collect()
    }

    #[test]
    fn splitting_pairs_with_the_right_neighbour_and_back() {
        let mut s = strip(3);
        s.move_focus(-2, T0);
        settle(&mut s);
        assert!(s.toggle_split(T0));
        assert_eq!(widths(&s), [(0, 0.0, 490), (1, 510.0, 490)]);
        assert_eq!(s.focused(), Some(&0));
        settle(&mut s);
        assert_eq!(s.separator(), Some(500.0));
        s.focus_touched(&1);
        // The window with focus stays put and grows.
        assert!(s.toggle_split(T0));
        assert_eq!(widths(&s), [(1, 0.0, 1000)]);
        assert_eq!(s.items().collect::<Vec<_>>(), [&0, &1, &2]);
    }

    #[test]
    fn any_two_windows_can_be_put_together() {
        // From the empty screen after them.
        let mut s = strip(4);
        s.focus_page(4, T0);
        settle(&mut s);
        assert_eq!(s.pair(&2, &0, T0), Some(1));
        settle(&mut s);
        assert_eq!(on_screen(&s), [(2, 0.0), (0, 510.0)]);
        assert_eq!((s.pages().len(), s.focused_page()), (3, 1));
        // Out of a pair that one of them is in already, which the other then has for itself.
        assert_eq!(s.pair(&0, &3, T0), Some(2));
        settle(&mut s);
        let pages = |s: &Strip<u32>| -> Vec<Vec<u32>> {
            let page = |page: Vec<Placed<u32>>| page.iter().map(|placed| *placed.item).collect();
            s.pages().into_iter().map(page).collect()
        };
        assert_eq!(pages(&s), [vec![1], vec![2], vec![0, 3]]);
        // To the other side, or as they are.
        assert_eq!(s.pair(&3, &0, T0), Some(2));
        s.focus(&1, T0);
        assert_eq!(s.pair(&3, &0, T0), Some(2));
        settle(&mut s);
        assert_eq!(on_screen(&s), [(3, 0.0), (0, 510.0)]);
        assert_eq!(pages(&s), [vec![1], vec![2], vec![3, 0]]);
        assert_eq!((s.pair(&3, &3, T0), s.pair(&3, &9, T0)), (None, None));
    }

    #[test]
    fn splitting_the_last_window_uses_the_left_neighbour() {
        let mut s = strip(3);
        assert!(s.toggle_split(T0));
        assert_eq!(widths(&s), [(1, 0.0, 490), (2, 510.0, 490)]);
        assert_eq!(s.focused(), Some(&2));
        // The next one takes a single window out of a pair.
        s.move_focus(-2, T0);
        settle(&mut s);
        assert!(s.toggle_split(T0));
        assert_eq!(widths(&s), [(0, 0.0, 490), (1, 510.0, 490)]);
        assert_eq!(s.pages.len(), 2);
        assert!(!strip(1).toggle_split(T0));
        assert!(!strip(0).toggle_split(T0));
    }

    #[test]
    fn separator_moves_within_limits() {
        let mut s = strip(2);
        assert_eq!(s.separator(), None);
        s.move_separator(300.0);
        s.toggle_split(T0);
        s.move_separator(304.0);
        assert_eq!(widths(&s), [(0, 0.0, 294), (1, 314.0, 686)]);
        s.move_separator(-50.0);
        assert_eq!(widths(&s), [(0, 0.0, 196), (1, 216.0, 784)]);
        s.drag_begin();
        assert_eq!(s.separator(), None);
    }

    #[test]
    fn gaps_can_change_without_moving_the_windows() {
        let mut s = strip(4);
        assert!(s.toggle_split(T0));
        s.move_focus(-2, T0);
        settle(&mut s);
        assert_eq!(s.gaps().count(), 0);
        s.set_gap(2);
        assert_eq!(widths(&s), [(1, 0.0, 1000)]);
        s.toggle_split(T0);
        settle(&mut s);
        assert_eq!(widths(&s), [(1, 0.0, 499), (2, 501.0, 499)]);
        assert_eq!(gaps(&s), [499.0]);
        // On the way to the next page, the one between the two comes into view.
        s.drag_begin();
        s.drag_to(-600.0);
        assert_eq!(gaps(&s), [400.0]);
    }

    fn closing(s: &Strip<u32>) -> Vec<(u32, f64)> {
        s.closing().map(|(p, _)| (*p.item, p.x)).collect()
    }

    #[test]
    fn closed_window_leaves_together_with_the_one_that_comes_in() {
        // The window on the left comes in, so it goes to the right.
        let mut s = strip(2);
        s.remove(&1, T0);
        assert_eq!(closing(&s), [(1, 0.0)]);
        s.tick(T0 + Duration::from_millis(100));
        let (x, coming) = (closing(&s)[0].1, on_screen(&s));
        assert!(x > 100.0);
        assert_eq!(coming, [(0, x - 1020.0)]);
        settle(&mut s);
        assert_eq!(closing(&s), []);

        // There is none on the left, so the next one comes in from the right.
        let mut s = strip(2);
        s.move_focus(-1, T0);
        settle(&mut s);
        s.remove(&0, T0);
        assert_eq!(closing(&s), [(0, 0.0)]);
        s.tick(T0 + Duration::from_millis(100));
        let x = closing(&s)[0].1;
        assert!(x < -100.0);
        assert_eq!(on_screen(&s), [(1, x + 1020.0)]);
        settle(&mut s);
        assert_eq!(closing(&s), []);
        assert_eq!(on_screen(&s), [(1, 0.0)]);

        // The last one slides away on its own, and a new window ends that.
        s.remove(&1, T0);
        assert_eq!(closing(&s), [(1, 0.0)]);
        s.insert(5, T0);
        assert_eq!(closing(&s), []);
        settle(&mut s);
        assert_eq!(on_screen(&s), [(5, 0.0)]);
    }

    fn drawn(s: &Strip<u32>) -> Vec<(u32, f64, i32)> {
        s.drawn().map(|p| (*p.item, p.x, p.width)).collect()
    }

    /// Tick to this long after `T0`.
    fn at(s: &mut Strip<u32>, millis: u64) -> Vec<(u32, f64, i32)> {
        s.tick(T0 + Duration::from_millis(millis));
        drawn(s)
    }

    #[test]
    fn closed_half_stays_until_the_other_has_grown_over_it() {
        for closed in [0, 1] {
            let mut s = strip(2);
            s.toggle_split(T0);
            settle(&mut s);
            s.remove(&closed, T0);
            let x = |item| if item == 0 { 0.0 } else { 510.0 };
            let other = 1 - closed;
            assert_eq!(widths(&s), [(other, 0.0, 1000)]);
            // It keeps its size until the app has drawn itself larger.
            assert_eq!(at(&mut s, 100), [(other, x(other), 490)]);
            assert_eq!(closing(&s), [(closed, x(closed))]);
            assert_eq!(s.waiting_for().collect::<Vec<_>>(), [&other]);
            s.stop_waiting(T0 + Duration::from_millis(100));
            assert_eq!(at(&mut s, 200), [(other, x(other) / 2.0, 745)]);
            assert!(s.is_moving() && s.is_growing());
            assert_eq!(at(&mut s, 300), [(other, 0.0, 1000)]);
            assert_eq!(closing(&s), []);
            assert!(!s.is_moving());
        }
    }

    #[test]
    fn a_slow_app_is_not_waited_for_forever() {
        let mut s = strip(2);
        s.toggle_split(T0);
        settle(&mut s);
        s.remove(&0, T0);
        at(&mut s, 400);
        assert_eq!(s.waiting_for().count(), 0);
        assert_eq!(at(&mut s, 600), [(1, 0.0, 1000)]);
    }

    #[test]
    fn windows_move_together_when_they_start_and_stop_sharing() {
        // The neighbour comes in from the right.
        let mut s = strip(2);
        s.move_focus(-1, T0);
        settle(&mut s);
        s.toggle_split(T0);
        assert_eq!(at(&mut s, 0), [(0, 0.0, 1000)]);
        assert_eq!(s.old_look(&0), Some(1.0));
        assert_eq!(s.old_look(&1), None);
        assert_eq!(at(&mut s, 150), [(0, 0.0, 618), (1, 637.5, 490)]);
        assert!((s.old_look(&0).unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(gaps(&s), [617.5]);
        assert_eq!(s.separator(), None);
        assert_eq!(at(&mut s, 200), [(0, 0.0, 490), (1, 510.0, 490)]);
        assert_eq!(s.old_look(&0), None);

        // The one without focus goes back out.
        s.toggle_split(T0);
        assert_eq!(at(&mut s, 0), [(0, 0.0, 490), (1, 510.0, 490)]);
        s.stop_waiting(T0);
        assert_eq!(at(&mut s, 100), [(0, 0.0, 745), (1, 765.0, 490)]);
        assert_eq!(at(&mut s, 200), [(0, 0.0, 1000)]);

        // The same with the neighbour on the left, and with a swipe in between.
        s.move_focus(1, T0);
        settle(&mut s);
        s.toggle_split(T0);
        assert_eq!(at(&mut s, 100), [(0, -255.0, 490), (1, 255.0, 745)]);
        s.drag_begin();
        s.drag_to(100.0);
        assert_eq!(drawn(&s), [(0, -225.0, 490), (1, 285.0, 745)]);
        s.drag_cancel(T0);
        settle(&mut s);
        s.toggle_split(T0);
        s.stop_waiting(T0);
        assert_eq!(at(&mut s, 100), [(0, -255.0, 490), (1, 255.0, 745)]);
        assert_eq!(at(&mut s, 200), [(1, 0.0, 1000)]);
    }

    /// Tick to this long after `T0`. Returns the top edges and heights.
    fn stack_at(s: &mut Strip<u32>, millis: u64) -> Vec<(u32, f64, i32)> {
        s.tick(T0 + Duration::from_millis(millis));
        assert!(s.drawn().all(|p| (p.x, p.width) == (0.0, 1000)));
        s.drawn().map(|p| (*p.item, p.y, p.height)).collect()
    }

    #[test]
    fn two_windows_can_be_stacked() {
        let mut s = strip(3);
        s.toggle_split(T0);
        settle(&mut s);
        s.move_separator(304.0);
        s.resize((1000, 1520), true);
        // They keep their shares of the screen.
        assert_eq!(stack_at(&mut s, 0), [(1, 0.0, 450), (2, 470.0, 1050)]);
        assert!(s.is_above_another(&1) && !s.is_above_another(&2) && !s.is_above_another(&0));
        s.move_separator(760.0);
        assert_eq!(s.separator(), Some(760.0));
        assert_eq!(stack_at(&mut s, 0), [(1, 0.0, 750), (2, 770.0, 750)]);
        assert_eq!(s.separators().collect::<Vec<_>>(), [(500.0, 760.0)]);
        let line = |x, y, w, h| Area { x, y, w, h };
        let gaps = |s: &Strip<u32>| s.gaps().collect::<Vec<_>>();
        assert_eq!(gaps(&s), [line(0.0, 750.0, 1000.0, 20.0)]);

        // They still slide to the side together.
        s.drag_begin();
        s.drag_to(400.0);
        let lines = [
            line(380.0, 0.0, 20.0, 1520.0),
            line(400.0, 750.0, 1000.0, 20.0),
        ];
        assert_eq!(gaps(&s), lines);
        s.drag_cancel(T0);
        settle(&mut s);

        // The on-screen keyboard takes some of the height.
        s.resize((1000, 1020), true);
        assert_eq!(stack_at(&mut s, 0), [(1, 0.0, 500), (2, 520.0, 500)]);
        s.resize((1000, 500), false);
        assert_eq!(widths(&s), [(1, 0.0, 490), (2, 510.0, 490)]);
    }

    #[test]
    fn stacked_windows_come_and_go_up_and_down() {
        // The neighbour on the right comes from below, and goes there again.
        let mut s = strip(2);
        s.resize((1000, 1020), true);
        s.move_focus(-1, T0);
        settle(&mut s);
        s.toggle_split(T0);
        assert_eq!(stack_at(&mut s, 0), [(0, 0.0, 1020)]);
        assert_eq!(s.old_look(&0), Some(1.0));
        assert_eq!(stack_at(&mut s, 100), [(0, 0.0, 760), (1, 780.0, 500)]);
        assert_eq!(s.gaps().map(|gap| gap.y).collect::<Vec<_>>(), [760.0]);
        assert_eq!(stack_at(&mut s, 200), [(0, 0.0, 500), (1, 520.0, 500)]);
        s.toggle_split(T0);
        assert_eq!(s.waiting_for().collect::<Vec<_>>(), [&0]);
        s.stop_waiting(T0);
        assert_eq!(stack_at(&mut s, 100), [(0, 0.0, 760), (1, 780.0, 500)]);
        assert_eq!(stack_at(&mut s, 200), [(0, 0.0, 1020)]);

        // The one on the left does the same above.
        s.move_focus(1, T0);
        settle(&mut s);
        s.toggle_split(T0);
        assert_eq!(stack_at(&mut s, 100), [(0, -260.0, 500), (1, 260.0, 760)]);
        settle(&mut s);

        // A closed one stays until the other has grown over it.
        s.remove(&0, T0);
        s.stop_waiting(T0);
        assert_eq!(stack_at(&mut s, 100), [(1, 260.0, 760)]);
        let closed = s.closing().map(|(p, _)| (*p.item, p.y, p.height));
        assert_eq!(closed.collect::<Vec<_>>(), [(0, 0.0, 500)]);
        assert_eq!(stack_at(&mut s, 200), [(1, 0.0, 1020)]);
        assert!(!s.is_moving());
    }

    #[test]
    fn a_new_height_does_not_stop_a_movement_to_the_side() {
        let mut s = strip(2);
        s.toggle_split(T0);
        at(&mut s, 100);
        s.resize((1000, 300), false);
        assert!(s.is_moving());
        assert!(s.drawn().all(|p| p.height == 300));
        assert_eq!(drawn(&s), [(0, -255.0, 490), (1, 255.0, 745)]);
    }

    #[test]
    fn windows_open_and_close_in_their_own_time() {
        let mut s = strip(1);
        let timing = Timing {
            duration: Duration::from_millis(1000),
            curve: Curve::Linear,
        };
        s.set_timings(Timings {
            open: timing,
            close: timing,
            ..timings()
        });
        s.insert(1, T0);
        at(&mut s, 250);
        assert_eq!((s.opened(&0), s.opened(&1)), (1.0, 0.25));
        at(&mut s, 1000);
        assert_eq!(s.opened(&1), 1.0);
        assert!(!s.is_moving());
        s.remove(&1, T0);
        at(&mut s, 750);
        assert_eq!(s.closing().next().unwrap().1, 0.25);
        at(&mut s, 1000);
        assert!(!s.is_moving());
    }

    #[test]
    fn everything_can_be_instant() {
        let mut s = strip(3);
        s.set_timings(Timings::default());
        s.move_focus(-1, T0);
        assert_eq!(at(&mut s, 0), [(1, 0.0, 1000)]);
        s.toggle_split(T0);
        assert_eq!(at(&mut s, 0), [(1, 0.0, 490), (2, 510.0, 490)]);
        s.remove(&2, T0);
        s.stop_waiting(T0);
        assert_eq!(at(&mut s, 0), [(1, 0.0, 1000)]);
        s.remove(&1, T0);
        assert_eq!(at(&mut s, 0), [(0, 0.0, 1000)]);
        assert!(!s.is_moving());
    }

    #[test]
    fn other_curves_ignore_the_speed_of_the_fingers() {
        let mut s = strip(2);
        let mut timings = timings();
        timings.slide.curve = Curve::Linear;
        s.set_timings(timings);
        s.drag_begin();
        s.drag_to(200.0);
        s.drag_end(3000.0, T0);
        at(&mut s, 200);
        assert_eq!(on_screen(&s), [(0, -410.0), (1, 610.0)]);
        at(&mut s, 400);
        assert_eq!(on_screen(&s), [(0, 0.0)]);
    }

    #[test]
    fn swipes_move_whole_pages_and_arrows_visit_each_window() {
        let mut s = strip(3);
        s.toggle_split(T0);
        s.drag_begin();
        s.drag_to(500.0);
        s.drag_end(0.0, T0);
        settle(&mut s);
        assert_eq!(s.focused(), Some(&0));
        s.move_focus(1, T0);
        assert_eq!(s.focused(), Some(&1));
        s.move_focus(1, T0);
        assert_eq!(s.focused(), Some(&2));
        // Then the empty screen, and no further.
        s.move_focus(1, T0);
        s.move_focus(1, T0);
        assert_eq!(s.focused(), None);
        s.move_focus(-1, T0);
        assert_eq!(s.focused(), Some(&2));
    }

    #[test]
    fn closing_one_of_two_gives_the_other_the_screen() {
        let mut s = strip(2);
        s.toggle_split(T0);
        s.remove(&1, T0);
        assert_eq!(widths(&s), [(0, 0.0, 1000)]);
        assert_eq!(s.focused(), Some(&0));
    }

    #[test]
    fn touching_a_window_that_slides_out_does_not_go_back_to_it() {
        let mut s = strip(2);
        s.focus_touched(&0);
        assert_eq!(s.focused(), Some(&1));
        s.focus(&0, T0);
        assert_eq!(s.focused(), Some(&0));
    }
}
