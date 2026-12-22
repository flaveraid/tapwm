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

/// Windows in left-to-right order plus the current scroll position.
#[derive(Debug)]
pub struct Strip<T> {
    items: Vec<T>,
    focus: usize,
    /// Scroll position in logical pixels. 0 shows the first window.
    view: f64,
    motion: Motion,
    width: f64,
    gap: f64,
}

impl<T: PartialEq> Strip<T> {
    pub fn new(width: i32, gap: i32) -> Self {
        Self {
            items: Vec::new(),
            focus: 0,
            view: 0.0,
            motion: Motion::Idle,
            width: width.into(),
            gap: gap.into(),
        }
    }

    pub fn items(&self) -> &[T] {
        &self.items
    }

    pub fn focused(&self) -> Option<&T> {
        self.items.get(self.focus)
    }

    pub fn focus_index(&self) -> usize {
        self.focus
    }

    pub fn is_dragging(&self) -> bool {
        matches!(self.motion, Motion::Dragging { .. })
    }

    /// Whether the view is still moving on its own.
    pub fn is_settling(&self) -> bool {
        matches!(self.motion, Motion::Settling { .. })
    }

    /// Distance between the left edges of neighbouring windows.
    fn stride(&self) -> f64 {
        self.width + self.gap
    }

    fn target(&self) -> f64 {
        self.focus as f64 * self.stride()
    }

    /// Left edge of the window at `index`, relative to the screen.
    pub fn offset(&self, index: usize) -> f64 {
        index as f64 * self.stride() - self.view
    }

    /// Windows that are at least partly on screen, with their left edges.
    pub fn visible(&self) -> impl Iterator<Item = (&T, f64)> {
        self.items
            .iter()
            .enumerate()
            .map(|(i, item)| (item, self.offset(i)))
            .filter(|(_, x)| *x < self.width && *x > -self.width)
    }

    pub fn resize(&mut self, width: i32) {
        self.width = width.into();
        self.motion = Motion::Idle;
        self.view = self.target();
    }

    /// Insert a window to the right of the focused one and move to it.
    pub fn insert(&mut self, item: T, now: Duration) {
        if self.items.is_empty() {
            self.items.push(item);
            return;
        }
        self.focus += 1;
        self.items.insert(self.focus, item);
        self.follow_focus(now);
    }

    /// Remove a window. If it had focus, focus moves to its left neighbour,
    /// which is normally the window that opened it.
    pub fn remove(&mut self, item: &T, now: Duration) -> bool {
        let Some(index) = self.items.iter().position(|i| i == item) else {
            return false;
        };
        self.items.remove(index);
        if index < self.focus {
            // Everything shifted left by one, so shift the view with it. The
            // user sees no movement.
            let stride = self.stride();
            self.focus -= 1;
            self.view -= stride;
            if let Motion::Dragging { origin } = &mut self.motion {
                *origin -= stride;
            }
        } else if index == self.focus && index > 0 {
            self.focus -= 1;
            self.follow_focus(now);
        }
        true
    }

    /// Move focus by `step` windows, stopping at the ends.
    pub fn move_focus(&mut self, step: isize, now: Duration) {
        self.focus = self.clamped(step);
        self.settle(0.0, now);
    }

    fn clamped(&self, step: isize) -> usize {
        self.focus
            .saturating_add_signed(step)
            .min(self.items.len().saturating_sub(1))
    }

    /// Animate to the focused window, unless fingers are holding the strip. In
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
        let end = self.items.len().saturating_sub(1) as f64 * self.stride();
        let wanted = origin - dx;
        let inside = wanted.clamp(0.0, end);
        self.view = inside + (wanted - inside) * RUBBER_BAND;
    }

    /// Let go of the strip. `velocity` is the finger speed in pixels per
    /// second, positive to the right. Moves by at most one window.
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
        self.focus = self.clamped(step);
        self.settle(-velocity, now);
    }

    /// Give up on a drag and return to the focused window.
    pub fn drag_cancel(&mut self, now: Duration) {
        if self.is_dragging() {
            self.settle(0.0, now);
        }
    }

    /// Advance the animation to `now`.
    pub fn tick(&mut self, now: Duration) {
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
        s.visible().map(|(i, x)| (*i, x)).collect()
    }

    #[test]
    fn new_windows_open_right_of_focus_and_fill_the_screen() {
        let mut s = strip(3);
        assert_eq!(on_screen(&s), [(2, 0.0)]);
        s.move_focus(-2, T0);
        s.insert(9, T0);
        settle(&mut s);
        assert_eq!(s.items(), [0, 9, 1, 2]);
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
}
