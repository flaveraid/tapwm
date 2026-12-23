//! The scrolling strip: windows laid out side by side, one screen each.
//!
//! This is plain arithmetic with no Wayland types, so it can be tested on its
//! own. Time is always passed in rather than read from a clock.

use std::time::Duration;

/// Fraction of the screen a swipe has to cover to move to the next window.
const COMMIT_FRACTION: f64 = 0.1;
/// How far ahead, in seconds, the release velocity is projected.
const PROJECTION: f64 = 0.25;
/// How much of the finger's movement is kept past either end of the strip.
const RUBBER_BAND: f64 = 0.3;
/// Stiffness of the settling animation. Higher settles faster.
const SPRING: f64 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Motion {
    Idle,
    /// Following the fingers. `origin` is the view position when they landed.
    Dragging {
        origin: f64,
    },
    /// Critically damped spring towards the focused window.
    Settling {
        /// Distance from the target at `start`.
        distance: f64,
        velocity: f64,
        start: Duration,
    },
}

/// Separators this far outside the screen still count as on it, because their
/// handle is wider than they are.
const HANDLE_ROOM: f64 = 10.0;

/// Narrowest a window can get next to another one, as a fraction of the screen.
const MIN_SHARE: f64 = 0.2;

/// One screenful: a single window, or two side by side.
#[derive(Debug)]
struct Page<T> {
    windows: Vec<T>,
    /// Which of the windows has focus.
    active: usize,
    /// How much of the width goes to the left one of two windows.
    share: f64,
}

impl<T> Page<T> {
    fn single(item: T) -> Self {
        Self {
            windows: vec![item],
            active: 0,
            share: 0.5,
        }
    }

    fn is_split(&self) -> bool {
        self.windows.len() == 2
    }
}

/// A window and where it goes on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed<'a, T> {
    pub item: &'a T,
    /// Left edge, relative to the screen.
    pub x: f64,
    pub width: i32,
}

/// Room made by a window in a pair is kept for its neighbour this long, for an
/// app that takes its time to grow.
const GROW_TIME: Duration = Duration::from_millis(400);

/// A window that is gone but still showing, until something takes its place.
#[derive(Debug)]
struct Closing<T> {
    item: T,
    /// Left edge on the strip, where 0 is the first page.
    x: f64,
    width: f64,
    /// The other window on its page, which has to grow, where that was, and
    /// when to stop waiting for it.
    neighbour: Option<(T, f64, Duration)>,
}

/// Pages in left-to-right order plus the current scroll position.
#[derive(Debug)]
pub struct Strip<T> {
    pages: Vec<Page<T>>,
    focus: usize,
    /// Scroll position in logical pixels. 0 shows the first page.
    view: f64,
    motion: Motion,
    width: f64,
    gap: f64,
    closing: Vec<Closing<T>>,
}

impl<T: PartialEq + Clone> Strip<T> {
    pub fn new(width: i32, gap: i32) -> Self {
        Self {
            pages: Vec::new(),
            focus: 0,
            view: 0.0,
            motion: Motion::Idle,
            width: width.into(),
            gap: gap.into(),
            closing: Vec::new(),
        }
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
        matches!(self.motion, Motion::Dragging { .. })
    }

    /// Whether the view is still moving on its own.
    pub fn is_settling(&self) -> bool {
        matches!(self.motion, Motion::Settling { .. })
    }

    /// Whether the next frame will differ even if nothing else happens.
    pub fn is_moving(&self) -> bool {
        self.is_settling() || self.growing().is_some()
    }

    /// Distance between the left edges of neighbouring pages.
    fn stride(&self) -> f64 {
        self.width + self.gap
    }

    fn target(&self) -> f64 {
        self.focus as f64 * self.stride()
    }

    /// Left edge of a page, relative to the screen.
    fn offset(&self, page: usize) -> f64 {
        page as f64 * self.stride() - self.view
    }

    /// Width of the left window on a split page.
    fn left_width(&self, page: &Page<T>) -> f64 {
        ((self.width - self.gap) * page.share).round().max(1.0)
    }

    /// Every window with its position and width.
    pub fn placed(&self) -> impl Iterator<Item = Placed<'_, T>> {
        self.pages
            .iter()
            .enumerate()
            .flat_map(move |(index, page)| {
                let x = self.offset(index);
                let left = self.left_width(page);
                page.windows.iter().enumerate().map(move |(side, item)| {
                    let (x, width) = match (page.is_split(), side) {
                        (false, _) => (x, self.width),
                        (true, 0) => (x, left),
                        (true, _) => (x + left + self.gap, self.width - self.gap - left),
                    };
                    Placed {
                        item,
                        x,
                        width: width.max(1.0) as i32,
                    }
                })
            })
    }

    /// The windows of every page, with their left edge and width on it.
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

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Which page has focus.
    pub fn focused_page(&self) -> usize {
        self.focus
    }

    /// Go to a page.
    pub fn focus_page(&mut self, page: usize, now: Duration) {
        if page < self.pages.len() {
            self.focus = page;
            self.follow_focus(now);
        }
    }

    /// Be where the animation is going.
    pub fn jump(&mut self) {
        self.motion = Motion::Idle;
        self.view = self.target();
        self.closing.clear();
    }

    /// Windows that are at least partly on screen.
    pub fn visible(&self) -> impl Iterator<Item = Placed<'_, T>> {
        self.placed()
            .filter(|p| p.x < self.width && p.x + f64::from(p.width) > 0.0)
    }

    /// Change the space between windows. Those on screen stay where they are.
    pub fn set_gap(&mut self, gap: i32) {
        self.closing.clear();
        let before = self.target();
        self.gap = gap.into();
        let moved = self.target() - before;
        self.view += moved;
        if let Motion::Dragging { origin } = &mut self.motion {
            *origin += moved;
        }
    }

    /// Left edges of the gaps on screen, between windows that share a page and
    /// between pages.
    pub fn gaps(&self) -> impl Iterator<Item = f64> + '_ {
        let last = self.pages.len().saturating_sub(1);
        self.pages
            .iter()
            .enumerate()
            .flat_map(move |(index, page)| {
                let x = self.offset(index);
                let inner = page.is_split().then(|| x + self.left_width(page));
                let outer = (index < last).then_some(x + self.width);
                inner.into_iter().chain(outer)
            })
            .filter(|x| *x > -self.gap && *x < self.width)
    }

    /// Closed windows that are still showing.
    pub fn closing(&self) -> impl Iterator<Item = Placed<'_, T>> {
        self.closing.iter().map(|closing| Placed {
            item: &closing.item,
            x: closing.x - self.view,
            width: closing.width.max(1.0) as i32,
        })
    }

    /// The window that has to grow into the room of a closed one, and its left
    /// edge until it has done so.
    pub fn growing(&self) -> Option<(&T, f64)> {
        let mut neighbours = self.closing.iter().filter_map(|c| c.neighbour.as_ref());
        let (item, x, _) = neighbours.next()?;
        Some((item, x - self.view))
    }

    /// The growing window has reached its new size.
    pub fn grown(&mut self) {
        self.closing.retain(|closing| closing.neighbour.is_none());
    }

    /// Centres of the separators between windows that share a page, for pages
    /// on screen.
    pub fn separators(&self) -> impl Iterator<Item = f64> + '_ {
        self.pages
            .iter()
            .enumerate()
            .filter(|(_, page)| page.is_split())
            .map(|(index, page)| self.offset(index) + self.left_width(page) + self.gap / 2.0)
            .filter(|x| *x > -HANDLE_ROOM && *x < self.width + HANDLE_ROOM)
    }

    /// Centre of the separator that can be dragged right now.
    pub fn separator(&self) -> Option<f64> {
        if self.motion != Motion::Idle {
            return None;
        }
        let page = self.pages.get(self.focus).filter(|page| page.is_split())?;
        Some(self.left_width(page) + self.gap / 2.0)
    }

    /// Move the centre of the focused page's separator to `x`.
    pub fn move_separator(&mut self, x: f64) {
        let share = (x - self.gap / 2.0) / (self.width - self.gap).max(1.0);
        if let Some(page) = self.pages.get_mut(self.focus) {
            page.share = share.clamp(MIN_SHARE, 1.0 - MIN_SHARE);
        }
    }

    pub fn resize(&mut self, width: i32) {
        if self.width == f64::from(width) {
            return;
        }
        self.width = width.into();
        self.closing.clear();
        self.motion = Motion::Idle;
        self.view = self.target();
    }

    /// Insert a window to the right of the focused page and move to it.
    pub fn insert(&mut self, item: T, now: Duration) {
        // It comes in where a closed one may be going out.
        self.closing.clear();
        if self.pages.is_empty() {
            self.pages.push(Page::single(item));
            return;
        }
        self.focus += 1;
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
        let start = index as f64 * self.stride();
        let left = self.left_width(&self.pages[index]);
        let right = start + left + self.gap;
        let page = &mut self.pages[index];
        let item = page.windows.remove(side);
        page.active = 0;
        page.share = 0.5;
        if let Some(other) = page.windows.first() {
            if index == self.focus {
                let (x, width, other_x) = match side {
                    0 => (start, left, right),
                    _ => (right, self.width - self.gap - left, start),
                };
                self.closing.push(Closing {
                    item,
                    x,
                    width,
                    neighbour: Some((other.clone(), other_x, now + GROW_TIME)),
                });
            }
            return true;
        }
        self.pages.remove(index);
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
            self.closing.push(Closing {
                item,
                x,
                width: self.width,
                neighbour: None,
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
            closing.x += distance;
        }
        if let Motion::Dragging { origin } = &mut self.motion {
            *origin += distance;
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
    pub fn toggle_split(&mut self) -> bool {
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

    /// Move focus by `step` windows, stopping at the ends.
    pub fn move_focus(&mut self, step: isize, now: Duration) {
        let Some(page) = self.pages.get(self.focus) else {
            return;
        };
        let before: usize = self.pages[..self.focus]
            .iter()
            .map(|page| page.windows.len())
            .sum();
        let wanted = (before + page.active)
            .saturating_add_signed(step)
            .min(self.items().count() - 1);
        let mut first = 0;
        for (index, page) in self.pages.iter_mut().enumerate() {
            if wanted < first + page.windows.len() {
                page.active = wanted - first;
                self.focus = index;
                break;
            }
            first += page.windows.len();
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
        let end = self.pages.len().saturating_sub(1) as f64 * self.stride();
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
        self.focus = self
            .focus
            .saturating_add_signed(step)
            .min(self.pages.len().saturating_sub(1));
        self.settle(-velocity, now);
    }

    /// Give up on a drag and return to the focused page.
    pub fn drag_cancel(&mut self, now: Duration) {
        if self.is_dragging() {
            self.settle(0.0, now);
        }
    }

    /// Advance the animation to `now`.
    pub fn tick(&mut self, now: Duration) {
        self.closing.retain(|closing| match closing.neighbour {
            Some((_, _, until)) => now < until,
            None => true,
        });
        let Motion::Settling {
            distance,
            velocity,
            start,
        } = self.motion
        else {
            return;
        };
        let t = now.saturating_sub(start).as_secs_f64();
        let decay = (-SPRING * t).exp();
        let b = velocity + SPRING * distance;
        let position = (distance + b * t) * decay;
        let speed = (velocity - SPRING * b * t) * decay;
        if position.abs() < 0.5 && speed.abs() < 10.0 {
            self.view = self.target();
            self.motion = Motion::Idle;
            self.closing.retain(|closing| closing.neighbour.is_some());
        } else {
            self.view = self.target() + position;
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

    fn strip(n: u32) -> Strip<u32> {
        let mut s = Strip::new(1000, 20);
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
        s.drag_begin();
        s.drag_to(-500.0);
        assert_eq!(s.offset(1), -150.0);
        s.drag_end(-4000.0, T0);
        settle(&mut s);
        assert_eq!(on_screen(&s), [(1, 0.0)]);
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
        let mut s: Strip<u32> = Strip::new(1000, 20);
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
        s.resize(600);
        assert_eq!(on_screen(&s), [(2, 0.0)]);
    }

    fn widths(s: &Strip<u32>) -> Vec<(u32, f64, i32)> {
        s.visible().map(|p| (*p.item, p.x, p.width)).collect()
    }

    #[test]
    fn splitting_pairs_with_the_right_neighbour_and_back() {
        let mut s = strip(3);
        s.move_focus(-2, T0);
        settle(&mut s);
        assert!(s.toggle_split());
        assert_eq!(widths(&s), [(0, 0.0, 490), (1, 510.0, 490)]);
        assert_eq!(s.focused(), Some(&0));
        assert_eq!(s.separator(), Some(500.0));
        s.focus_touched(&1);
        // The window with focus stays put and grows.
        assert!(s.toggle_split());
        assert_eq!(widths(&s), [(1, 0.0, 1000)]);
        assert_eq!(s.items().collect::<Vec<_>>(), [&0, &1, &2]);
    }

    #[test]
    fn splitting_the_last_window_uses_the_left_neighbour() {
        let mut s = strip(3);
        assert!(s.toggle_split());
        assert_eq!(widths(&s), [(1, 0.0, 490), (2, 510.0, 490)]);
        assert_eq!(s.focused(), Some(&2));
        // The next one takes a single window out of a pair.
        s.move_focus(-2, T0);
        settle(&mut s);
        assert!(s.toggle_split());
        assert_eq!(widths(&s), [(0, 0.0, 490), (1, 510.0, 490)]);
        assert_eq!(s.pages.len(), 2);
        assert!(!strip(1).toggle_split());
        assert!(!strip(0).toggle_split());
    }

    #[test]
    fn separator_moves_within_limits() {
        let mut s = strip(2);
        assert_eq!(s.separator(), None);
        s.move_separator(300.0);
        s.toggle_split();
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
        assert!(s.toggle_split());
        s.move_focus(-2, T0);
        settle(&mut s);
        assert_eq!(s.gaps().count(), 0);
        s.set_gap(2);
        assert_eq!(widths(&s), [(1, 0.0, 1000)]);
        s.toggle_split();
        assert_eq!(widths(&s), [(1, 0.0, 499), (2, 501.0, 499)]);
        assert_eq!(s.gaps().collect::<Vec<_>>(), [499.0]);
        // On the way to the next page, the one between the two comes into view.
        s.drag_begin();
        s.drag_to(-600.0);
        assert_eq!(s.gaps().collect::<Vec<_>>(), [400.0]);
    }

    fn closing(s: &Strip<u32>) -> Vec<(u32, f64)> {
        s.closing().map(|p| (*p.item, p.x)).collect()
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

    #[test]
    fn closed_half_stays_until_the_other_has_grown() {
        for closed in [0, 1] {
            let mut s = strip(2);
            s.toggle_split();
            s.remove(&closed, T0);
            let x = |item| if item == 0 { 0.0 } else { 510.0 };
            assert_eq!(closing(&s), [(closed, x(closed))]);
            let other = 1 - closed;
            assert_eq!(s.growing(), Some((&other, x(other))));
            assert!(s.is_moving());
            assert_eq!(widths(&s), [(other, 0.0, 1000)]);
            s.tick(T0 + GROW_TIME);
            assert!(!s.is_moving());
            assert_eq!(closing(&s), []);
        }
    }

    #[test]
    fn swipes_move_whole_pages_and_arrows_visit_each_window() {
        let mut s = strip(3);
        s.toggle_split();
        s.drag_begin();
        s.drag_to(500.0);
        s.drag_end(0.0, T0);
        settle(&mut s);
        assert_eq!(s.focused(), Some(&0));
        s.move_focus(1, T0);
        assert_eq!(s.focused(), Some(&1));
        s.move_focus(1, T0);
        assert_eq!(s.focused(), Some(&2));
        s.move_focus(1, T0);
        assert_eq!(s.focused(), Some(&2));
    }

    #[test]
    fn closing_one_of_two_gives_the_other_the_screen() {
        let mut s = strip(2);
        s.toggle_split();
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
