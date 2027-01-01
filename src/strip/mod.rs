//! The scrolling strip: windows laid out side by side, one screen each. Two can share a
//! screen, side by side or one above the other.
//!
//! This is plain arithmetic with no Wayland types, so it can be tested on its
//! own. Time is always passed in rather than read from a clock.

mod motion;
mod rearrange;

use std::time::Duration;

use crate::animation::Timing;
use motion::Motion;
pub use rearrange::GROW_TIME;
use rearrange::{Closing, Rearranging};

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

/// How long the movements take.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Timings {
    pub slide: Timing,
    pub split: Timing,
    pub open: Timing,
    pub close: Timing,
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

    /// Whether the next frame will differ even if nothing else happens.
    pub fn is_moving(&self) -> bool {
        self.is_settling()
            || self.rearranging.is_some()
            || !self.closing.is_empty()
            || !self.opening.is_empty()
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

    fn find(&self, item: &T) -> Option<(usize, usize)> {
        self.pages.iter().enumerate().find_map(|(index, page)| {
            let side = page.windows.iter().position(|w| w == item)?;
            Some((index, side))
        })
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
}

#[cfg(test)]
mod tests;
