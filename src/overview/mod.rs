//! The overview: every open window at once, to pick one, close some or rearrange them.
//!
//! Like the strip, this is plain arithmetic that does not know about Wayland. It works
//! out where each window goes and how it gets there. Time is always passed in.
//!
//! It is the strip from further away: one row that slides sideways. With several screens, it
//! shows on one of them. The windows of the others are in a part of their own at the side, so
//! that windows can be dragged there and back.

mod layout;
mod press;

use std::time::Duration;

use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::{animation::Timing, config::Pinch, monitors::MonitorId};
pub use layout::divide;
use layout::{grid, row};
use press::Press;
pub use press::{Outcome, HOLD_TIME};

type Rect = Rectangle<f64, Logical>;

/// A window that was swiped away comes back if it has not closed by then, because the
/// app may be asking whether to save.
const CLOSE_TIME: Duration = Duration::from_millis(900);
/// The spring that brings the row to rest, a little too far and back.
const STIFFNESS: f64 = 200.0;
const DAMPING: f64 = 22.0;
/// It is worked out in steps no longer than this, in seconds.
const STEP: f64 = 0.004;
/// A pause between frames counts as no more than this.
const LONGEST_FRAME: Duration = tap_gesture::MAX_DT;
/// How far the row goes on after a finger lets go, in seconds at that speed.
const COAST: f64 = 0.25;
/// A finger this fast goes to the next screenful, however short its way, in pages per second.
const FLICK: f64 = 0.35;
const FASTEST: f64 = 10.0;
/// How much the row follows a finger beyond its ends.
const RESISTANCE: f64 = 0.35;

/// The windows of one screen, and where they show.
#[derive(Debug, Clone)]
pub struct Group<T> {
    pub monitor: MonitorId,
    /// The windows of each screenful, with their places in it.
    pub pages: Vec<Vec<(T, Rect)>>,
    /// The size of a screenful.
    pub size: Size<f64, Logical>,
    /// The part of the screen with the overview that they get.
    pub area: Rect,
    /// Room above them for a name.
    pub header: f64,
    /// Room below each screenful, for what is there to read or tap.
    pub footer: f64,
    /// The screenful that shows outside the overview.
    pub current: usize,
}

/// A position among the screenfuls of a screen.
type Position = (MonitorId, usize);

/// How far along movements are.
#[derive(Debug, Clone, Copy)]
struct Clock {
    timing: Timing,
    now: Duration,
    /// While fingers pinch, this is how far along everything is instead, from 0 to 1.
    pinched: Option<f64>,
}

impl Clock {
    fn progress(&self, start: Duration) -> f64 {
        let timed = || self.timing.progress(start, self.now);
        self.pinched.unwrap_or_else(timed)
    }
}

/// A window on its way to its place, or there.
#[derive(Debug, Clone)]
struct Cell<T> {
    item: T,
    from: Rect,
    to: Rect,
    /// When it left `from`.
    start: Duration,
    /// It was swiped away at this time.
    dismissed: Option<Duration>,
    /// The screenful it is on, counting those as they show.
    page: Position,
    /// How wide it is outside the overview.
    full: f64,
}

/// A window as it shows now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown<'a, T> {
    pub item: &'a T,
    pub place: Rect,
    /// How large it is, where 1 is its normal size.
    pub zoom: f64,
    pub alpha: f64,
    /// Only what is in here shows.
    pub clip: Option<Rect>,
}

impl<T> Cell<T> {
    fn at(&self, clock: Clock) -> Rect {
        let done = clock.progress(self.start);
        if done >= 1.0 {
            return self.to;
        }
        let between = |a: f64, b: f64| a + (b - a) * done;
        Rectangle::new(
            (
                between(self.from.loc.x, self.to.loc.x),
                between(self.from.loc.y, self.to.loc.y),
            )
                .into(),
            (
                between(self.from.size.w, self.to.size.w),
                between(self.from.size.h, self.to.size.h),
            )
                .into(),
        )
    }

    /// Move it along with the row.
    fn shift(&mut self, by: f64) {
        self.from.loc.x += by;
        self.to.loc.x += by;
    }

    fn send_to(&mut self, to: Rect, clock: Clock) {
        let corner = to.loc - self.to.loc;
        let size = to.size - self.to.size;
        let changes = [corner.x, corner.y, size.w, size.h];
        if changes.iter().all(|change| change.abs() < 0.01) {
            // Sliding the row adds up to tiny differences.
            self.to = to;
        } else {
            self.from = self.at(clock);
            self.to = to;
            self.start = clock.now;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Closed,
    /// `shade` is how dark the wallpaper was at first.
    Open {
        since: Duration,
        shade: f64,
    },
    /// The windows are on their way back to the strip.
    Leaving {
        since: Duration,
        shade: f64,
    },
}

/// The row on its way to a screenful.
#[derive(Debug, Clone, Copy)]
struct Glide {
    to: f64,
    /// In pages per second.
    velocity: f64,
}

#[derive(Debug)]
pub struct Overview<T> {
    phase: Phase,
    cells: Vec<Cell<T>>,
    /// The part of each screen and its places for screenfuls, with the one that shows the
    /// overview first.
    places: Vec<(MonitorId, Rect, Vec<Rect>)>,
    press: Option<Press<T>>,
    /// Which screenful is in the middle of the row.
    view: f64,
    glide: Option<Glide>,
    /// Where the row was when a swipe with several fingers took hold of it.
    swiped_from: Option<f64>,
    /// From one screenful in the row to the next, in logical pixels.
    pitch: f64,
    /// The user moved the row, so what is in the middle was chosen.
    is_chosen: bool,
    /// The first window of the screenful that shows outside the overview.
    current: Option<T>,
    /// Fingers that pinch it open or closed, and how far along that is.
    pinch: Option<(Pinch, f64)>,
    /// How long windows take to get to a new place.
    pub timing: Timing,
    /// The time of the last update.
    now: Duration,
}

impl<T: PartialEq + Clone> Overview<T> {
    pub fn new() -> Self {
        Self {
            phase: Phase::Closed,
            cells: Vec::new(),
            places: Vec::new(),
            press: None,
            view: 0.0,
            glide: None,
            swiped_from: None,
            pitch: 1.0,
            is_chosen: false,
            current: None,
            pinch: None,
            timing: Timing::default(),
            now: Duration::ZERO,
        }
    }

    /// Whether it gets the input that is meant for windows.
    pub fn is_open(&self) -> bool {
        matches!(self.phase, Phase::Open { .. })
    }

    /// Whether to draw it instead of the strip.
    pub fn is_showing(&self) -> bool {
        self.phase != Phase::Closed
    }

    /// Whether the next frame will differ even if nothing else happens.
    pub fn is_moving(&self) -> bool {
        self.is_showing()
            && self.pinch.is_none()
            && (self.shade(self.now) < 1.0
                || self.glide.is_some()
                || self.edge_speed() != 0.0
                || self
                    .lifting()
                    .is_some_and(|l| !self.timing.is_over(l.since, self.now))
                || self.cells.iter().any(|cell| {
                    !self.timing.is_over(cell.start, self.now) || cell.dismissed.is_some()
                }))
    }

    fn clock(&self, now: Duration) -> Clock {
        Clock {
            timing: self.timing,
            now,
            pinched: self.pinch.map(|(_, part)| part),
        }
    }

    /// Let it follow a pinch from here on, right after it was opened or left.
    pub fn begin_pinch(&mut self, pinch: Pinch) {
        if self.is_showing() {
            self.pinch = Some((pinch, 0.0));
        }
    }

    /// `part` is how far along it is, from 0 to 1.
    pub fn pinch_to(&mut self, part: f64) {
        if let Some((_, pinched)) = &mut self.pinch {
            *pinched = part;
        }
    }

    /// Go on without the fingers from where things are. Returns the pinch, unless something
    /// else ended the overview in the meantime.
    pub fn end_pinch(&mut self, now: Duration) -> Option<Pinch> {
        let (clock, before) = (self.clock(now), self.shade(now));
        let (pinch, _) = self.pinch.take()?;
        for cell in &mut self.cells {
            cell.from = cell.at(clock);
            cell.start = now;
        }
        if let Phase::Open { since, shade } | Phase::Leaving { since, shade } = &mut self.phase {
            (*since, *shade) = (now, before);
        }
        Some(pinch)
    }

    /// How dark to make the wallpaper, from 0 to 1.
    pub fn shade(&self, now: Duration) -> f64 {
        let clock = self.clock(now);
        let between = |from: f64, to: f64, since| from + (to - from) * clock.progress(since);
        match self.phase {
            Phase::Closed => 0.0,
            Phase::Open { since, shade } => between(shade, 1.0, since),
            Phase::Leaving { since, shade } => between(shade, 0.0, since),
        }
    }

    /// Open it. `windows` are the places on the strip that they start from.
    pub fn open(&mut self, windows: impl Iterator<Item = (T, Rect)>, now: Duration) {
        // It may still be closing, so start from there.
        let (clock, shade) = (self.clock(now), self.shade(now));
        let before = std::mem::take(&mut self.cells);
        self.cells = windows
            .map(|(item, slot)| {
                let from = before.iter().find(|cell| cell.item == item);
                let from = from.map_or(slot, |cell| cell.at(clock));
                Cell {
                    item,
                    from,
                    to: from,
                    start: now,
                    dismissed: None,
                    page: (0, 0),
                    full: slot.size.w,
                }
            })
            .collect();
        self.phase = Phase::Open { since: now, shade };
        self.press = None;
        (self.glide, self.is_chosen, self.current) = (None, false, None);
        self.swiped_from = None;
        self.pinch = None;
    }

    /// Let the windows go back to these places on the strip.
    pub fn leave(&mut self, windows: impl Iterator<Item = (T, Rect)>, now: Duration) {
        if !self.is_open() {
            return;
        }
        let shade = self.shade(now);
        self.phase = Phase::Leaving { since: now, shade };
        self.press = None;
        self.swiped_from = None;
        let mut windows: Vec<_> = windows
            .map(|(item, place)| (item, place, place.size.w))
            .collect();
        // Those of other screens fade where they are.
        for cell in &self.cells {
            if self.is_guest(cell) && !windows.iter().any(|(item, ..)| *item == cell.item) {
                windows.push((cell.item.clone(), cell.to, cell.full));
            }
        }
        self.follow(windows.into_iter(), now);
    }

    /// Whether it is on another screen than the one with the overview.
    fn is_guest(&self, cell: &Cell<T>) -> bool {
        let own = self.places.first();
        own.is_some_and(|(monitor, ..)| *monitor != cell.page.0)
    }

    /// The part for each of the other screens, and whether something is about to go there.
    pub fn zones(&self) -> impl Iterator<Item = (MonitorId, Rect, bool)> + '_ {
        let to = self.lifting().map(|lifted| lifted.to.0);
        let zones = self.places.iter().skip(1);
        zones.map(move |(monitor, area, _)| (*monitor, *area, to == Some(*monitor)))
    }

    pub fn items(&self) -> impl Iterator<Item = &T> {
        self.cells.iter().map(|cell| &cell.item)
    }

    /// Stop showing it at once.
    pub fn end(&mut self) {
        *self = Self {
            timing: self.timing,
            now: self.now,
            ..Self::new()
        };
    }

    // ---- The row ----

    /// The number of the last screenful in the row.
    fn last(&self) -> f64 {
        let count = self.places.first().map_or(0, |(.., places)| places.len());
        count.saturating_sub(1) as f64
    }

    fn set_view(&mut self, view: f64) {
        let by = (self.view - view) * self.pitch;
        self.view = view;
        let own = self.places.first().map(|(monitor, ..)| *monitor);
        for cell in &mut self.cells {
            if Some(cell.page.0) == own {
                cell.shift(by);
            }
        }
    }

    fn glide_to(&mut self, page: f64, velocity: f64) {
        let to = page.clamp(0.0, self.last());
        let is_there = to == self.view && velocity == 0.0;
        self.glide = (!is_there).then_some(Glide { to, velocity });
    }

    /// Go on by some screenfuls.
    pub fn step(&mut self, pages: f64) {
        // Some wheels send many events for one step.
        let is_on_the_way = |glide: Glide| (glide.to - self.view).abs() > 0.6;
        if self.glide.is_some_and(is_on_the_way) {
            return;
        }
        let from = self.glide.map_or(self.view, |glide| glide.to).round();
        let velocity = self.glide.map_or(0.0, |glide| glide.velocity);
        self.is_chosen = true;
        self.glide_to(from + pages, velocity);
    }

    /// Move the row by this many logical pixels, without any hurry to come to rest.
    pub fn scroll(&mut self, by: f64) {
        self.glide = None;
        self.is_chosen = true;
        self.set_view((self.view + by / self.pitch).clamp(0.0, self.last()));
    }

    /// Bring the nearest screenful to the middle.
    pub fn settle(&mut self) {
        if self.glide.is_none() {
            self.glide_to(self.view.round(), 0.0);
        }
    }

    /// From one screenful in the row to the next, in logical pixels.
    pub fn pitch(&self) -> f64 {
        self.pitch
    }

    /// A swipe with several fingers takes hold of the row.
    pub fn swipe_begin(&mut self) {
        self.glide = None;
        self.swiped_from = Some(self.view);
    }

    /// Whether such a swipe has hold of it.
    pub fn is_swiped(&self) -> bool {
        self.swiped_from.is_some()
    }

    /// The fingers went `pages` screenfuls to the right since they took hold.
    pub fn swipe_to(&mut self, pages: f64) {
        if let Some(from) = self.swiped_from {
            self.glide = None;
            self.pull_row(from - pages);
        }
    }

    /// The fingers lifted at this speed, in screenfuls per second to the right.
    pub fn swipe_end(&mut self, speed: f64) {
        if let Some(from) = self.swiped_from.take() {
            self.fling(from, -speed);
        }
    }

    /// Move the row to where fingers want it. It resists beyond its ends.
    fn pull_row(&mut self, view: f64) {
        let inside = view.clamp(0.0, self.last());
        self.is_chosen = true;
        self.set_view(inside + (view - inside) * RESISTANCE);
    }

    /// Fingers let go of the row, which was at `from` before, at this speed in screenfuls per
    /// second.
    fn fling(&mut self, from: f64, speed: f64) {
        let speed = speed.clamp(-FASTEST, FASTEST);
        let mut page = (self.view + speed * COAST).round();
        if speed.abs() > FLICK && page == from.round() {
            page += speed.signum();
        }
        self.glide_to(page, speed);
    }

    /// The window to go to if none was tapped, after the user moved the row.
    pub fn chosen(&self) -> Option<&T> {
        let page = (self.places.first()?.0, self.view.round().max(0.0) as usize);
        let cell = self.cells.iter().find(|cell| cell.page == page);
        cell.filter(|_| self.is_chosen).map(|cell| &cell.item)
    }

    /// Where the row is, in pages, while it shows instead of the strip.
    pub fn position(&self) -> Option<f64> {
        (self.is_open() && self.is_chosen).then_some(self.view.clamp(0.0, self.last()))
    }

    /// Move the row for the time that has passed.
    fn tick(&mut self, passed: Duration) {
        let passed = passed.min(LONGEST_FRAME).as_secs_f64();
        let speed = self.edge_speed();
        if speed != 0.0 {
            self.glide = None;
            let view = self.view + speed * passed;
            return self.set_view(view.clamp(0.0, self.last()));
        }
        let Some(mut glide) = self.glide else { return };
        let mut spring = tap_gesture::Spring {
            value: self.view,
            target: glide.to,
            velocity: glide.velocity,
            stiffness: STIFFNESS,
            damping: DAMPING,
            max_step: STEP,
        };
        spring.advance_secs(passed);
        glide.velocity = spring.velocity;
        let is_there = self.timing.is_instant() || spring.is_settled(0.001, 0.01);
        self.glide = (!is_there).then_some(glide);
        self.set_view(if is_there { glide.to } else { spring.value });
    }

    // ---- Everything together ----

    /// While it is open, bring it up to date with the strips. The first group is the screen
    /// that shows the overview.
    pub fn arrange(&mut self, groups: &[Group<T>], now: Duration) {
        let passed = now.saturating_sub(self.now);
        self.now = now;
        let windows = || groups.iter().flat_map(|g| g.pages.iter().flatten());
        if let Phase::Leaving { since, .. } = self.phase {
            let same = windows().count() == self.cells.len();
            let is_over = self.pinch.is_none() && self.timing.is_over(since, now);
            if !same || is_over {
                self.end();
            }
        }
        if !self.is_open() {
            return;
        }
        if windows().next().is_none() {
            self.end();
            return;
        }
        for cell in &mut self.cells {
            if cell.dismissed.is_some_and(|at| now >= at + CLOSE_TIME) {
                cell.dismissed = None;
            }
        }
        let mut orders: Vec<Vec<_>> = groups.iter().map(|g| g.pages.iter().collect()).collect();
        if let Some(Press {
            item: Some(item),
            lifted: Some(lifted),
            ..
        }) = &self.press
        {
            // The others make room already.
            let from = orders.iter().enumerate().find_map(|(group, order)| {
                let has = |page: &&Vec<(T, Rect)>| page.iter().any(|(i, _)| i == item);
                Some((group, order.iter().position(has)?))
            });
            let to = groups.iter().position(|g| g.monitor == lifted.to.0);
            if let (Some((from, index)), Some(to)) = (from, to) {
                let page = orders[from].remove(index);
                let end = orders[to].len();
                orders[to].insert(lifted.to.1.min(end), page);
            }
        }
        self.tick(passed);
        if let Some(own) = groups.first() {
            let last = orders[0].len().saturating_sub(1);
            let page = own.current.min(last);
            let current = own.pages.get(page).and_then(|page| page.first());
            let current = current.map(|(item, _)| item.clone());
            if self.current.is_none() {
                self.view = page as f64;
            } else if current != self.current {
                self.glide_to(page as f64, 0.0);
                self.is_chosen = false;
            }
            self.current = current.or(self.current.take());
            let is_beyond = self.glide.map_or(self.view, |glide| glide.to) > last as f64;
            if is_beyond && self.press.is_none() && !self.is_swiped() {
                let to = last as f64;
                self.glide = Some(Glide { to, velocity: 0.0 });
            }
        }
        self.places.clear();
        let mut windows = Vec::new();
        let mut numbers = Vec::new();
        for (group, order) in groups.iter().zip(&orders) {
            let mut area = group.area;
            area.loc.y += group.header;
            area.size.h -= group.header;
            let places = if self.places.is_empty() {
                let row = row(order.len(), area, group.size, group.footer, self.view);
                self.pitch = row.1;
                row.0
            } else {
                grid(order.len(), area, group.size, group.footer)
            };
            for (number, (page, place)) in order.iter().zip(&places).enumerate() {
                let zoom = place.size.w / group.size.w;
                for (item, slot) in *page {
                    let corner = place.loc + slot.loc.upscale(zoom);
                    let place = Rectangle::new(corner, slot.size.upscale(zoom));
                    windows.push((item.clone(), place, slot.size.w));
                    numbers.push((group.monitor, number));
                }
            }
            self.places.push((group.monitor, group.area, places));
        }
        self.follow(windows.into_iter(), now);
        for (cell, number) in self.cells.iter_mut().zip(numbers) {
            cell.page = number;
        }
        let gone = |press: &Press<T>| {
            let item = press.item.as_ref();
            item.is_some_and(|item| !self.cells.iter().any(|cell| cell.item == *item))
        };
        if self.press.as_ref().is_some_and(gone) {
            self.press = None;
            self.settle();
        }
        self.aim();
    }

    /// Send windows to these places. The last number is how wide each is normally.
    fn follow(&mut self, windows: impl Iterator<Item = (T, Rect, f64)>, now: Duration) {
        let clock = self.clock(now);
        let mut before = std::mem::take(&mut self.cells);
        for (item, to, full) in windows {
            let known = before.iter().position(|cell| cell.item == item);
            let mut cell = match known {
                Some(index) => before.swap_remove(index),
                None => Cell {
                    item,
                    from: to,
                    to,
                    start: now,
                    dismissed: None,
                    page: (0, 0),
                    full,
                },
            };
            cell.full = full;
            if cell.dismissed.is_none() {
                cell.send_to(to, clock);
            }
            self.cells.push(cell);
        }
    }

    /// Every window and where it is now, topmost first.
    pub fn placed(&self, now: Duration) -> Vec<Shown<'_, T>> {
        let (clock, shade) = (self.clock(now), self.shade(now));
        // The row goes on behind the parts for other screens.
        let area = self.places.first().map(|(_, area, _)| *area);
        let area = area.filter(|_| self.places.len() > 1 && self.is_open());
        let mut placed: Vec<_> = self
            .cells
            .iter()
            .map(|cell| {
                let held = self.press.as_ref();
                let held = held.and_then(|press| press.place(cell, clock));
                let place = held.unwrap_or_else(|| cell.at(clock));
                let shown = Shown {
                    item: &cell.item,
                    place,
                    zoom: place.size.w / cell.full.max(1.0),
                    // These have nowhere to come from.
                    alpha: if self.is_guest(cell) { shade } else { 1.0 },
                    clip: area.filter(|_| held.is_none() && !self.is_guest(cell)),
                };
                (held.is_none(), shown)
            })
            .collect();
        // Those that are moved go over the others.
        placed.sort_by_key(|(resting, _)| *resting);
        placed.into_iter().map(|(_, shown)| shown).collect()
    }

    /// How wide a window is once it has got to its place.
    pub fn final_width(&self, item: &T) -> Option<f64> {
        let cell = self.cells.iter().find(|cell| cell.item == *item)?;
        Some(cell.to.size.w)
    }

    /// Where a screenful in the row has its place, and the part of the screen that the row shows
    /// in. There is none while one is being moved, as that changes the order.
    pub fn place_in_row(&self, page: usize) -> Option<(Rect, Rect)> {
        let (_, area, places) = self.places.first()?;
        let place = places.get(page).filter(|_| self.lifting().is_none())?;
        Some((*place, *area))
    }

    /// Whether this window was swiped away.
    pub fn is_dismissed(&self, item: &T) -> bool {
        let mut cells = self.cells.iter();
        cells.any(|cell| cell.item == *item && cell.dismissed.is_some())
    }

    pub fn item_at(&self, point: Point<f64, Logical>, now: Duration) -> Option<T> {
        self.placed(now)
            .into_iter()
            .find(|shown| {
                shown.place.contains(point) && shown.clip.is_none_or(|clip| clip.contains(point))
            })
            .map(|shown| shown.item.clone())
    }

    /// Move a window off the screen while its app closes it.
    pub fn dismiss(&mut self, item: &T, now: Duration) {
        let clock = self.clock(now);
        if let Some(cell) = self.cells.iter_mut().find(|cell| cell.item == *item) {
            let mut away = cell.to;
            away.loc.y = -away.size.h - 1.0;
            cell.send_to(away, clock);
            cell.dismissed = Some(now);
        }
    }
}

impl<T: PartialEq + Clone> Default for Overview<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
