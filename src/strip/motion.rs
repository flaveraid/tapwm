//! How the strip moves sideways: drags, and the springs that bring it to rest.

use std::time::Duration;

use super::Strip;
use crate::animation::Curve;

/// Fraction of the screen a swipe has to cover to move to the next window.
const COMMIT_FRACTION: f64 = 0.1;
/// How far ahead, in seconds, the release velocity is projected.
const PROJECTION: f64 = 0.25;
/// How much of the finger's movement is kept past either end of the strip.
const RUBBER_BAND: f64 = 0.3;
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Motion {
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

impl<T: PartialEq + Clone> Strip<T> {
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

    /// Everything on the strip moved by this much under a finger.
    pub(super) fn shift_held(&mut self, distance: f64) {
        match &mut self.motion {
            Motion::Dragging { origin } => *origin += distance,
            Motion::Springing {
                held: Some(held), ..
            } => *held += distance,
            _ => {}
        }
    }

    /// Animate to the focused page, unless fingers are holding the strip. In
    /// that case the animation starts when they let go.
    pub(super) fn follow_focus(&mut self, now: Duration) {
        if !self.is_dragging() {
            self.settle(0.0, now);
        }
    }

    pub(super) fn settle(&mut self, velocity: f64, now: Duration) {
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

    /// Give up on a drag and return to the focused page.
    pub fn drag_cancel(&mut self, now: Duration) {
        if self.is_dragging() {
            self.settle(0.0, now);
        }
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
    pub(super) fn bounce(&mut self, passed: Duration) {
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

    /// Move the view towards the focused window.
    pub(super) fn slide(&mut self, now: Duration) {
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
