//! Decides which touches belong to the compositor and which to the app.
//!
//! - One or two fingers in the open go straight to the app, with no delay.
//! - When a third finger lands, the app is told its touches are cancelled and
//!   the compositor owns everything until all fingers lift.
//! - One or two fingers at an edge or in a region that has gestures are held
//!   back briefly. If they turn out not to be a gesture, the app gets them late
//!   but complete.
//!
//! Touchscreens can briefly lose a finger that is still down, more so when it
//! moves slowly, so a gesture carries on for as long as any finger is left.

use std::{
    collections::{HashMap, VecDeque},
    hash::Hash,
    time::Duration,
};

use crate::config::{Command, Direction, Gestures, Place, Trigger};

/// Fingers needed for the compositor to take over anywhere on the screen.
const FINGERS: usize = 3;
/// Movement in logical pixels before the windows start to follow.
const SLOP: f64 = 8.0;
/// Movement before deciding whether held fingers are making a gesture.
const HOLD_SLOP: f64 = 16.0;
/// Distance a swipe has to cover, unless it scrolls.
const SWIPE_DISTANCE: f64 = 60.0;
/// A tap is shorter than this, and no finger strays further than this.
const TAP_TIME: Duration = Duration::from_millis(300);
const TAP_WANDER: f64 = 24.0;
/// Fingers resting at an edge go to the app after this long.
pub const HOLD_TIME: Duration = Duration::from_millis(250);
/// Release velocity is measured over this much of the end of the swipe.
const VELOCITY_WINDOW: Duration = Duration::from_millis(80);

type Position = (f64, f64);

/// What to do with a touch event.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Pass it to the app.
    Forward,
    /// Tell the app its touches are cancelled. The compositor has them now.
    TakeOver,
    /// Keep it from the app. Nothing else to do.
    Swallow,
    /// Keep it from the app, and call [`Recognizer::give_up`] after
    /// [`HOLD_TIME`].
    Hold,
    /// Give the app the fingers that were held back. See [`Recognizer::held`].
    Release,
    /// Like `Release`, but all the fingers have lifted already.
    ReleaseTap,
    /// A gesture was completed.
    Trigger(Command),
    ScrollBegin,
    /// Horizontal movement since `ScrollBegin`, positive to the right.
    ScrollUpdate(f64),
    /// Fingers lifted, with this horizontal speed in pixels per second.
    ScrollEnd(f64),
    ScrollCancel,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Forwarding,
    /// Might be an edge or region gesture. The app has not been told.
    Held,
    /// The compositor owns the fingers but does not know the gesture yet.
    Captured,
    /// `origin` is the horizontal travel when scrolling began.
    Scrolling {
        origin: f64,
    },
    /// Not a gesture we know. Waiting for the fingers to lift.
    Draining,
}

/// A finger that was held back from the app.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeldFinger<S> {
    pub slot: S,
    pub landed: Position,
    pub current: Position,
}

/// Gesture recogniser. `S` identifies a finger.
#[derive(Debug)]
pub struct Recognizer<S> {
    gestures: Gestures,
    screen: Position,
    phase: Phase,
    /// Where each finger on the screen is.
    fingers: HashMap<S, Position>,

    // The rest describes the touches since the screen was last clear.
    started: Duration,
    /// Every finger so far and where it landed, in order.
    landed: Vec<(S, Position)>,
    /// Edges and regions that a finger landed in.
    places: Vec<Place>,
    /// Most fingers down at once. This does not drop when one is lost.
    most: usize,
    /// Furthest any finger got from where it landed.
    wander: f64,
    /// Average finger movement. Built up from small steps, so it does not jump
    /// when a finger lifts or lands.
    travel: Position,
    /// Description of the last gesture, until someone asks for it.
    report: Option<String>,
    /// Recent average horizontal positions, for the release velocity.
    history: VecDeque<(Duration, f64)>,
}

impl<S: Copy + Eq + Hash> Recognizer<S> {
    pub fn new(gestures: Gestures) -> Self {
        Self {
            gestures,
            screen: (1.0, 1.0),
            phase: Phase::Forwarding,
            fingers: HashMap::new(),
            started: Duration::ZERO,
            landed: Vec::new(),
            places: Vec::new(),
            most: 0,
            wander: 0.0,
            travel: (0.0, 0.0),
            report: None,
            history: VecDeque::new(),
        }
    }

    pub fn set_gestures(&mut self, gestures: Gestures) {
        self.gestures = gestures;
    }

    pub fn set_screen(&mut self, width: f64, height: f64) {
        self.screen = (width, height);
    }

    pub fn down(&mut self, slot: S, pos: Position, time: Duration) -> Action {
        if self.fingers.is_empty() {
            self.phase = Phase::Forwarding;
            self.started = time;
            self.landed.clear();
            self.places.clear();
            self.most = 0;
            self.wander = 0.0;
            self.travel = (0.0, 0.0);
        }
        self.fingers.insert(slot, pos);
        self.landed.retain(|(s, _)| *s != slot);
        self.landed.push((slot, pos));
        let count = self.fingers.len();
        // Once scrolling, an extra touch is more likely a palm or a lost finger
        // coming back, so it just joins in.
        if !matches!(self.phase, Phase::Scrolling { .. }) {
            self.most = self.most.max(count);
            for place in self.gestures.places(pos, self.screen) {
                if !self.places.contains(&place) {
                    self.places.push(place);
                }
            }
        }

        match self.phase {
            Phase::Forwarding if count == 1 && self.gestures.may_start(1, &self.places) => {
                self.phase = Phase::Held;
                Action::Hold
            }
            Phase::Forwarding if count < FINGERS => Action::Forward,
            Phase::Forwarding => {
                self.capture();
                Action::TakeOver
            }
            Phase::Held if count >= FINGERS => {
                self.capture();
                Action::Swallow
            }
            Phase::Held if !self.gestures.may_start(count, &self.places) => self.release(),
            Phase::Captured if count > 4 => {
                self.phase = Phase::Draining;
                Action::Swallow
            }
            _ => Action::Swallow,
        }
    }

    pub fn motion(&mut self, slot: S, pos: Position, time: Duration) -> Action {
        let count = self.fingers.len() as f64;
        if let Some(finger) = self.fingers.get_mut(&slot) {
            self.travel.0 += (pos.0 - finger.0) / count;
            self.travel.1 += (pos.1 - finger.1) / count;
            *finger = pos;
        }
        if let Some((_, landed)) = self.landed.iter().find(|(s, _)| *s == slot) {
            let distance = (pos.0 - landed.0).hypot(pos.1 - landed.1);
            self.wander = self.wander.max(distance);
        }

        self.moved(time)
    }

    /// Decide what the movement so far means.
    fn moved(&mut self, time: Duration) -> Action {
        let (dx, dy) = self.travel;
        match self.phase {
            Phase::Forwarding => Action::Forward,
            Phase::Draining => Action::Swallow,
            Phase::Held if dx.hypot(dy) < HOLD_SLOP => Action::Swallow,
            Phase::Held => {
                let swipe = Trigger::Swipe(self.direction());
                let gesture =
                    (self.most..=2).any(|n| self.gestures.find(n, swipe, &self.places).is_some());
                if !gesture {
                    return self.release();
                }
                self.phase = Phase::Captured;
                self.try_scroll(time)
            }
            Phase::Captured => self.try_scroll(time),
            Phase::Scrolling { origin } => {
                let dx = dx - origin;
                self.history.push_back((time, dx));
                while self
                    .history
                    .front()
                    .is_some_and(|(t, _)| time.saturating_sub(*t) > VELOCITY_WINDOW)
                {
                    self.history.pop_front();
                }
                Action::ScrollUpdate(dx)
            }
        }
    }

    pub fn up(&mut self, slot: S, time: Duration) -> Action {
        let known = self.fingers.remove(&slot).is_some();
        let last = self.fingers.is_empty();
        if self.phase == Phase::Forwarding {
            return if known {
                Action::Forward
            } else {
                Action::Swallow
            };
        }
        if !last {
            return Action::Swallow;
        }
        match std::mem::replace(&mut self.phase, Phase::Forwarding) {
            Phase::Scrolling { .. } => Action::ScrollEnd(self.velocity(time)),
            Phase::Held => self.finished(time).unwrap_or(Action::ReleaseTap),
            Phase::Captured => self.finished(time).unwrap_or(Action::Swallow),
            Phase::Forwarding | Phase::Draining => Action::Swallow,
        }
    }

    /// Fingers landed on a touchpad, which reports a movement for all of them
    /// together and not where each one is. `moving` is false while they rest.
    pub fn touchpad_begin(&mut self, fingers: usize, moving: bool, time: Duration) {
        self.fingers.clear();
        self.landed.clear();
        self.places.clear();
        self.most = fingers;
        self.started = time;
        // Fingers that moved do not make a tap, however little it was.
        self.wander = if moving { f64::INFINITY } else { 0.0 };
        self.capture();
    }

    pub fn touchpad_motion(&mut self, delta: Position, time: Duration) -> Action {
        self.travel.0 += delta.0;
        self.travel.1 += delta.1;
        match self.phase {
            Phase::Forwarding => Action::Swallow,
            _ => self.moved(time),
        }
    }

    /// The fingers lifted. `cancelled` means it became some other gesture.
    pub fn touchpad_end(&mut self, cancelled: bool, time: Duration) -> Action {
        match std::mem::replace(&mut self.phase, Phase::Forwarding) {
            // Lifting the fingers unevenly counts as cancelled too, so let the
            // windows go on from where they are.
            Phase::Scrolling { .. } => Action::ScrollEnd(self.velocity(time)),
            Phase::Captured if !cancelled => self.finished(time).unwrap_or(Action::Swallow),
            _ => Action::Swallow,
        }
    }

    /// Whether a finger landing here would be held back at first.
    pub fn holds(&self, pos: Position) -> bool {
        self.gestures
            .may_start(1, &self.gestures.places(pos, self.screen))
    }

    /// Stop holding fingers back if they are still undecided.
    pub fn give_up(&mut self) -> Action {
        if self.phase == Phase::Held {
            self.release()
        } else {
            Action::Swallow
        }
    }

    /// Whether the app is not getting the current touches.
    pub fn is_captured(&self) -> bool {
        self.phase != Phase::Forwarding
    }

    /// Forget all fingers, for example when the touch device goes away.
    pub fn reset(&mut self) -> Action {
        self.fingers.clear();
        match std::mem::replace(&mut self.phase, Phase::Forwarding) {
            Phase::Scrolling { .. } => Action::ScrollCancel,
            _ => Action::Swallow,
        }
    }

    /// Describe the last gesture, once, for testing. This includes those that
    /// have no action.
    pub fn take_report(&mut self) -> Option<String> {
        self.report.take()
    }

    fn describe(&self, movement: &str, command: Option<&Command>) -> String {
        let fingers = match self.most {
            1 => "1 finger".to_string(),
            n => format!("{n} fingers"),
        };
        let places: String = self
            .places
            .iter()
            .map(|place| match place {
                Place::Edge(edge) => format!(", from the {edge:?} edge").to_lowercase(),
                Place::Region(name) => format!(", in {name:?}"),
                Place::Anywhere => String::new(),
            })
            .collect();
        let command = command.map_or("no action", Command::name);
        format!("{fingers}, {movement}{places}: {command}")
    }

    /// Fingers currently on the screen and where they are.
    pub fn fingers(&self) -> impl Iterator<Item = (S, Position)> + '_ {
        self.fingers.iter().map(|(slot, pos)| (*slot, *pos))
    }

    /// Fingers to hand to the app after `Release` or `ReleaseTap`. For a tap
    /// they have lifted, so their last position is where they landed.
    pub fn held(&self) -> Vec<HeldFinger<S>> {
        let lifted = self.fingers.is_empty();
        self.landed
            .iter()
            .filter_map(|(slot, landed)| {
                let current = match self.fingers.get(slot) {
                    Some(pos) => *pos,
                    None if lifted => *landed,
                    None => return None,
                };
                Some(HeldFinger {
                    slot: *slot,
                    landed: *landed,
                    current,
                })
            })
            .collect()
    }

    fn capture(&mut self) {
        self.phase = Phase::Captured;
        self.travel = (0.0, 0.0);
    }

    fn release(&mut self) -> Action {
        self.phase = Phase::Forwarding;
        Action::Release
    }

    /// The main direction of travel so far.
    fn direction(&self) -> Direction {
        let (dx, dy) = self.travel;
        match (dx.abs() > dy.abs(), dx > 0.0, dy > 0.0) {
            (true, true, _) => Direction::Right,
            (true, false, _) => Direction::Left,
            (false, _, true) => Direction::Down,
            (false, _, false) => Direction::Up,
        }
    }

    /// Start scrolling if the fingers have clearly moved sideways. Slow swipes
    /// often start with a wobble, so an unclear start just means waiting.
    fn try_scroll(&mut self, time: Duration) -> Action {
        let (dx, dy) = self.travel;
        if dx.abs() < SLOP || dx.abs() <= dy.abs() {
            return Action::Swallow;
        }
        let swipe = Trigger::Swipe(self.direction());
        if self.gestures.find(self.most, swipe, &self.places) != Some(&Command::Scroll) {
            return Action::Swallow;
        }
        let direction = format!("swipe {:?}", self.direction()).to_lowercase();
        self.report = Some(self.describe(&direction, Some(&Command::Scroll)));
        // Measure from here so the strip does not jump by the slop.
        self.phase = Phase::Scrolling { origin: dx };
        self.history.clear();
        self.history.push_back((time, 0.0));
        Action::ScrollBegin
    }

    /// The gesture that was made, now that all fingers have lifted.
    fn finished(&mut self, time: Duration) -> Option<Action> {
        let (dx, dy) = self.travel;
        let quick = time.saturating_sub(self.started) <= TAP_TIME;
        let trigger = if quick && self.wander <= TAP_WANDER {
            Trigger::Tap
        } else if dx.hypot(dy) >= SWIPE_DISTANCE {
            Trigger::Swipe(self.direction())
        } else {
            if self.most >= FINGERS {
                self.report = Some(self.describe("neither a tap nor a swipe", None));
            }
            return None;
        };
        let found = self.gestures.find(self.most, trigger, &self.places);
        // One and two fingers without an action are for the app.
        if found.is_some() || self.most >= FINGERS {
            let movement = match trigger {
                Trigger::Tap => "tap".to_string(),
                Trigger::Swipe(direction) => format!("swipe {direction:?}").to_lowercase(),
            };
            self.report = Some(self.describe(&movement, found));
        }
        match found? {
            // Scrolling happens along the way, not at the end.
            Command::Scroll => None,
            command => Some(Action::Trigger(command.clone())),
        }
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
    use crate::config::Config;

    fn recognizer() -> Recognizer<u32> {
        with("")
    }

    /// A 1000 by 600 screen with the default gestures and some more.
    fn with(config: &str) -> Recognizer<u32> {
        let (config, problems) = Config::parse(config);
        assert!(problems.is_empty(), "{problems:?}");
        let mut r = Recognizer::new(config.gestures);
        r.set_screen(1000.0, 600.0);
        r
    }

    fn ms(t: u64) -> Duration {
        Duration::from_millis(t)
    }

    fn three_down() -> Recognizer<u32> {
        let mut r = recognizer();
        assert_eq!(r.down(0, (100.0, 100.0), ms(0)), Action::Forward);
        assert_eq!(r.down(1, (200.0, 100.0), ms(0)), Action::Forward);
        assert_eq!(r.down(2, (300.0, 100.0), ms(0)), Action::TakeOver);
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
        let mut r = recognizer();
        assert_eq!(r.down(0, (100.0, 100.0), ms(0)), Action::Forward);
        assert_eq!(r.down(1, (150.0, 100.0), ms(0)), Action::Forward);
        assert_eq!(r.motion(0, (400.0, 100.0), ms(5)), Action::Forward);
        assert_eq!(r.up(0, ms(9)), Action::Forward);
        assert_eq!(r.up(1, ms(9)), Action::Forward);
    }

    #[test]
    fn touchpad_swipes_do_the_same_as_on_the_screen() {
        let mut r = recognizer();
        r.touchpad_begin(3, true, ms(0));
        assert_eq!(r.touchpad_motion((5.0, 0.0), ms(5)), Action::Swallow);
        assert_eq!(r.touchpad_motion((15.0, 0.0), ms(10)), Action::ScrollBegin);
        let moved = r.touchpad_motion((30.0, 2.0), ms(20));
        assert_eq!(moved, Action::ScrollUpdate(30.0));
        // One finger lifted before the others.
        assert!(matches!(r.touchpad_end(true, ms(21)), Action::ScrollEnd(v) if v > 0.0));

        let swipe_down = |r: &mut Recognizer<u32>, distance, cancelled| {
            r.touchpad_begin(3, true, ms(0));
            r.touchpad_motion((0.0, distance), ms(50));
            r.touchpad_end(cancelled, ms(60))
        };
        let close = Action::Trigger(Command::CloseWindow);
        assert_eq!(swipe_down(&mut r, 80.0, false), close);
        assert_eq!(swipe_down(&mut r, 80.0, true), Action::Swallow);
        assert_eq!(swipe_down(&mut r, 5.0, false), Action::Swallow);
    }

    #[test]
    fn briefly_resting_four_fingers_on_the_touchpad_is_a_tap() {
        let mut r = recognizer();
        r.touchpad_begin(4, false, ms(0));
        let tap = Action::Trigger(Command::Terminal);
        assert_eq!(r.touchpad_end(false, ms(100)), tap);
        r.touchpad_begin(4, false, ms(0));
        assert_eq!(r.touchpad_end(false, ms(900)), Action::Swallow);
        r.touchpad_begin(4, false, ms(0));
        assert_eq!(r.touchpad_end(true, ms(100)), Action::Swallow);
    }

    fn lift(r: &mut Recognizer<u32>, t: u64) -> Action {
        r.up(0, ms(t));
        r.up(1, ms(t));
        r.up(2, ms(t))
    }

    fn distance(action: Action) -> f64 {
        match action {
            Action::ScrollUpdate(dx) => dx,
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
        assert!(matches!(r.up(2, ms(22)), Action::ScrollEnd(_)));
        assert!(!r.is_captured());
        assert_eq!(r.down(0, (100.0, 100.0), ms(0)), Action::Forward);
    }

    #[test]
    fn losing_a_finger_mid_swipe_keeps_hold() {
        let mut r = three_down();
        let before = distance(drag(&mut r, 60.0, 0.0, 10));
        // Finger 1 drops out and comes back under a new number.
        assert_eq!(r.up(1, ms(20)), Action::Swallow);
        assert_eq!(distance(r.motion(0, (160.0, 100.0), ms(30))), before);
        assert_eq!(r.down(7, (275.0, 100.0), ms(0)), Action::Swallow);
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
            Action::ScrollUpdate(_)
        ));
    }

    #[test]
    fn wobbly_start_still_becomes_a_swipe() {
        let mut r = three_down();
        assert_eq!(drag(&mut r, 3.0, 20.0, 10), Action::Swallow);
        assert!(distance(drag(&mut r, 60.0, 22.0, 900)) > 0.0);
    }

    #[test]
    fn swipe_down_closes_unless_taken_back() {
        let mut r = three_down();
        assert_eq!(drag(&mut r, 5.0, 60.0, 10), Action::Swallow);
        assert_eq!(drag(&mut r, 40.0, 300.0, 400), Action::Swallow);
        assert_eq!(lift(&mut r, 410), Action::Trigger(Command::CloseWindow));

        let mut r = three_down();
        drag(&mut r, 5.0, 200.0, 10);
        drag(&mut r, 5.0, 20.0, 400);
        assert_eq!(lift(&mut r, 410), Action::Swallow);
    }

    #[test]
    fn swipes_without_a_gesture_do_nothing() {
        let mut r = with("[[gesture]]\nfingers = 3\nswipe = 'up'\naction = 'none'");
        for i in 0..3 {
            r.down(i, (100.0 * f64::from(i + 1), 100.0), ms(0));
        }
        drag(&mut r, 0.0, -80.0, 10);
        assert_eq!(lift(&mut r, 400), Action::Swallow);
    }

    fn four_down() -> Recognizer<u32> {
        let mut r = three_down();
        assert_eq!(r.down(3, (400.0, 100.0), ms(30)), Action::Swallow);
        r
    }

    #[test]
    fn four_fingers_do_not_scroll() {
        let mut r = four_down();
        assert_eq!(drag(&mut r, 200.0, 0.0, 20), Action::Swallow);
    }

    #[test]
    fn four_finger_tap_has_to_be_quick_and_still() {
        let tap = |r: &mut Recognizer<u32>, t| {
            lift(r, t);
            r.up(3, ms(t))
        };
        assert_eq!(
            tap(&mut four_down(), 120),
            Action::Trigger(Command::Terminal)
        );
        assert_eq!(tap(&mut four_down(), 900), Action::Swallow);
        let mut r = four_down();
        r.motion(0, (100.0, 140.0), ms(50));
        assert_eq!(tap(&mut r, 120), Action::Swallow);
    }

    #[test]
    fn swipe_up_from_the_bottom_edge() {
        let mut r = recognizer();
        assert_eq!(r.down(0, (500.0, 595.0), ms(0)), Action::Hold);
        for y in (400..590).rev().step_by(10) {
            assert_eq!(r.motion(0, (500.0, y.into()), ms(20)), Action::Swallow);
        }
        assert_eq!(r.give_up(), Action::Swallow, "too late to give up");
        assert_eq!(r.up(0, ms(400)), Action::Trigger(Command::Launcher));
    }

    #[test]
    fn other_touches_at_the_edge_still_reach_the_app() {
        // A tap.
        let mut r = recognizer();
        r.down(0, (500.0, 595.0), ms(0));
        assert_eq!(r.up(0, ms(50)), Action::ReleaseTap);
        let landed = (500.0, 595.0);
        let finger = HeldFinger {
            slot: 0,
            landed,
            current: landed,
        };
        assert_eq!(r.held(), [finger]);

        // Dragging a scrollbar sideways.
        r.down(0, landed, ms(100));
        let current = (530.0, 595.0);
        assert_eq!(r.motion(0, current, ms(110)), Action::Release);
        assert_eq!(r.held(), [HeldFinger { current, ..finger }]);
        assert_eq!(r.motion(0, (560.0, 590.0), ms(120)), Action::Forward);
        assert_eq!(r.up(0, ms(130)), Action::Forward);

        // Press and hold.
        r.down(0, landed, ms(200));
        assert_eq!(r.give_up(), Action::Release);
        assert_eq!(r.up(0, ms(900)), Action::Forward);

        // Two fingers, when only one-finger gestures start there.
        let mut r = one_finger_edge();
        r.down(0, landed, ms(1000));
        assert_eq!(r.down(1, (600.0, 500.0), ms(1010)), Action::Release);
        assert_eq!(r.held().len(), 2);
    }

    /// The bottom edge without its two-finger gesture.
    fn one_finger_edge() -> Recognizer<u32> {
        with("[[gesture]]\nfingers = 2\nswipe = 'up'\nedge = 'bottom'\naction = 'none'")
    }

    #[test]
    fn two_fingers_up_from_the_bottom_edge() {
        let mut r = recognizer();
        assert_eq!(r.down(0, (500.0, 595.0), ms(0)), Action::Hold);
        assert_eq!(r.down(1, (600.0, 595.0), ms(20)), Action::Swallow);
        for y in (400..590).rev().step_by(10) {
            r.motion(0, (500.0, y.into()), ms(30));
            r.motion(1, (600.0, y.into()), ms(30));
        }
        assert_eq!(r.up(0, ms(400)), Action::Swallow);
        let done = Action::Trigger(Command::OnScreenKeyboard);
        assert_eq!(r.up(1, ms(410)), done);
    }

    #[test]
    fn three_finger_scroll_can_start_at_an_edge() {
        let mut r = one_finger_edge();
        assert_eq!(r.down(0, (100.0, 595.0), ms(0)), Action::Hold);
        assert_eq!(r.down(1, (200.0, 500.0), ms(5)), Action::Release);
        assert_eq!(r.down(2, (300.0, 500.0), ms(9)), Action::TakeOver);
        r.motion(0, (150.0, 595.0), ms(20));
        assert!(matches!(
            r.motion(1, (250.0, 500.0), ms(20)),
            Action::ScrollUpdate(_)
        ));
    }

    #[test]
    fn region_gestures() {
        let mut r = with(
            "[[region]]
            name = 'corner'
            x = 80
            y = 0
            width = 20
            height = 20
            [[gesture]]
            fingers = 2
            tap = true
            region = 'corner'
            run = 'grim'
            [[gesture]]
            fingers = 1
            swipe = 'left'
            region = 'corner'
            action = 'scroll'",
        );
        assert_eq!(r.down(0, (900.0, 50.0), ms(0)), Action::Hold);
        assert_eq!(r.down(1, (950.0, 50.0), ms(10)), Action::Swallow);
        assert_eq!(r.up(0, ms(90)), Action::Swallow);
        assert_eq!(
            r.up(1, ms(95)),
            Action::Trigger(Command::Run("grim".into()))
        );

        assert_eq!(r.down(0, (900.0, 50.0), ms(200)), Action::Hold);
        assert_eq!(r.motion(0, (880.0, 50.0), ms(210)), Action::ScrollBegin);
        assert_eq!(
            r.motion(0, (780.0, 50.0), ms(220)),
            Action::ScrollUpdate(-100.0)
        );

        r.reset();
        assert_eq!(r.down(0, (500.0, 50.0), ms(300)), Action::Forward);
    }

    #[test]
    fn extra_touch_during_a_swipe_does_not_stop_it() {
        let mut r = three_down();
        let before = distance(drag(&mut r, 40.0, 0.0, 10));
        assert_eq!(r.down(3, (900.0, 700.0), ms(0)), Action::Swallow);
        assert!(distance(drag(&mut r, 200.0, 0.0, 20)) > before);
    }

    #[test]
    fn release_velocity_reflects_the_end_of_the_swipe() {
        let mut r = three_down();
        for step in 1..=20 {
            drag(&mut r, 20.0 * step as f64, 0.0, 10 * step);
        }
        let Action::ScrollEnd(v) = lift(&mut r, 200) else {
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
        assert_eq!(lift(&mut r, 900), Action::ScrollEnd(0.0));
    }

    #[test]
    fn stray_lift_is_not_sent_to_the_app() {
        let mut r: Recognizer<u32> = recognizer();
        assert_eq!(r.up(4, ms(0)), Action::Swallow);
    }

    #[test]
    fn reset_mid_swipe_cancels_it() {
        let mut r = three_down();
        drag(&mut r, 40.0, 0.0, 10);
        assert_eq!(r.reset(), Action::ScrollCancel);
        assert_eq!(r.down(0, (100.0, 100.0), ms(0)), Action::Forward);
    }
}
