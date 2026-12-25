//! The overview: every open window at once, to pick one, close some or rearrange them.
//!
//! Like the strip, this is plain arithmetic that does not know about Wayland. It works
//! out where each window goes and how it gets there. Time is always passed in.
//!
//! With several screens, it shows on one of them. The windows of the others are in a part of
//! their own at the side, so that windows can be dragged there and back.

use std::time::Duration;

use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::{
    animation::Timing,
    config::Pinch,
    input::Holder,
    monitors::{MonitorId, Side},
};

type Rect = Rectangle<f64, Logical>;

/// A window that was swiped away comes back if it has not closed by then, because the
/// app may be asking whether to save.
const CLOSE_TIME: Duration = Duration::from_millis(900);
/// Movement in logical pixels before a press becomes a swipe.
const SLOP: f64 = 12.0;
/// How much of its height a window has to be moved up to close it.
const CLOSE_FRACTION: f64 = 0.25;
/// How long to hold a window still until it can be moved in any direction. Without that, up
/// means to close it.
pub const HOLD_TIME: Duration = Duration::from_millis(400);
/// How much larger a screenful gets when it is picked up.
const LIFT_ZOOM: f64 = 0.06;
/// Room around the screenfuls, as a fraction of the width.
const MARGIN: f64 = 0.03;
/// Largest size of a screenful, for when there are few.
const MAX_ZOOM: f64 = 0.6;
/// How much of the screen goes to the other screens on one side.
const ZONE: f64 = 0.24;
/// Room around these parts, in logical pixels.
const ZONE_MARGIN: f64 = 12.0;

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
}

/// A position among the screenfuls of a screen.
type Position = (MonitorId, usize);

/// The part for each of the other screens, given the side that it is on, and what is left.
pub fn divide(area: Rect, sides: &[Side]) -> (Rect, Vec<Rect>) {
    let has = |side| sides.contains(&side);
    let (across, down) = (area.size.w * ZONE, area.size.h * ZONE);
    let start = |side, room| if has(side) { room } else { 0.0 };
    let (left, top) = (start(Side::Left, across), start(Side::Above, down));
    let (right, bottom) = (start(Side::Right, across), start(Side::Below, down));
    let rest = Rectangle::new(
        area.loc + Point::from((left, top)),
        (area.size.w - left - right, area.size.h - top - bottom).into(),
    );
    let zones = sides.iter().enumerate().map(|(index, side)| {
        // Several on one side share it.
        let before = sides[..index].iter().filter(|s| *s == side).count() as f64;
        let share = 1.0 / sides.iter().filter(|s| *s == side).count() as f64;
        let (x, y) = (area.size.w * share * before, area.size.h * share * before);
        let (corner, size) = match side {
            Side::Left => ((0.0, y), (across, area.size.h * share)),
            Side::Right => ((area.size.w - across, y), (across, area.size.h * share)),
            Side::Above => ((x, 0.0), (area.size.w * share, down)),
            Side::Below => ((x, area.size.h - down), (area.size.w * share, down)),
        };
        let margin = Point::from((ZONE_MARGIN, ZONE_MARGIN));
        let size = Size::from(size) - margin.upscale(2.0).to_size();
        Rectangle::new(area.loc + Point::from(corner) + margin, size)
    });
    (rest, zones.collect())
}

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

    fn send_to(&mut self, to: Rect, clock: Clock) {
        if self.to != to {
            self.from = self.at(clock);
            self.to = to;
            self.start = clock.now;
        }
    }
}

/// A finger or mouse button that is down on the overview.
#[derive(Debug, Clone)]
struct Press<T> {
    holder: Holder,
    item: Option<T>,
    began: Point<f64, Logical>,
    since: Duration,
    /// How far up the window was pulled.
    pulled: f64,
    /// It strayed too far to be a tap.
    moved: bool,
    lifted: Option<Lifted<T>>,
}

/// A screenful that is being moved to another place.
#[derive(Debug, Clone)]
struct Lifted<T> {
    /// Its windows as they were when it was picked up.
    cells: Vec<Cell<T>>,
    since: Duration,
    /// How far it was dragged from there.
    by: Point<f64, Logical>,
    /// Where it was, and where it goes.
    from: Position,
    to: Position,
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
    fn place(&self, cell: &Cell<T>, clock: Clock) -> Option<Rect> {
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
    /// Go to this window, or back to where it was opened.
    Leave(Option<T>),
    /// Go to this screen, where nothing in particular was tapped.
    Visit(MonitorId),
    Close(T),
    /// Make the screenful with this window the one at this position on this screen.
    Move(T, MonitorId, usize),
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

#[derive(Debug)]
pub struct Overview<T> {
    phase: Phase,
    cells: Vec<Cell<T>>,
    /// The part of each screen and its places for screenfuls, with the one that shows the
    /// overview first.
    places: Vec<(MonitorId, Rect, Vec<Rect>)>,
    press: Option<Press<T>>,
    /// Fingers that pinch it open or closed, and how far along that is.
    pinch: Option<(Pinch, f64)>,
    /// Room below each screenful, for the names of the windows.
    pub footer: f64,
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
            pinch: None,
            footer: 0.0,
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

    fn lifting(&self) -> Option<&Lifted<T>> {
        self.press.as_ref()?.lifted.as_ref()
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
            footer: self.footer,
            timing: self.timing,
            now: self.now,
            ..Self::new()
        };
    }

    /// While it is open, bring it up to date with the strips. The first group is the screen
    /// that shows the overview.
    pub fn arrange(&mut self, groups: &[Group<T>], now: Duration) {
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
        self.places.clear();
        let mut windows = Vec::new();
        let mut numbers = Vec::new();
        for (group, order) in groups.iter().zip(&orders) {
            let mut area = group.area;
            area.loc.y += group.header;
            area.size.h -= group.header;
            let places = grid(order.len(), area, group.size, self.footer);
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
        }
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

    pub fn item_at(&self, point: Point<f64, Logical>, now: Duration) -> Option<T> {
        self.placed(now)
            .into_iter()
            .find(|shown| shown.place.contains(point))
            .map(|shown| shown.item.clone())
    }

    /// A finger or mouse button went down.
    pub fn press(&mut self, holder: Holder, point: Point<f64, Logical>, now: Duration) {
        if self.press.is_none() {
            self.press = Some(Press {
                holder,
                item: self.item_at(point, now),
                began: point,
                since: now,
                pulled: 0.0,
                moved: false,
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
        if !press.moved && moved.x.hypot(moved.y) > SLOP {
            press.moved = true;
            // Up is to close it. Everything else is to move it.
            if -moved.y < moved.x.abs() {
                press.lift(&self.cells, now);
            }
        }
        if let Some(lifted) = &mut press.lifted {
            lifted.by = moved;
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
                (item, _) => Outcome::Leave(item),
            });
        }
        let height = self.let_go(&press, now);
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
            self.let_go(&press, now);
        }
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

/// Rows of places with the shape of a `screen`, as large as fits, for `count` screenfuls. Each
/// has at least `footer` of room below it.
fn grid(count: usize, area: Rect, screen: Size<f64, Logical>, footer: f64) -> Vec<Rect> {
    if count == 0 {
        return Vec::new();
    }
    let Size { w, h, .. } = area.size;
    let margin = w * MARGIN;
    let below = margin.max(footer);
    let fit = |columns: usize| {
        let rows = count.div_ceil(columns);
        let (columns, rows) = (columns as f64, rows as f64);
        let across = (w - margin * (columns + 1.0)) / columns / screen.w;
        let down = (h - margin - below * rows) / rows / screen.h;
        across.min(down).clamp(0.01, MAX_ZOOM)
    };
    let columns = (1..=count)
        // With equal sizes, prefer a wide row.
        .max_by(|a, b| fit(*a).total_cmp(&fit(*b)))
        .unwrap_or(1);
    let size = screen.upscale(fit(columns));
    let rows = count.div_ceil(columns);
    let total = |n: usize, one: f64, gap: f64| n as f64 * one + (n - 1) as f64 * gap;
    // Rows look centred if what is below the last one counts, but only the part beyond the
    // usual margin.
    let height = total(rows, size.h, below) + below - margin;
    (0..count)
        .map(|index| {
            let (row, column) = (index / columns, index % columns);
            let in_row = (count - row * columns).min(columns);
            let left = (w - total(in_row, size.w, margin)) / 2.0;
            let top = (h - height) / 2.0;
            let corner = Point::from((
                left + column as f64 * (size.w + margin),
                top + row as f64 * (size.h + below),
            ));
            Rectangle::new(area.loc + corner, size)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: Duration = Duration::from_secs(100);
    const LATER: Duration = Duration::from_secs(101);
    const MOVE_TIME: Duration = Duration::from_millis(200);
    const MOUSE: Holder = Holder::Mouse;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    fn area() -> Rect {
        rect(0.0, 40.0, 1000.0, 600.0)
    }

    /// As the only screen.
    fn alone(pages: &[Vec<(u32, Rect)>]) -> [Group<u32>; 1] {
        [Group {
            monitor: 0,
            pages: pages.to_vec(),
            size: area().size,
            area: area(),
            header: 0.0,
        }]
    }

    /// Three screenfuls, where the second one has two windows.
    fn pages() -> Vec<Vec<(u32, Rect)>> {
        let whole = rect(0.0, 0.0, 1000.0, 600.0);
        let half = |x| rect(x, 0.0, 499.0, 600.0);
        vec![
            vec![(0, whole)],
            vec![(1, half(0.0)), (2, half(501.0))],
            vec![(3, whole)],
        ]
    }

    fn strip() -> impl Iterator<Item = (u32, Rect)> {
        (0..4).map(|n| (n, rect(f64::from(n) * 1000.0, 40.0, 1000.0, 600.0)))
    }

    fn open() -> Overview<u32> {
        let mut overview = Overview::new();
        overview.timing.duration = MOVE_TIME;
        overview.open(strip(), T0);
        overview.arrange(&alone(&pages()), T0);
        overview
    }

    fn place(overview: &Overview<u32>, item: u32, now: Duration) -> Rect {
        let placed = overview.placed(now);
        placed.iter().find(|s| *s.item == item).unwrap().place
    }

    fn centre(place: Rect) -> Point<f64, Logical> {
        place.loc + place.size.downscale(2.0).to_point()
    }

    #[test]
    fn grid_fits_the_screen_without_overlap() {
        for count in 1..30 {
            let places = grid(count, area(), area().size, 0.0);
            assert_eq!(places.len(), count);
            for (index, place) in places.iter().enumerate() {
                assert!(area().contains_rect(*place), "{count}: {place:?}");
                assert!((place.size.w / place.size.h - 1000.0 / 600.0).abs() < 1e-6);
                for other in &places[..index] {
                    assert!(!place.overlaps(*other), "{count}");
                }
            }
        }
        // A last row that is not full is centred.
        let places = grid(3, area(), area().size, 0.0);
        assert_eq!(centre(places[2]).x, 500.0);
        // There is room for names below each row.
        for count in 1..30 {
            let places = grid(count, area(), area().size, 60.0);
            for (index, place) in places.iter().enumerate() {
                let mut whole = *place;
                whole.size.h += 60.0;
                assert!(area().contains_rect(whole), "{count}: {place:?}");
                assert!(places[..index].iter().all(|p| !p.overlaps(whole)));
            }
        }
    }

    #[test]
    fn windows_move_from_the_strip_to_the_grid_and_back() {
        let mut overview = open();
        assert_eq!(place(&overview, 0, T0), rect(0.0, 40.0, 1000.0, 600.0));
        assert!(overview.is_moving());
        overview.arrange(&alone(&pages()), LATER);
        assert!(!overview.is_moving());
        let (left, right) = (place(&overview, 1, LATER), place(&overview, 2, LATER));
        assert_eq!(left.loc.y, right.loc.y);
        assert!(left.loc.x + left.size.w < right.loc.x);

        overview.leave(strip(), LATER);
        assert!(!overview.is_open() && overview.is_showing());
        assert_eq!(place(&overview, 1, LATER), left);
        overview.arrange(&alone(&pages()), LATER + MOVE_TIME);
        assert!(!overview.is_showing());
    }

    #[test]
    fn a_pinch_moves_the_windows_by_hand() {
        let halfway = |a: Rect, b: Rect| (a.loc + b.loc).downscale(2.0);
        let slot = rect(0.0, 40.0, 1000.0, 600.0);
        let mut overview = open();
        let home = place(&overview, 0, LATER);
        overview.begin_pinch(Pinch::In);
        // Time does not matter.
        assert_eq!(place(&overview, 0, LATER), slot);
        overview.pinch_to(0.5);
        overview.arrange(&alone(&pages()), LATER);
        assert_eq!(place(&overview, 0, LATER).loc, halfway(slot, home));
        assert_eq!(overview.shade(LATER), 0.5);
        assert!(!overview.is_moving());

        // It goes on from there.
        assert_eq!(overview.end_pinch(LATER), Some(Pinch::In));
        assert_eq!(place(&overview, 0, LATER).loc, halfway(slot, home));
        assert_eq!(overview.shade(LATER), 0.5);
        let end = LATER + MOVE_TIME;
        overview.arrange(&alone(&pages()), end);
        assert_eq!(place(&overview, 0, end), home);
        assert_eq!(overview.shade(end), 1.0);

        // Back out, but not far enough.
        overview.leave(strip(), end);
        overview.begin_pinch(Pinch::Out);
        overview.pinch_to(0.25);
        let later = end + LATER;
        overview.arrange(&alone(&pages()), later);
        assert!(overview.is_showing());
        assert_eq!(overview.shade(later), 0.75);
        let before = place(&overview, 0, later);
        assert_eq!(overview.end_pinch(later), Some(Pinch::Out));
        overview.open(strip(), later);
        overview.arrange(&alone(&pages()), later);
        assert_eq!(place(&overview, 0, later), before);
        assert_eq!(overview.shade(later), 0.75);
        assert_eq!(place(&overview, 0, later + MOVE_TIME), home);
        assert_eq!(overview.end_pinch(later), None);
    }

    #[test]
    fn tap_picks_a_window_or_nothing() {
        for item in 0..4 {
            let mut overview = open();
            overview.press(MOUSE, centre(place(&overview, item, LATER)), LATER);
            let picked = overview.release(MOUSE, LATER);
            assert_eq!(picked, Some(Outcome::Leave(Some(item))));
        }
        let mut overview = open();
        overview.press(MOUSE, (1.0, 41.0).into(), LATER);
        assert_eq!(overview.release(MOUSE, LATER), Some(Outcome::Leave(None)));
        assert_eq!(overview.release(MOUSE, LATER), None);
    }

    #[test]
    fn swiping_a_window_up_closes_it_and_the_rest_close_ranks() {
        let mut overview = open();
        let before = place(&overview, 3, LATER);
        let at = centre(before);
        overview.press(MOUSE, at, LATER);
        assert!(overview.drag(MOUSE, at - Point::from((0.0, 100.0)), LATER));
        assert_eq!(place(&overview, 3, LATER).loc.y, before.loc.y - 100.0);
        assert_eq!(overview.release(MOUSE, LATER), Some(Outcome::Close(3)));
        // It goes on from there, out of sight.
        assert_eq!(place(&overview, 3, LATER).loc.y, before.loc.y - 100.0);
        let gone = LATER + MOVE_TIME;
        overview.arrange(&alone(&pages()), gone);
        assert!(place(&overview, 3, gone).loc.y < -before.size.h);

        // The app did not close.
        let back = LATER + CLOSE_TIME;
        overview.arrange(&alone(&pages()), back);
        assert_eq!(place(&overview, 3, back + MOVE_TIME), before);

        let mut pages = pages();
        let first = place(&overview, 0, back);
        pages.pop();
        overview.arrange(&alone(&pages), back);
        assert_eq!(place(&overview, 0, back), first);
        assert_ne!(place(&overview, 0, back + MOVE_TIME), first);
        overview.arrange(&alone(&[]), back);
        assert!(!overview.is_showing());
    }

    #[test]
    fn small_swipes_do_nothing() {
        let mut overview = open();
        let before = place(&overview, 0, LATER);
        overview.press(MOUSE, centre(before), LATER);
        overview.drag(MOUSE, centre(before) - Point::from((0.0, 20.0)), LATER);
        assert_eq!(overview.release(MOUSE, LATER), Some(Outcome::Nothing));
        assert_eq!(place(&overview, 0, LATER + MOVE_TIME), before);
    }

    /// The pages in this order.
    fn ordered(order: [usize; 3]) -> Vec<Vec<(u32, Rect)>> {
        order.map(|index| pages()[index].clone()).into()
    }

    #[test]
    fn dragging_a_window_moves_its_screenful() {
        let mut overview = open();
        overview.arrange(&alone(&pages()), LATER);
        let home = |item| place(&open(), item, LATER);
        let at = centre(home(2));
        overview.press(MOUSE, at, LATER);
        overview.drag(MOUSE, at - Point::from((20.0, 0.0)), LATER);
        // Both windows of the screenful come along, over the others.
        let held: Vec<_> = overview.placed(LATER)[..2]
            .iter()
            .map(|s| *s.item)
            .collect();
        assert_eq!(held, [1, 2]);
        let x = place(&overview, 1, LATER).loc.x;
        assert!((x - (home(1).loc.x - 20.0)).abs() < 1e-6);
        assert!(overview.is_moving());

        // The others make room before it is let go.
        overview.drag(MOUSE, centre(home(0)), LATER);
        overview.arrange(&alone(&pages()), LATER);
        let settled = LATER + MOVE_TIME;
        overview.arrange(&alone(&pages()), settled);
        assert!(!overview.is_moving());
        let second = place(&overview, 0, settled);
        assert!(second.loc.x > home(0).loc.x + home(0).size.w);
        assert!(place(&overview, 1, settled).size.w > home(1).size.w);
        // In between nothing changes.
        overview.drag(MOUSE, (1.0, 41.0).into(), settled);
        assert_eq!(
            overview.release(MOUSE, settled),
            Some(Outcome::Move(2, 0, 0))
        );

        // It goes on from the finger, and the others are in place already.
        let new = ordered([1, 0, 2]);
        overview.arrange(&alone(&new), settled);
        assert_eq!(place(&overview, 0, settled), second);
        assert!(place(&overview, 1, settled).loc.x < 0.0);
        let end = settled + MOVE_TIME;
        overview.arrange(&alone(&new), end);
        assert_eq!(place(&overview, 1, end).loc, home(0).loc);
    }

    #[test]
    fn holding_a_window_lets_it_move_up() {
        let mut overview = open();
        overview.arrange(&alone(&pages()), LATER);
        let (top, bottom) = (place(&overview, 0, LATER), place(&overview, 3, LATER));
        overview.press(MOUSE, centre(bottom), LATER);
        overview.hold(MOUSE, LATER + HOLD_TIME / 2);
        assert_eq!(overview.placed(LATER)[0].place, bottom);
        assert!(!overview.is_moving());

        let held = LATER + HOLD_TIME;
        overview.hold(MOUSE, held);
        assert!(overview.is_moving());
        assert!(place(&overview, 3, held + MOVE_TIME).size.w > bottom.size.w);
        overview.drag(MOUSE, centre(top), held);
        assert_eq!(overview.release(MOUSE, held), Some(Outcome::Move(3, 0, 0)));

        // Held and let go without moving, it stays, and is not picked.
        let mut overview = open();
        overview.arrange(&alone(&pages()), LATER);
        overview.press(MOUSE, centre(bottom), LATER);
        overview.hold(MOUSE, held);
        assert_eq!(overview.release(MOUSE, held), Some(Outcome::Move(3, 0, 2)));
    }

    #[test]
    fn a_window_that_was_picked_up_goes_back_if_something_else_happens() {
        let mut overview = open();
        overview.arrange(&alone(&pages()), LATER);
        let home = place(&overview, 0, LATER);
        overview.press(MOUSE, centre(home), LATER);
        overview.drag(MOUSE, centre(place(&overview, 3, LATER)), LATER);
        overview.arrange(&alone(&pages()), LATER);
        overview.cancel(MOUSE, LATER);
        overview.arrange(&alone(&pages()), LATER);
        overview.arrange(&alone(&pages()), LATER + MOVE_TIME);
        assert_eq!(place(&overview, 0, LATER + MOVE_TIME), home);

        // The window closes while it is held.
        overview.press(MOUSE, centre(home), LATER + MOVE_TIME);
        overview.drag(
            MOUSE,
            centre(home) + Point::from((50.0, 0.0)),
            LATER + MOVE_TIME,
        );
        overview.arrange(&alone(&pages()[1..]), LATER + MOVE_TIME);
        assert_eq!(overview.release(MOUSE, LATER + MOVE_TIME), None);
    }

    /// The same with another screen on the right, which has windows 10 and up.
    fn beside(own: &[Vec<(u32, Rect)>], other: u32) -> [Group<u32>; 2] {
        let (left, zones) = divide(area(), &[Side::Right]);
        let size = Size::from((2000.0, 1000.0));
        let page = |n| vec![(10 + n, Rectangle::from_size(size))];
        [
            Group {
                area: left,
                ..alone(own)[0].clone()
            },
            Group {
                monitor: 1,
                pages: (0..other).map(page).collect(),
                size,
                area: zones[0],
                header: 20.0,
            },
        ]
    }

    #[test]
    fn other_screens_get_a_part_at_their_side() {
        for sides in [
            vec![Side::Right],
            vec![Side::Left, Side::Right],
            vec![Side::Above, Side::Above, Side::Below],
        ] {
            let (rest, zones) = divide(area(), &sides);
            assert_eq!(zones.len(), sides.len());
            for (index, zone) in zones.iter().enumerate() {
                assert!(area().contains_rect(*zone) && !zone.overlaps(rest));
                assert!(zones[..index].iter().all(|other| !other.overlaps(*zone)));
            }
        }
        let mut overview = open();
        let groups = beside(&pages(), 2);
        overview.arrange(&groups, LATER);
        let end = LATER + MOVE_TIME;
        overview.arrange(&groups, end);
        for (item, group) in [(0, 0), (3, 0), (10, 1), (11, 1)] {
            assert!(groups[group]
                .area
                .contains_rect(place(&overview, item, end)));
        }
        let shown = overview.placed(end);
        let other = shown.iter().find(|s| *s.item == 10).unwrap();
        assert!((other.zoom - other.place.size.w / 2000.0).abs() < 1e-9);

        // Those of the other screen fade when it closes, and do not hold that up.
        overview.leave(strip(), end);
        overview.arrange(&groups, end + MOVE_TIME / 2);
        let shown = overview.placed(end + MOVE_TIME / 2);
        assert!(shown.iter().find(|s| *s.item == 10).unwrap().alpha < 1.0);
        overview.arrange(&groups, end + MOVE_TIME);
        assert!(!overview.is_showing());
    }

    #[test]
    fn windows_can_be_dragged_to_another_screen_and_back() {
        let mut overview = open();
        let groups = beside(&pages(), 0);
        overview.arrange(&groups, LATER);
        let now = LATER + MOVE_TIME;
        let zone = groups[1].area;
        let start = centre(place(&overview, 0, now));
        overview.press(MOUSE, start, now);
        overview.drag(MOUSE, centre(zone), now);
        assert_eq!(overview.zones().collect::<Vec<_>>(), [(1, zone, true)]);
        // Back again, it goes where it was.
        overview.arrange(&groups, now);
        overview.drag(MOUSE, (1.0, 41.0).into(), now);
        assert_eq!(overview.zones().collect::<Vec<_>>(), [(1, zone, false)]);
        overview.drag(MOUSE, centre(zone), now);
        let moved = Some(Outcome::Move(0, 1, 0));
        assert_eq!(overview.release(MOUSE, now), moved);

        // The only window on this screen went over, so there is just the part at the side.
        let groups = beside(&[], 1);
        overview.arrange(&groups, now);
        let later = now + MOVE_TIME;
        overview.arrange(&groups, later);
        assert!(overview.is_open());
        let over = place(&overview, 10, later);
        overview.press(MOUSE, centre(over), later);
        overview.drag(MOUSE, (300.0, 300.0).into(), later);
        let back = Some(Outcome::Move(10, 0, 0));
        assert_eq!(overview.release(MOUSE, later), back);
    }
}
