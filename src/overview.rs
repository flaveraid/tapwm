//! The overview: every open window at once, to pick one, close some or rearrange them.
//!
//! Like the strip, this is plain arithmetic that does not know about Wayland. It works
//! out where each window goes and how it gets there. Time is always passed in.

use std::time::Duration;

use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::{animation::Timing, input::Holder};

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
    page: usize,
}

impl<T> Cell<T> {
    fn at(&self, timing: Timing, now: Duration) -> Rect {
        let done = timing.progress(self.start, now);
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

    fn send_to(&mut self, to: Rect, timing: Timing, now: Duration) {
        if self.to != to {
            self.from = self.at(timing, now);
            self.to = to;
            self.start = now;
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
    /// Where it goes among the screenfuls.
    to: usize,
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
            to: page,
        });
    }

    /// Where a window that is held shows, if this is one.
    fn place(&self, cell: &Cell<T>, timing: Timing, now: Duration) -> Option<Rect> {
        if let Some(lifted) = &self.lifted {
            let cell = lifted.cells.iter().find(|held| held.item == cell.item)?;
            let place = cell.at(timing, now);
            // It grows around the finger.
            let zoom = 1.0 + LIFT_ZOOM * timing.progress(lifted.since, now);
            let corner = self.began + (place.loc - self.began).upscale(zoom) + lifted.by;
            return Some(Rectangle::new(corner, place.size.upscale(zoom)));
        }
        if self.item.as_ref() != Some(&cell.item) {
            return None;
        }
        let mut place = cell.at(timing, now);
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
    Close(T),
    /// Make the screenful with this window the one at this position.
    Move(T, usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Closed,
    Open {
        since: Duration,
    },
    /// The windows are on their way back to the strip.
    Leaving {
        since: Duration,
    },
}

#[derive(Debug)]
pub struct Overview<T> {
    phase: Phase,
    cells: Vec<Cell<T>>,
    /// The places for screenfuls.
    places: Vec<Rect>,
    press: Option<Press<T>>,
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
            && (self.shade(self.now) < 1.0
                || self
                    .lifting()
                    .is_some_and(|l| !self.timing.is_over(l.since, self.now))
                || self.cells.iter().any(|cell| {
                    !self.timing.is_over(cell.start, self.now) || cell.dismissed.is_some()
                }))
    }

    fn lifting(&self) -> Option<&Lifted<T>> {
        self.press.as_ref()?.lifted.as_ref()
    }

    /// How dark to make the wallpaper, from 0 to 1.
    pub fn shade(&self, now: Duration) -> f64 {
        let part = |since| self.timing.progress(since, now);
        match self.phase {
            Phase::Closed => 0.0,
            Phase::Open { since } => part(since),
            Phase::Leaving { since } => 1.0 - part(since),
        }
    }

    /// Open it. `windows` are the places on the strip that they start from.
    pub fn open(&mut self, windows: impl Iterator<Item = (T, Rect)>, now: Duration) {
        // It may still be closing, so start from there.
        let before = std::mem::take(&mut self.cells);
        let timing = self.timing;
        self.cells = windows
            .map(|(item, slot)| {
                let from = before.iter().find(|cell| cell.item == item);
                let from = from.map_or(slot, |cell| cell.at(timing, now));
                Cell {
                    item,
                    from,
                    to: from,
                    start: now,
                    dismissed: None,
                    page: 0,
                }
            })
            .collect();
        self.phase = if self.cells.is_empty() {
            Phase::Closed
        } else {
            Phase::Open { since: now }
        };
        self.press = None;
    }

    /// Let the windows go back to these places on the strip.
    pub fn leave(&mut self, windows: impl Iterator<Item = (T, Rect)>, now: Duration) {
        if !self.is_open() {
            return;
        }
        self.phase = Phase::Leaving { since: now };
        self.press = None;
        self.follow(windows, now);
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

    /// While it is open, bring it up to date with the strip. `pages` has the windows of
    /// each screenful, with their places in it.
    pub fn arrange(&mut self, pages: &[Vec<(T, Rect)>], area: Rect, now: Duration) {
        self.now = now;
        if let Phase::Leaving { since } = self.phase {
            let same = pages.iter().flatten().count() == self.cells.len();
            if !same || self.timing.is_over(since, now) {
                self.end();
            }
        }
        if !self.is_open() {
            return;
        }
        if pages.is_empty() {
            self.end();
            return;
        }
        for cell in &mut self.cells {
            if cell.dismissed.is_some_and(|at| now >= at + CLOSE_TIME) {
                cell.dismissed = None;
            }
        }
        self.places = grid(pages.len(), area, self.footer);
        let mut order: Vec<_> = pages.iter().collect();
        if let Some(Press {
            item: Some(item),
            lifted: Some(lifted),
            ..
        }) = &self.press
        {
            // The others make room already.
            let from = pages
                .iter()
                .position(|page| page.iter().any(|(i, _)| i == item));
            if let Some(from) = from {
                let page = order.remove(from);
                order.insert(lifted.to.min(order.len()), page);
            }
        }
        let numbers: Vec<_> = order
            .iter()
            .enumerate()
            .flat_map(|(number, page)| page.iter().map(move |_| number))
            .collect();
        let places = std::mem::take(&mut self.places);
        let windows = order.iter().zip(&places).flat_map(|(page, place)| {
            let zoom = place.size.w / area.size.w;
            page.iter().map(move |(item, slot)| {
                let place =
                    Rectangle::new(place.loc + slot.loc.upscale(zoom), slot.size.upscale(zoom));
                (item.clone(), place)
            })
        });
        self.follow(windows, now);
        self.places = places;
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

    fn follow(&mut self, windows: impl Iterator<Item = (T, Rect)>, now: Duration) {
        let mut before = std::mem::take(&mut self.cells);
        for (item, to) in windows {
            let known = before.iter().position(|cell| cell.item == item);
            let mut cell = match known {
                Some(index) => before.swap_remove(index),
                None => Cell {
                    item,
                    from: to,
                    to,
                    start: now,
                    dismissed: None,
                    page: 0,
                },
            };
            if cell.dismissed.is_none() {
                cell.send_to(to, self.timing, now);
            }
            self.cells.push(cell);
        }
    }

    /// Every window and where it is now, topmost first.
    pub fn placed(&self, now: Duration) -> Vec<(&T, Rect)> {
        let mut placed: Vec<_> = self
            .cells
            .iter()
            .map(|cell| {
                let held = self.press.as_ref();
                let held = held.and_then(|press| press.place(cell, self.timing, now));
                let place = held.unwrap_or_else(|| cell.at(self.timing, now));
                (held.is_none(), &cell.item, place)
            })
            .collect();
        // Those that are moved go over the others.
        placed.sort_by_key(|(resting, ..)| *resting);
        let placed = placed.into_iter();
        placed.map(|(_, item, place)| (item, place)).collect()
    }

    /// How wide a window is once it has got to its place.
    pub fn final_width(&self, item: &T) -> Option<f64> {
        let cell = self.cells.iter().find(|cell| cell.item == *item)?;
        Some(cell.to.size.w)
    }

    fn item_at(&self, point: Point<f64, Logical>, now: Duration) -> Option<T> {
        self.placed(now)
            .into_iter()
            .find(|(_, place)| place.contains(point))
            .map(|(item, _)| item.clone())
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
            if let Some(over) = self.places.iter().position(|p| p.contains(point)) {
                lifted.to = over;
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
            return Some(Outcome::Leave(press.item));
        }
        let height = self.let_go(&press, now);
        match press.item {
            Some(item) if press.lifted.is_some() => {
                let to = press.lifted.map_or(0, |lifted| lifted.to);
                Some(Outcome::Move(item, to))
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
        let timing = self.timing;
        let mut height = 0.0;
        for cell in &mut self.cells {
            if let Some(place) = press.place(cell, timing, now) {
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
        let timing = self.timing;
        if let Some(cell) = self.cells.iter_mut().find(|cell| cell.item == *item) {
            let mut away = cell.to;
            away.loc.y = -away.size.h - 1.0;
            cell.send_to(away, timing, now);
            cell.dismissed = Some(now);
        }
    }
}

impl<T: PartialEq + Clone> Default for Overview<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// Rows of places with the shape of `area`, as large as fits, for `count` screenfuls. Each has
/// at least `footer` of room below it.
fn grid(count: usize, area: Rect, footer: f64) -> Vec<Rect> {
    let Size { w, h, .. } = area.size;
    let margin = w * MARGIN;
    let below = margin.max(footer);
    let fit = |columns: usize| {
        let rows = count.div_ceil(columns);
        let (columns, rows) = (columns as f64, rows as f64);
        let across = (w - margin * (columns + 1.0)) / columns / w;
        let down = (h - margin - below * rows) / rows / h;
        across.min(down).clamp(0.01, MAX_ZOOM)
    };
    let columns = (1..=count)
        // With equal sizes, prefer a wide row.
        .max_by(|a, b| fit(*a).total_cmp(&fit(*b)))
        .unwrap_or(1);
    let size = area.size.upscale(fit(columns));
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
        overview.arrange(&pages(), area(), T0);
        overview
    }

    fn place(overview: &Overview<u32>, item: u32, now: Duration) -> Rect {
        let placed = overview.placed(now);
        placed.iter().find(|(i, _)| **i == item).unwrap().1
    }

    fn centre(place: Rect) -> Point<f64, Logical> {
        place.loc + place.size.downscale(2.0).to_point()
    }

    #[test]
    fn grid_fits_the_screen_without_overlap() {
        for count in 1..30 {
            let places = grid(count, area(), 0.0);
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
        let places = grid(3, area(), 0.0);
        assert_eq!(centre(places[2]).x, 500.0);
        // There is room for names below each row.
        for count in 1..30 {
            let places = grid(count, area(), 60.0);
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
        overview.arrange(&pages(), area(), LATER);
        assert!(!overview.is_moving());
        let (left, right) = (place(&overview, 1, LATER), place(&overview, 2, LATER));
        assert_eq!(left.loc.y, right.loc.y);
        assert!(left.loc.x + left.size.w < right.loc.x);

        overview.leave(strip(), LATER);
        assert!(!overview.is_open() && overview.is_showing());
        assert_eq!(place(&overview, 1, LATER), left);
        overview.arrange(&pages(), area(), LATER + MOVE_TIME);
        assert!(!overview.is_showing());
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
        overview.arrange(&pages(), area(), gone);
        assert!(place(&overview, 3, gone).loc.y < -before.size.h);

        // The app did not close.
        let back = LATER + CLOSE_TIME;
        overview.arrange(&pages(), area(), back);
        assert_eq!(place(&overview, 3, back + MOVE_TIME), before);

        let mut pages = pages();
        let first = place(&overview, 0, back);
        pages.pop();
        overview.arrange(&pages, area(), back);
        assert_eq!(place(&overview, 0, back), first);
        assert_ne!(place(&overview, 0, back + MOVE_TIME), first);
        overview.arrange(&[], area(), back);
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
        overview.arrange(&pages(), area(), LATER);
        let home = |item| place(&open(), item, LATER);
        let at = centre(home(2));
        overview.press(MOUSE, at, LATER);
        overview.drag(MOUSE, at - Point::from((20.0, 0.0)), LATER);
        // Both windows of the screenful come along, over the others.
        let held: Vec<_> = overview.placed(LATER)[..2].iter().map(|p| *p.0).collect();
        assert_eq!(held, [1, 2]);
        let x = place(&overview, 1, LATER).loc.x;
        assert!((x - (home(1).loc.x - 20.0)).abs() < 1e-6);
        assert!(overview.is_moving());

        // The others make room before it is let go.
        overview.drag(MOUSE, centre(home(0)), LATER);
        overview.arrange(&pages(), area(), LATER);
        let settled = LATER + MOVE_TIME;
        overview.arrange(&pages(), area(), settled);
        assert!(!overview.is_moving());
        let second = place(&overview, 0, settled);
        assert!(second.loc.x > home(0).loc.x + home(0).size.w);
        assert!(place(&overview, 1, settled).size.w > home(1).size.w);
        // In between nothing changes.
        overview.drag(MOUSE, (1.0, 41.0).into(), settled);
        assert_eq!(overview.release(MOUSE, settled), Some(Outcome::Move(2, 0)));

        // It goes on from the finger, and the others are in place already.
        let new = ordered([1, 0, 2]);
        overview.arrange(&new, area(), settled);
        assert_eq!(place(&overview, 0, settled), second);
        assert!(place(&overview, 1, settled).loc.x < 0.0);
        let end = settled + MOVE_TIME;
        overview.arrange(&new, area(), end);
        assert_eq!(place(&overview, 1, end).loc, home(0).loc);
    }

    #[test]
    fn holding_a_window_lets_it_move_up() {
        let mut overview = open();
        overview.arrange(&pages(), area(), LATER);
        let (top, bottom) = (place(&overview, 0, LATER), place(&overview, 3, LATER));
        overview.press(MOUSE, centre(bottom), LATER);
        overview.hold(MOUSE, LATER + HOLD_TIME / 2);
        assert_eq!(overview.placed(LATER)[0], (&3, bottom));
        assert!(!overview.is_moving());

        let held = LATER + HOLD_TIME;
        overview.hold(MOUSE, held);
        assert!(overview.is_moving());
        assert!(place(&overview, 3, held + MOVE_TIME).size.w > bottom.size.w);
        overview.drag(MOUSE, centre(top), held);
        assert_eq!(overview.release(MOUSE, held), Some(Outcome::Move(3, 0)));

        // Held and let go without moving, it stays, and is not picked.
        let mut overview = open();
        overview.arrange(&pages(), area(), LATER);
        overview.press(MOUSE, centre(bottom), LATER);
        overview.hold(MOUSE, held);
        assert_eq!(overview.release(MOUSE, held), Some(Outcome::Move(3, 2)));
    }

    #[test]
    fn a_window_that_was_picked_up_goes_back_if_something_else_happens() {
        let mut overview = open();
        overview.arrange(&pages(), area(), LATER);
        let home = place(&overview, 0, LATER);
        overview.press(MOUSE, centre(home), LATER);
        overview.drag(MOUSE, centre(place(&overview, 3, LATER)), LATER);
        overview.arrange(&pages(), area(), LATER);
        overview.cancel(MOUSE, LATER);
        overview.arrange(&pages(), area(), LATER);
        overview.arrange(&pages(), area(), LATER + MOVE_TIME);
        assert_eq!(place(&overview, 0, LATER + MOVE_TIME), home);

        // The window closes while it is held.
        overview.press(MOUSE, centre(home), LATER + MOVE_TIME);
        overview.drag(
            MOUSE,
            centre(home) + Point::from((50.0, 0.0)),
            LATER + MOVE_TIME,
        );
        overview.arrange(&pages()[1..], area(), LATER + MOVE_TIME);
        assert_eq!(overview.release(MOUSE, LATER + MOVE_TIME), None);
    }
}
