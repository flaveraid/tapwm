//! Decides which touches belong to the compositor and which to the app.
//!
//! Touches go straight to the app until a third finger lands. From then until
//! every finger has lifted, the compositor owns them and the app sees nothing.
//! Touchscreens can briefly lose a finger that is still down, more so when it
//! moves slowly, so a swipe carries on for as long as any finger is left.
//!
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
const SLOP: f64 = 8.0;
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
    /// `origin` is the horizontal travel when the swipe was recognised.
    Swiping {
        origin: f64,
    },
    /// Not a gesture we know. Waiting for the fingers to lift.
    Draining,
}

/// Three-finger swipe recogniser. `S` identifies a finger.
#[derive(Debug)]
pub struct Recognizer<S> {
    /// Where each finger on the screen is.
    fingers: HashMap<S, (f64, f64)>,
    phase: Phase,
    /// Average finger movement since the compositor took over. Built up from
    /// small steps, so it does not jump when a finger lifts or lands.
    travel: (f64, f64),
    /// Recent average horizontal positions, for the release velocity.
    history: VecDeque<(Duration, f64)>,
}

impl<S: Copy + Eq + Hash> Default for Recognizer<S> {
    fn default() -> Self {
        Self {
            fingers: HashMap::new(),
            phase: Phase::Forwarding,
            travel: (0.0, 0.0),
            history: VecDeque::new(),
        }
    }
}

impl<S: Copy + Eq + Hash> Recognizer<S> {
    pub fn down(&mut self, slot: S, pos: (f64, f64)) -> Action {
        self.fingers.insert(slot, pos);
        match self.phase {
            Phase::Forwarding if self.fingers.len() < FINGERS => Action::Forward,
            Phase::Forwarding => {
                self.phase = Phase::Undecided;
                self.travel = (0.0, 0.0);
                Action::TakeOver
            }
            // A fourth finger makes this some other gesture. Once a swipe is
            // under way, an extra touch is more likely a palm or a lost finger
            // coming back, so it just joins in.
            Phase::Undecided if self.fingers.len() > FINGERS => {
                self.phase = Phase::Draining;
                Action::Swallow
            }
            Phase::Undecided | Phase::Swiping { .. } | Phase::Draining => Action::Swallow,
        }
    }

    pub fn motion(&mut self, slot: S, pos: (f64, f64), time: Duration) -> Action {
        let count = self.fingers.len() as f64;
        if let Some(finger) = self.fingers.get_mut(&slot) {
            self.travel.0 += (pos.0 - finger.0) / count;
            self.travel.1 += (pos.1 - finger.1) / count;
            *finger = pos;
        }
        let (dx, dy) = self.travel;
        match self.phase {
            Phase::Forwarding => Action::Forward,
            Phase::Draining => Action::Swallow,
            // Slow swipes often start with a wobble, so keep waiting for a
            // clear sideways movement rather than giving up on a vertical one.
            Phase::Undecided if dx.abs() < SLOP || dx.abs() <= dy.abs() => Action::Swallow,
            Phase::Undecided => {
                // Measure from here so the strip does not jump by the slop.
                self.phase = Phase::Swiping { origin: dx };
                self.history.clear();
                self.history.push_back((time, 0.0));
                Action::SwipeBegin
            }
            Phase::Swiping { origin } => {
                let dx = dx - origin;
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
        let last = self.fingers.is_empty();
        let action = match self.phase {
            Phase::Forwarding if known => Action::Forward,
            Phase::Swiping { .. } if last => Action::SwipeEnd(self.velocity(time)),
            _ => Action::Swallow,
        };
        if last {
            self.phase = Phase::Forwarding;
        }
        action
    }

    /// Whether the compositor owns the current touches.
    pub fn is_captured(&self) -> bool {
        self.phase != Phase::Forwarding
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
        self.fingers.iter().map(|(slot, pos)| (*slot, *pos))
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

    fn lift(r: &mut Recognizer<u32>, t: u64) -> Action {
        r.up(0, ms(t));
        r.up(1, ms(t));
        r.up(2, ms(t))
    }

    fn distance(action: Action) -> f64 {
        match action {
            Action::SwipeUpdate(dx) => dx,
            other => panic!("expected the swipe to continue, got {other:?}"),
        }
    }

    #[test]
    fn horizontal_swipe_tracks_without_a_jump() {
        let mut r = three_down();
        assert_eq!(r.motion(0, (105.0, 100.0), ms(1)), Action::Swallow);
        drag(&mut r, 20.0, 0.0, 10);
        let before = distance(drag(&mut r, 21.0, 0.0, 15));
        assert!(before < 15.0, "strip jumped by {before}");
        let after = distance(drag(&mut r, 121.0, 0.0, 20));
        assert!((after - before - 100.0).abs() < 0.01);
    }

    #[test]
    fn everything_stays_captured_until_all_fingers_lift() {
        let mut r = three_down();
        drag(&mut r, 40.0, 0.0, 10);
        assert_eq!(r.up(0, ms(20)), Action::Swallow);
        assert_eq!(r.up(1, ms(21)), Action::Swallow);
        assert!(r.is_captured());
        assert!(matches!(r.up(2, ms(22)), Action::SwipeEnd(_)));
        assert!(!r.is_captured());
        assert_eq!(r.down(0, (0.0, 0.0)), Action::Forward);
    }

    #[test]
    fn losing_a_finger_mid_swipe_keeps_hold() {
        let mut r = three_down();
        let before = distance(drag(&mut r, 60.0, 0.0, 10));
        // Finger 1 drops out and comes back under a new number.
        assert_eq!(r.up(1, ms(20)), Action::Swallow);
        assert_eq!(distance(r.motion(0, (160.0, 100.0), ms(30))), before);
        assert_eq!(r.down(7, (275.0, 100.0)), Action::Swallow);
        assert_eq!(distance(r.motion(0, (160.0, 100.0), ms(40))), before);
        r.motion(0, (190.0, 100.0), ms(50));
        r.motion(2, (390.0, 100.0), ms(50));
        let after = distance(r.motion(7, (305.0, 100.0), ms(50)));
        assert!((after - before - 30.0).abs() < 0.01);
    }

    #[test]
    fn losing_a_finger_before_the_swipe_starts_is_forgiven() {
        let mut r = three_down();
        r.up(1, ms(5));
        r.motion(0, (130.0, 100.0), ms(10));
        assert!(matches!(
            r.motion(2, (330.0, 100.0), ms(10)),
            Action::SwipeUpdate(_)
        ));
    }

    #[test]
    fn wobbly_start_still_becomes_a_swipe() {
        let mut r = three_down();
        assert_eq!(drag(&mut r, 3.0, 20.0, 10), Action::Swallow);
        assert!(distance(drag(&mut r, 60.0, 22.0, 900)) > 0.0);
    }

    #[test]
    fn vertical_swipe_is_ignored() {
        let mut r = three_down();
        assert_eq!(drag(&mut r, 5.0, 60.0, 10), Action::Swallow);
        assert_eq!(drag(&mut r, 40.0, 300.0, 20), Action::Swallow);
        assert_eq!(lift(&mut r, 30), Action::Swallow);
    }

    #[test]
    fn four_fingers_are_not_a_swipe() {
        let mut r = three_down();
        assert_eq!(r.down(3, (400.0, 100.0)), Action::Swallow);
        assert_eq!(drag(&mut r, 200.0, 0.0, 20), Action::Swallow);
    }

    #[test]
    fn extra_touch_during_a_swipe_does_not_stop_it() {
        let mut r = three_down();
        let before = distance(drag(&mut r, 40.0, 0.0, 10));
        assert_eq!(r.down(3, (900.0, 700.0)), Action::Swallow);
        assert!(distance(drag(&mut r, 200.0, 0.0, 20)) > before);
    }

    #[test]
    fn release_velocity_reflects_the_end_of_the_swipe() {
        let mut r = three_down();
        for step in 1..=20 {
            drag(&mut r, 20.0 * step as f64, 0.0, 10 * step);
        }
        let Action::SwipeEnd(v) = lift(&mut r, 200) else {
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
        assert_eq!(lift(&mut r, 900), Action::SwipeEnd(0.0));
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
