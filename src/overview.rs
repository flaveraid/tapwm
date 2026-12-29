//! The overview: every open window at once, to pick one, close some or rearrange them.
//!
//! Like the strip, this is plain arithmetic that does not know about Wayland. It works
//! out where each window goes and how it gets there. Time is always passed in.
//!
//! It is the strip from further away: one row that slides sideways. With several screens, it
//! shows on one of them. The windows of the others are in a part of their own at the side, so
//! that windows can be dragged there and back.

use std::time::Duration;

use smithay::utils::{Logical, Point, Rectangle, Size};
use tap_gesture::{Axis, VelocityTracker};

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
/// Largest size of a screenful from another screen, for when there are few.
const MAX_ZOOM: f64 = 0.6;
/// Size of a screenful in the row. Those next to the one in the middle show in part.
const ROW_ZOOM: f64 = 0.58;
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
/// Minimum elapsed window when computing overview row release speed.
const MIN_VELOCITY_DT: Duration = Duration::from_millis(8);
/// The speed at the end is measured over this time.
#[cfg(test)]
const TRAIL: Duration = tap_gesture::VELOCITY_WINDOW;
/// How much the row follows a finger beyond its ends.
const RESISTANCE: f64 = 0.35;
/// A window that is held this close to a side moves the row, at this speed in pages per second.
const EDGE: f64 = 48.0;
const EDGE_SPEED: f64 = 1.6;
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
    /// Room below each screenful, for what is there to read or tap.
    pub footer: f64,
    /// The screenful that shows outside the overview.
    pub current: usize,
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
    /// Where it is now.
    last: Point<f64, Logical>,
    /// It moves the row, which was here before.
    slides: Option<f64>,
    /// Recent positions with their times.
    trail: VelocityTracker,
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

    /// How fast a window that is held at a side moves the row.
    fn edge_speed(&self) -> f64 {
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
        let mut view = self.view;
        let steps = (passed / STEP).ceil();
        for _ in 0..steps as usize {
            let step = passed / steps;
            glide.velocity += ((glide.to - view) * STIFFNESS - glide.velocity * DAMPING) * step;
            view += glide.velocity * step;
        }
        let is_there = self.timing.is_instant()
            || (glide.to - view).abs() < 0.001 && glide.velocity.abs() < 0.01;
        self.glide = (!is_there).then_some(glide);
        self.set_view(if is_there { glide.to } else { view });
    }

    /// Where the screenful goes that is being moved.
    fn aim(&mut self) {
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

/// Places in one row with the shape of a `screen`, for `count` screenfuls, where number `view`
/// is in the middle. Also returns how far it is from one to the next.
fn row(
    count: usize,
    area: Rect,
    screen: Size<f64, Logical>,
    footer: f64,
    view: f64,
) -> (Vec<Rect>, f64) {
    let Size { w, h, .. } = area.size;
    let margin = w * MARGIN;
    let below = margin.max(footer);
    let across = w * ROW_ZOOM / screen.w;
    let down = (h - margin - below) / screen.h;
    let size = screen.upscale(across.min(down).clamp(0.01, ROW_ZOOM));
    let pitch = size.w + margin;
    // It looks centred if what is below it counts, but only beyond the usual margin.
    let top = (h - size.h - (below - margin)) / 2.0;
    let place = |index: usize| {
        let left = (w - size.w) / 2.0 + (index as f64 - view) * pitch;
        Rectangle::new(area.loc + Point::from((left, top)), size)
    };
    ((0..count).map(place).collect(), pitch)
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
            footer: 0.0,
            current: 0,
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
    fn windows_move_from_the_strip_to_the_row_and_back() {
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
            assert_eq!(picked, Some(Outcome::Leave(item)));
        }
        let mut overview = open();
        let beside = Point::from((1.0, 41.0));
        overview.press(MOUSE, beside, LATER);
        let picked = overview.release(MOUSE, LATER);
        assert_eq!(picked, Some(Outcome::Beside(beside)));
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
        pages.remove(0);
        overview.arrange(&alone(&pages), back);
        assert_ne!(place(&overview, 1, back + MOVE_TIME), first);
        assert_eq!(place(&overview, 1, back + MOVE_TIME).loc, first.loc);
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

    /// Frames until nothing moves. Returns the time then, and how far the row went.
    fn rest(
        overview: &mut Overview<u32>,
        groups: &[Group<u32>],
        from: Duration,
    ) -> (Duration, f64) {
        let (mut now, mut farthest) = (from, overview.view);
        loop {
            now += Duration::from_millis(16);
            overview.arrange(groups, now);
            farthest = farthest.max(overview.view);
            if !overview.is_moving() {
                return (now, farthest);
            }
            assert!(now < from + Duration::from_secs(5), "it never rests");
        }
    }

    /// Slide the row by so much in a tenth of a second.
    fn slide(overview: &mut Overview<u32>, by: f64, now: Duration) -> Duration {
        let from = Point::from((500.0, 300.0));
        overview.press(MOUSE, from, now);
        let mut then = now;
        for step in 1..=10 {
            then = now + Duration::from_millis(10 * step);
            let way = by * step as f64 / 10.0;
            overview.drag(MOUSE, from + Point::from((way, 0.0)), then);
        }
        then
    }

    #[test]
    fn the_row_shows_the_current_screenful_and_parts_of_its_neighbours() {
        let mut overview = open();
        let (now, _) = rest(&mut overview, &alone(&pages()), T0);
        assert_eq!(centre(place(&overview, 0, now)).x, 500.0);
        let next = place(&overview, 1, now);
        assert!(next.loc.x < 1000.0 && next.loc.x + next.size.w > 1000.0);
        assert_eq!(overview.position(), None);

        // The focus went on, by a key for example.
        let mut groups = alone(&pages());
        groups[0].current = 2;
        let (now, _) = rest(&mut overview, &groups, now);
        assert_eq!(centre(place(&overview, 3, now)).x, 500.0);
        assert_eq!(overview.chosen(), None);
    }

    #[test]
    fn a_finger_slides_the_row_and_it_snaps() {
        let mut overview = open();
        let (now, _) = rest(&mut overview, &alone(&pages()), T0);
        let before = place(&overview, 0, now);
        let then = slide(&mut overview, -60.0, now);
        assert_eq!(place(&overview, 0, then).loc.x, before.loc.x - 60.0);
        // A short flick is enough for the next one. It goes a little too far and back.
        assert_eq!(overview.release(MOUSE, then), Some(Outcome::Nothing));
        let (now, farthest) = rest(&mut overview, &alone(&pages()), then);
        assert_eq!(overview.view, 1.0);
        assert!((1.002..1.06).contains(&farthest), "{farthest}");
        assert_eq!(overview.chosen(), Some(&1));

        // After a pause at the end, it goes to the nearest.
        let then = slide(&mut overview, 60.0, now) + TRAIL * 2;
        overview.release(MOUSE, then);
        let (now, _) = rest(&mut overview, &alone(&pages()), then);
        assert_eq!(overview.view, 1.0);

        // The ends resist.
        let then = slide(&mut overview, -5000.0, now);
        assert!(overview.view > 2.0 && overview.view < 5.0);
        overview.release(MOUSE, then);
        let (now, _) = rest(&mut overview, &alone(&pages()), then);
        assert_eq!(overview.view, 2.0);

        // A press on a row that moves stops it, and picks nothing.
        overview.step(-2.0);
        overview.arrange(&alone(&pages()), now + Duration::from_millis(30));
        let at = overview.view;
        overview.press(
            MOUSE,
            (500.0, 300.0).into(),
            now + Duration::from_millis(30),
        );
        overview.arrange(&alone(&pages()), now + Duration::from_millis(60));
        assert_eq!(overview.view, at);
        let up = overview.release(MOUSE, now + Duration::from_millis(300));
        assert_eq!(up, Some(Outcome::Nothing));
    }

    #[test]
    fn a_swipe_can_pass_many_screenfuls() {
        let mut overview = open();
        let (now, _) = rest(&mut overview, &alone(&pages()), T0);
        overview.swipe_begin();
        overview.swipe_to(-1.6);
        assert_eq!(overview.view, 1.6);
        overview.swipe_end(0.0);
        assert!(!overview.is_swiped());
        let (now, _) = rest(&mut overview, &alone(&pages()), now);
        assert_eq!(overview.view, 2.0);

        // A quick one goes on by itself.
        overview.swipe_begin();
        overview.swipe_to(0.4);
        overview.swipe_end(8.0);
        let (now, _) = rest(&mut overview, &alone(&pages()), now);
        assert_eq!(overview.view, 0.0);

        // The ends hold the fingers back for as long as they are there.
        overview.swipe_begin();
        overview.swipe_to(-4.0);
        let pulled = overview.view;
        assert!(pulled > 2.0 && pulled < 4.0);
        overview.arrange(&alone(&pages()), now + Duration::from_millis(16));
        assert_eq!(overview.view, pulled);
        overview.swipe_end(0.0);
        rest(&mut overview, &alone(&pages()), now);
        assert_eq!(overview.view, 2.0);

        // Leaving it ends the swipe.
        overview.swipe_begin();
        overview.leave(strip(), now);
        assert!(!overview.is_swiped());
    }

    #[test]
    fn a_window_that_is_held_moves_with_its_screenful() {
        let mut overview = open();
        let mut groups = alone(&pages());
        groups[0].current = 1;
        let (now, _) = rest(&mut overview, &groups, T0);
        let (now, _) = rest(&mut overview, &groups, now);
        let (first, second) = (place(&overview, 1, now), place(&overview, 2, now));
        let at = centre(second);
        overview.press(MOUSE, at, now);
        overview.hold(MOUSE, now + HOLD_TIME / 2);
        assert_eq!(place(&overview, 2, now), second);
        let now = now + HOLD_TIME;
        overview.hold(MOUSE, now);
        overview.drag(MOUSE, at - Point::from((20.0, 30.0)), now);
        // Both windows of the screenful come along, over the others.
        let held: Vec<_> = overview.placed(now)[..2].iter().map(|s| *s.item).collect();
        assert_eq!(held, [1, 2]);
        let corner = place(&overview, 1, now).loc - first.loc;
        assert!((corner.x + 20.0).abs() < 1e-6 && (corner.y + 30.0).abs() < 1e-6);
        assert!(overview.is_moving());

        // The others make room before it is let go.
        let to = Point::from((100.0, 300.0));
        overview.drag(MOUSE, to, now);
        let (now, _) = rest(&mut overview, &groups, now);
        assert_eq!(centre(place(&overview, 0, now)).x, 500.0);
        assert_eq!(overview.release(MOUSE, now), Some(Outcome::Move(2, 0, 0)));
        let mut new = alone(&ordered([1, 0, 2]));
        overview.arrange(&new, now);
        let (now, _) = rest(&mut overview, &new, now);
        // The row stays where it is.
        assert_eq!(centre(place(&overview, 0, now)).x, 500.0);
        assert!(place(&overview, 2, now).loc.x < 500.0);

        // At the side, the row moves along.
        new[0].current = 0;
        overview.press(MOUSE, centre(place(&overview, 0, now)), now);
        let now = now + HOLD_TIME;
        overview.hold(MOUSE, now);
        overview.drag(MOUSE, (990.0, 300.0).into(), now);
        let (now, _) = rest(&mut overview, &new, now);
        assert_eq!(overview.view, 2.0);
        assert_eq!(overview.release(MOUSE, now), Some(Outcome::Move(0, 0, 2)));
    }

    #[test]
    fn a_window_that_was_picked_up_goes_back_if_something_else_happens() {
        let mut overview = open();
        let groups = alone(&pages());
        let (now, _) = rest(&mut overview, &groups, T0);
        let home = place(&overview, 0, now);
        // Down picks it up at once.
        let pick_up = |overview: &mut Overview<u32>, now| {
            overview.press(MOUSE, centre(home), now);
            overview.drag(MOUSE, centre(home) + Point::from((0.0, 50.0)), now);
            overview.drag(MOUSE, (900.0, 300.0).into(), now);
            overview.arrange(&groups, now);
        };
        pick_up(&mut overview, now);
        overview.cancel(MOUSE, now);
        let (now, _) = rest(&mut overview, &groups, now);
        assert_eq!(place(&overview, 0, now), home);

        // The window closes while it is held.
        pick_up(&mut overview, now);
        overview.arrange(&alone(&pages()[1..]), now);
        assert_eq!(overview.release(MOUSE, now), None);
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
                footer: 0.0,
                current: 0,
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
        for (item, group) in [(0, 0), (10, 1), (11, 1)] {
            assert!(groups[group]
                .area
                .contains_rect(place(&overview, item, end)));
        }
        let shown = overview.placed(end);
        // What reaches over to the other part does not show there.
        let next = shown.iter().find(|s| *s.item == 1).unwrap();
        assert_eq!(next.clip, Some(groups[0].area));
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
        overview.hold(MOUSE, now + HOLD_TIME);
        let now = now + HOLD_TIME;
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
        overview.hold(MOUSE, later + HOLD_TIME);
        overview.drag(MOUSE, (300.0, 300.0).into(), later);
        let back = Some(Outcome::Move(10, 0, 0));
        assert_eq!(overview.release(MOUSE, later), back);
    }
}
