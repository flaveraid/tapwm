//! Decides which touches belong to the compositor and which to the app.
//!
//! Touches go straight to the app until a third finger lands. From then until
//! every finger has lifted, the compositor owns them and the app sees nothing.
//! Forwarding first means ordinary taps and two-finger scrolling have no added
//! delay.

use std::{
    collections::{HashMap, VecDeque},
    hash::Hash,
    time::Duration,
};

/// Fingers needed for the compositor to take over.
const FINGERS: usize = 3;
/// Movement in logical pixels before a swipe counts as one.
const SLOP: f64 = 16.0;
/// Release velocity is measured over this much of the end of the swipe.
const VELOCITY_WINDOW: Duration = Duration::from_millis(80);

/// What to do with a touch event.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    /// Pass it to the app.
    Forward,
    /// Tell the app its touches are cancelled. The compositor has them now.
    TakeOver,
    /// Keep it from the app. Nothing else to do.
    Swallow,
    SwipeBegin,
    /// Horizontal movement since `SwipeBegin`, positive to the right.
    SwipeUpdate(f64),
    /// Fingers lifted, with this horizontal speed in pixels per second.
    SwipeEnd(f64),
    SwipeCancel,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Forwarding,
    /// Three fingers are down but have not moved enough to tell the direction.
    Undecided,
    /// `origin` is the average finger position when the swipe was recognised.
    Swiping {
        origin: f64,
    },
    /// The gesture is over. Waiting for the remaining fingers to lift.
    Draining,
}

#[derive(Debug, Clone, Copy)]
struct Finger {
    start: (f64, f64),
    current: (f64, f64),
}

/// Three-finger swipe recogniser. `S` identifies a finger.
#[derive(Debug)]
pub struct Recognizer<S> {
    fingers: HashMap<S, Finger>,
    phase: Phase,
    /// Recent average horizontal positions, for the release velocity.
    history: VecDeque<(Duration, f64)>,
}

impl<S: Copy + Eq + Hash> Default for Recognizer<S> {
    fn default() -> Self {
        Self {
            fingers: HashMap::new(),
            phase: Phase::Forwarding,
            history: VecDeque::new(),
        }
    }
}

impl<S: Copy + Eq + Hash> Recognizer<S> {
    pub fn down(&mut self, slot: S, pos: (f64, f64)) -> Action {
        self.fingers.insert(
            slot,
            Finger {
                start: pos,
                current: pos,
            },
        );
        match self.phase {
            Phase::Forwarding if self.fingers.len() < FINGERS => Action::Forward,
            Phase::Forwarding => {
                self.phase = Phase::Undecided;
                for finger in self.fingers.values_mut() {
                    finger.start = finger.current;
                }
                Action::TakeOver
            }
            // A fourth finger makes this some other gesture.
            Phase::Undecided => {
                self.phase = Phase::Draining;
                Action::Swallow
            }
            Phase::Swiping { .. } => {
                self.phase = Phase::Draining;
                Action::SwipeCancel
            }
            Phase::Draining => Action::Swallow,
        }
    }

    pub fn motion(&mut self, slot: S, pos: (f64, f64), time: Duration) -> Action {
        if let Some(finger) = self.fingers.get_mut(&slot) {
            finger.current = pos;
        }
        match self.phase {
            Phase::Forwarding => Action::Forward,
            Phase::Draining => Action::Swallow,
            Phase::Undecided => {
                let (dx, dy) = self.travel();
                if dx.abs().max(dy.abs()) < SLOP {
                    Action::Swallow
                } else if dx.abs() > dy.abs() {
                    // Measure from here so the strip does not jump by the slop.
                    self.phase = Phase::Swiping { origin: dx };
                    self.history.clear();
                    self.history.push_back((time, 0.0));
                    Action::SwipeBegin
                } else {
                    // Vertical swipes have no meaning yet.
                    self.phase = Phase::Draining;
                    Action::Swallow
                }
            }
            Phase::Swiping { origin } => {
                let dx = self.travel().0 - origin;
                self.history.push_back((time, dx));
                while self
                    .history
                    .front()
                    .is_some_and(|(t, _)| time.saturating_sub(*t) > VELOCITY_WINDOW)
                {
                    self.history.pop_front();
                }
                Action::SwipeUpdate(dx)
            }
        }
    }

    pub fn up(&mut self, slot: S, time: Duration) -> Action {
        let known = self.fingers.remove(&slot).is_some();
        let action = match self.phase {
            Phase::Forwarding if known => Action::Forward,
            Phase::Forwarding | Phase::Draining => Action::Swallow,
            Phase::Undecided => {
                self.phase = Phase::Draining;
                Action::Swallow
            }
            Phase::Swiping { .. } => {
                self.phase = Phase::Draining;
                Action::SwipeEnd(self.velocity(time))
            }
        };
        if self.fingers.is_empty() {
            self.phase = Phase::Forwarding;
        }
        action
    }

    /// Forget all fingers, for example when the touch device goes away.
    pub fn reset(&mut self) -> Action {
        let action = match self.phase {
            Phase::Forwarding => Action::Forward,
            Phase::Swiping { .. } => Action::SwipeCancel,
            Phase::Undecided | Phase::Draining => Action::Swallow,
        };
        *self = Self::default();
        action
    }

    /// Fingers currently on the screen and where they are.
    pub fn fingers(&self) -> impl Iterator<Item = (S, (f64, f64))> + '_ {
        self.fingers.iter().map(|(slot, f)| (*slot, f.current))
    }

    /// Average finger movement since the compositor took over.
    fn travel(&self) -> (f64, f64) {
        let n = self.fingers.len().max(1) as f64;
        let (x, y) = self.fingers.values().fold((0.0, 0.0), |(x, y), f| {
            (x + f.current.0 - f.start.0, y + f.current.1 - f.start.1)
        });
        (x / n, y / n)
    }

    fn velocity(&self, now: Duration) -> f64 {
        let recent = |(t, _): &&(Duration, f64)| now.saturating_sub(*t) <= VELOCITY_WINDOW;
        let first = self.history.iter().find(recent);
        match (first, self.history.back()) {
            (Some((t0, x0)), Some((t1, x1))) if t1 > t0 => (x1 - x0) / (*t1 - *t0).as_secs_f64(),
            // Held still before lifting.
            _ => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(t: u64) -> Duration {
        Duration::from_millis(t)
    }

    fn three_down() -> Recognizer<u32> {
        let mut r = Recognizer::default();
        assert_eq!(r.down(0, (100.0, 100.0)), Action::Forward);
        assert_eq!(r.down(1, (200.0, 100.0)), Action::Forward);
        assert_eq!(r.down(2, (300.0, 100.0)), Action::TakeOver);
        r
    }

    /// Move all three fingers by the same amount from where they landed.
    fn drag(r: &mut Recognizer<u32>, dx: f64, dy: f64, t: u64) -> Action {
        let mut last = Action::Swallow;
        for i in 0..3 {
            let x = 100.0 * f64::from(i + 1);
            last = r.motion(i, (x + dx, 100.0 + dy), ms(t));
        }
        last
    }

    #[test]
    fn one_and_two_fingers_belong_to_the_app() {
        let mut r = Recognizer::default();
        assert_eq!(r.down(0, (0.0, 0.0)), Action::Forward);
        assert_eq!(r.down(1, (50.0, 0.0)), Action::Forward);
        assert_eq!(r.motion(0, (400.0, 0.0), ms(5)), Action::Forward);
        assert_eq!(r.up(0, ms(9)), Action::Forward);
        assert_eq!(r.up(1, ms(9)), Action::Forward);
    }

    #[test]
    fn horizontal_swipe_tracks_without_a_jump() {
        let mut r = three_down();
        assert_eq!(r.motion(0, (105.0, 100.0), ms(1)), Action::Swallow);
        assert_eq!(drag(&mut r, 20.0, 0.0, 10), Action::SwipeBegin);
        assert_eq!(drag(&mut r, 120.0, 0.0, 20), Action::SwipeUpdate(100.0));
    }

    #[test]
    fn everything_stays_captured_until_all_fingers_lift() {
        let mut r = three_down();
        drag(&mut r, 40.0, 0.0, 10);
        assert!(matches!(r.up(0, ms(20)), Action::SwipeEnd(_)));
        assert_eq!(r.motion(1, (0.0, 0.0), ms(25)), Action::Swallow);
        assert_eq!(r.down(0, (9.0, 9.0)), Action::Swallow);
        for i in 0..3 {
            assert_eq!(r.up(i, ms(30)), Action::Swallow);
        }
        assert_eq!(r.down(0, (0.0, 0.0)), Action::Forward);
    }

    #[test]
    fn vertical_swipe_is_ignored() {
        let mut r = three_down();
        assert_eq!(drag(&mut r, 5.0, 60.0, 10), Action::Swallow);
        assert_eq!(drag(&mut r, 400.0, 60.0, 20), Action::Swallow);
    }

    #[test]
    fn fourth_finger_cancels() {
        let mut r = three_down();
        drag(&mut r, 40.0, 0.0, 10);
        assert_eq!(r.down(3, (400.0, 100.0)), Action::SwipeCancel);
        assert_eq!(drag(&mut r, 200.0, 0.0, 20), Action::Swallow);
    }

    #[test]
    fn release_velocity_reflects_the_end_of_the_swipe() {
        let mut r = three_down();
        for step in 1..=20 {
            drag(&mut r, 20.0 * step as f64, 0.0, 10 * step);
        }
        let Action::SwipeEnd(v) = r.up(0, ms(200)) else {
            panic!("swipe did not end");
        };
        assert!((v - 2000.0).abs() < 200.0, "velocity was {v}");
    }

    #[test]
    fn holding_still_before_lifting_means_no_velocity() {
        let mut r = three_down();
        for step in 1..=20 {
            drag(&mut r, 20.0 * step as f64, 0.0, 10 * step);
        }
        assert_eq!(r.up(0, ms(900)), Action::SwipeEnd(0.0));
    }

    #[test]
    fn stray_lift_is_not_sent_to_the_app() {
        let mut r: Recognizer<u32> = Recognizer::default();
        assert_eq!(r.up(4, ms(0)), Action::Swallow);
    }

    #[test]
    fn reset_mid_swipe_cancels_it() {
        let mut r = three_down();
        drag(&mut r, 40.0, 0.0, 10);
        assert_eq!(r.reset(), Action::SwipeCancel);
        assert_eq!(r.down(0, (0.0, 0.0)), Action::Forward);
    }
}
