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

use crate::config::{Command, Direction, Gestures, Pinch, Place, Trigger};

/// Fingers needed for the compositor to take over anywhere on the screen.
const FINGERS: usize = 3;
/// Movement in logical pixels before the windows start to follow.
const SLOP: f64 = 8.0;
/// Movement before deciding whether held fingers are making a gesture.
const HOLD_SLOP: f64 = 16.0;
/// Distance a swipe has to cover, unless it scrolls.
const SWIPE_DISTANCE: f64 = 60.0;
/// How much closer to their middle, or further from it, fingers have to get on average before
/// they pinch.
const PINCH_SLOP: f64 = 20.0;
/// In a swipe, no finger goes less than this part of the way that all go on average.
const LAG: f64 = 0.4;
/// Fingers on a touchpad count as this far from their middle, which it does not tell.
const TOUCHPAD_REACH: f64 = 100.0;
/// Once a swipe on a touchpad has opened the overview, the fingers turn to the side when they
/// go this far mostly sideways.
const TURN: f64 = 24.0;
/// Pinching to this size, or spreading by as much, goes all the way to the overview or back.
const PINCH_SIZE: f64 = 0.5;
/// Part of that way after which it goes on by itself.
const PINCH_ENOUGH: f64 = 0.3;
/// A tap is shorter than this, and no finger strays further than this.
const TAP_TIME: Duration = Duration::from_millis(300);
const TAP_WANDER: f64 = 24.0;
/// Fingers resting at an edge go to the app after this long.
pub const HOLD_TIME: Duration = Duration::from_millis(250);
/// Three or four fingers that stay in place for this long make a gesture of their own.
pub const LONG_HOLD: Duration = Duration::from_millis(400);
/// Fingers on a touchpad that begin to move make a new gesture there. When that comes this soon,
/// it goes on with what they held.
const RESUME: Duration = Duration::from_millis(100);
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
    /// The control panel comes down with the fingers, which are here horizontally.
    PullBegin(f64),
    /// How far they went down since then.
    PullUpdate(f64),
    /// Fingers lifted, with this speed in pixels per second, positive downwards.
    PullEnd(f64),
    /// The previews open for fingers that are here horizontally, if that is known.
    PreviewsBegin(Option<f64>),
    /// How far they went sideways since then.
    PreviewsUpdate(f64),
    PreviewsEnd,
    /// A pinch for the overview, which follows the fingers.
    PinchBegin(Pinch),
    /// How far along it is, from 0 to 1.
    PinchUpdate(f64),
    /// Whether it went far enough.
    PinchEnd(bool),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Forwarding,
    /// Might be an edge or region gesture. The app has not been told.
    Held,
    /// The compositor owns the fingers but does not know the gesture yet.
    Captured,
    /// A swipe on a touchpad has opened the overview or left it. The same fingers can go on to
    /// scroll.
    Turning,
    /// `origin` is the horizontal travel when scrolling began.
    Scrolling {
        origin: f64,
    },
    /// The same for the control panel, vertically.
    Pulling {
        origin: f64,
    },
    /// The same for the previews, horizontally.
    Previewing {
        origin: f64,
    },
    /// The same for a pinch and how large it was.
    Pinching {
        pinch: Pinch,
        origin: f64,
    },
    /// A pinch that does something once the fingers have lifted.
    Pinched(Pinch),
    /// Not a gesture we know. Waiting for the fingers to lift.
    Draining,
}

/// A finger that is down.
#[derive(Debug, Clone, Copy)]
struct Finger {
    pos: Position,
    /// Where it was when it began to count, and the average movement up to then.
    began: Position,
    travel: Position,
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
    fingers: HashMap<S, Finger>,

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
    /// How much further from their middle the fingers got on average, and how many times as far.
    /// Built up in the same way.
    spread: f64,
    zoom: f64,
    /// When a touchpad ended a hold that showed the previews, and with how many fingers.
    paused: Option<(Duration, usize)>,
    /// The time of the last movement, and whether the fingers went different ways before it.
    /// Fingers that move at the same time are still reported one after the other.
    moved_at: Duration,
    was_apart: bool,
    /// Description of the last gesture, until someone asks for it.
    report: Option<String>,
    /// Recent positions along the way of a scroll or pull, for the release velocity.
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
            spread: 0.0,
            zoom: 1.0,
            paused: None,
            moved_at: Duration::ZERO,
            was_apart: false,
            report: None,
            history: VecDeque::new(),
        }
    }

    pub fn set_gestures(&mut self, gestures: Gestures) {
        self.gestures = gestures;
    }

    /// Whether there is a control panel, see [`Gestures::has_panel`].
    pub fn set_has_panel(&mut self, has_panel: bool) {
        self.gestures.has_panel = has_panel;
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
            self.start_measuring();
        }
        let finger = Finger {
            pos,
            began: pos,
            travel: self.travel,
        };
        self.fingers.insert(slot, finger);
        self.landed.retain(|(s, _)| *s != slot);
        self.landed.push((slot, pos));
        let count = self.fingers.len();
        // Once under way, an extra touch is more likely a palm or a lost finger
        // coming back, so it just joins in.
        if !matches!(
            self.phase,
            Phase::Scrolling { .. }
                | Phase::Pulling { .. }
                | Phase::Previewing { .. }
                | Phase::Pinching { .. }
                | Phase::Pinched(_)
        ) {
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
        if time != self.moved_at {
            self.moved_at = time;
            self.was_apart = self.is_apart();
        }
        let count = self.fingers.len() as f64;
        let before = self.reach();
        if let Some(finger) = self.fingers.get_mut(&slot) {
            self.travel.0 += (pos.0 - finger.pos.0) / count;
            self.travel.1 += (pos.1 - finger.pos.1) / count;
            finger.pos = pos;
        }
        let after = self.reach();
        self.spread += after - before;
        if before >= 1.0 && after >= 1.0 {
            self.zoom *= after / before;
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
            Phase::Pinched(_) => Action::Swallow,
            Phase::Held if self.is_pinch(HOLD_SLOP) => {
                let Some(command) = self.pinch_command().cloned() else {
                    return self.release();
                };
                self.begin_pinch(&command)
            }
            Phase::Held if dx.hypot(dy) < HOLD_SLOP => Action::Swallow,
            // The others may be about to follow.
            Phase::Held if self.is_apart() && !self.was_apart => Action::Swallow,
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
            Phase::Captured => self.try_pinch().unwrap_or_else(|| self.try_scroll(time)),
            Phase::Turning if dx.abs().max(dy.abs()) < TURN => Action::Swallow,
            Phase::Turning => {
                let action = if dx.abs() > dy.abs() {
                    self.try_scroll(time)
                } else {
                    Action::Swallow
                };
                if self.phase == Phase::Turning {
                    // However far they went down, only the latest bit counts.
                    self.travel = (0.0, 0.0);
                }
                action
            }
            Phase::Pinching { pinch, origin } => {
                Action::PinchUpdate(self.pinch_progress(pinch, origin))
            }
            Phase::Scrolling { origin } => {
                self.remember(time, dx - origin);
                Action::ScrollUpdate(dx - origin)
            }
            Phase::Previewing { origin } => Action::PreviewsUpdate(dx - origin),
            Phase::Pulling { origin } => {
                self.remember(time, dy - origin);
                Action::PullUpdate(dy - origin)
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
            Phase::Pulling { .. } => Action::PullEnd(self.velocity(time)),
            Phase::Previewing { .. } => Action::PreviewsEnd,
            Phase::Pinching { pinch, origin } => self.end_pinch(pinch, origin),
            Phase::Pinched(pinch) => self.pinched(pinch),
            Phase::Held => self.finished(time).unwrap_or(Action::ReleaseTap),
            Phase::Captured => self.finished(time).unwrap_or(Action::Swallow),
            Phase::Forwarding | Phase::Turning | Phase::Draining => Action::Swallow,
        }
    }

    /// Fingers landed on a touchpad, which reports a movement for all of them
    /// together and not where each one is. `moving` is false while they rest.
    pub fn touchpad_begin(&mut self, fingers: usize, moving: bool, time: Duration) -> Action {
        self.fingers.clear();
        self.landed.clear();
        self.places.clear();
        self.most = fingers;
        self.started = time;
        // Fingers that moved do not make a tap, however little it was.
        self.wander = if moving { f64::INFINITY } else { 0.0 };
        self.capture();
        let goes_on = self.paused.take().is_some_and(|(ended, before)| {
            moving && before == fingers && time.saturating_sub(ended) <= RESUME
        });
        if goes_on {
            self.phase = Phase::Previewing { origin: 0.0 };
            return Action::PreviewsBegin(None);
        }
        Action::Swallow
    }

    /// How large a pinch on a touchpad is, compared to when the fingers landed. The touchpad
    /// tells swipes and pinches apart by itself.
    pub fn touchpad_pinch(&mut self, zoom: f64, time: Duration) -> Action {
        self.zoom = zoom.max(0.01);
        self.spread = (self.zoom - 1.0) * TOUCHPAD_REACH;
        self.was_apart = true;
        match self.phase {
            Phase::Captured => self.try_pinch().unwrap_or(Action::Swallow),
            Phase::Pinching { .. } => self.moved(time),
            _ => Action::Swallow,
        }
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
            Phase::Pulling { .. } => Action::PullEnd(self.velocity(time)),
            Phase::Previewing { .. } => {
                self.paused = cancelled.then_some((time, self.most));
                Action::PreviewsEnd
            }
            Phase::Pinching { pinch, origin } => self.end_pinch(pinch, origin),
            Phase::Pinched(pinch) if !cancelled => self.pinched(pinch),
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

    /// Whether fingers may be about to make a gesture by staying where they are. If so, call
    /// [`Recognizer::held_still`] after [`LONG_HOLD`].
    pub fn may_hold(&self) -> bool {
        self.phase == Phase::Captured
            && self.wander <= TAP_WANDER
            && self
                .gestures
                .find(self.most, Trigger::Hold, &self.places)
                .is_some()
    }

    /// So much time has passed since the last finger landed.
    pub fn held_still(&mut self) -> Action {
        let (dx, dy) = self.travel;
        let moves = dx.hypot(dy) >= SLOP || self.spread.abs() >= SLOP;
        // A lost finger may come back, but with one left they are lifting.
        let lifts = !self.landed.is_empty() && self.fingers.len() < 2;
        if !self.may_hold() || moves || lifts {
            return Action::Swallow;
        }
        let found = self.gestures.find(self.most, Trigger::Hold, &self.places);
        let Some(command) = found.cloned() else {
            return Action::Swallow;
        };
        self.report = Some(self.describe("hold", Some(&command)));
        if command != Command::Previews {
            self.phase = Phase::Draining;
            return Action::Trigger(command);
        }
        self.phase = Phase::Previewing { origin: dx };
        let count = self.fingers.len() as f64;
        let sum: f64 = self.fingers.values().map(|finger| finger.pos.0).sum();
        Action::PreviewsBegin((count > 0.0).then_some(sum / count))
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
            // Back up.
            Phase::Pulling { .. } => Action::PullEnd(-f64::MAX),
            Phase::Previewing { .. } => Action::PreviewsEnd,
            Phase::Pinching { .. } => Action::PinchEnd(false),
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
        self.fingers
            .iter()
            .map(|(slot, finger)| (*slot, finger.pos))
    }

    /// The middle of the fingers of the last gesture, at the highest one, also once they have
    /// lifted. `None` on a touchpad.
    pub fn place(&self) -> Option<Position> {
        let count = self.landed.len() as f64;
        let landed = || self.landed.iter().map(|(_, landed)| *landed);
        let highest = landed().map(|(_, y)| y).reduce(f64::min)?;
        let middle = landed().map(|(x, _)| x).sum::<f64>() / count;
        Some((middle + self.travel.0, highest + self.travel.1))
    }

    /// Fingers to hand to the app after `Release` or `ReleaseTap`. For a tap
    /// they have lifted, so their last position is where they landed.
    pub fn held(&self) -> Vec<HeldFinger<S>> {
        let lifted = self.fingers.is_empty();
        self.landed
            .iter()
            .filter_map(|(slot, landed)| {
                let current = match self.fingers.get(slot) {
                    Some(finger) => finger.pos,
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
        self.start_measuring();
    }

    /// Count movement from here on.
    fn start_measuring(&mut self) {
        self.travel = (0.0, 0.0);
        self.spread = 0.0;
        self.zoom = 1.0;
        self.was_apart = false;
        for finger in self.fingers.values_mut() {
            finger.began = finger.pos;
            finger.travel = (0.0, 0.0);
        }
    }

    /// How far the fingers are from their middle on average.
    fn reach(&self) -> f64 {
        let count = self.fingers.len().max(1) as f64;
        let positions = || self.fingers.values().map(|finger| finger.pos);
        let x = positions().map(|pos| pos.0).sum::<f64>() / count;
        let y = positions().map(|pos| pos.1).sum::<f64>() / count;
        let distances = positions().map(|pos| (pos.0 - x).hypot(pos.1 - y));
        distances.sum::<f64>() / count
    }

    /// Whether the fingers go different ways. In a pinch, the thumb often stays where it is
    /// while the others move as in a swipe.
    fn is_apart(&self) -> bool {
        let (dx, dy) = self.travel;
        let lags = |finger: &Finger| {
            // A finger may have landed later than the others.
            let (x, y) = (dx - finger.travel.0, dy - finger.travel.1);
            let own = (finger.pos.0 - finger.began.0, finger.pos.1 - finger.began.1);
            x.hypot(y) >= SLOP && own.0 * x + own.1 * y < LAG * (x * x + y * y)
        };
        self.spread.abs() > dx.hypot(dy) || self.fingers.values().any(lags)
    }

    fn is_pinch(&self, slop: f64) -> bool {
        self.spread.abs() >= slop && self.was_apart && self.is_apart()
    }

    fn pinch(&self) -> Pinch {
        if self.spread < 0.0 {
            Pinch::In
        } else {
            Pinch::Out
        }
    }

    fn pinch_command(&self) -> Option<&Command> {
        let pinch = Trigger::Pinch(self.pinch());
        self.gestures.find(self.most, pinch, &self.places)
    }

    /// Start a pinch if the fingers clearly make one that does something.
    fn try_pinch(&mut self) -> Option<Action> {
        if !self.is_pinch(PINCH_SLOP) {
            return None;
        }
        let command = self.pinch_command()?.clone();
        Some(self.begin_pinch(&command))
    }

    fn begin_pinch(&mut self, command: &Command) -> Action {
        let pinch = self.pinch();
        self.report = Some(self.describe(pinch_name(pinch), Some(command)));
        if *command != Command::Overview {
            self.phase = Phase::Pinched(pinch);
            return Action::Swallow;
        }
        // Measure from here so that nothing jumps.
        let origin = self.zoom;
        self.phase = Phase::Pinching { pinch, origin };
        Action::PinchBegin(pinch)
    }

    fn pinch_progress(&self, pinch: Pinch, origin: f64) -> f64 {
        let part = (self.zoom / origin).ln() / PINCH_SIZE.ln();
        let part = match pinch {
            Pinch::In => part,
            Pinch::Out => -part,
        };
        part.clamp(0.0, 1.0)
    }

    fn end_pinch(&self, pinch: Pinch, origin: f64) -> Action {
        Action::PinchEnd(self.pinch_progress(pinch, origin) >= PINCH_ENOUGH)
    }

    /// The fingers lifted after a pinch, unless they took it back before.
    fn pinched(&self, pinch: Pinch) -> Action {
        if self.spread.abs() < PINCH_SLOP || self.pinch() != pinch {
            return Action::Swallow;
        }
        let command = self.pinch_command();
        command.map_or(Action::Swallow, |c| Action::Trigger(c.clone()))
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

    /// Start scrolling if the fingers have clearly moved sideways, or pull the control panel
    /// down. Slow swipes often start with a wobble, so an unclear start just means waiting.
    fn try_scroll(&mut self, time: Duration) -> Action {
        let (dx, dy) = self.travel;
        let direction = self.direction();
        if dx.abs().max(dy.abs()) < SLOP || dx.abs() == dy.abs() {
            return Action::Swallow;
        }
        let swipe = Trigger::Swipe(direction);
        let command = self.gestures.find(self.most, swipe, &self.places);
        // Fingers on a touchpad have no place.
        let is_touchpad = self.landed.is_empty();
        // Measure from here so that nothing jumps by the slop.
        let (phase, action) = match (command, direction) {
            // It opens before the fingers lift, so that they can go on in it.
            (Some(command @ Command::Overview), _)
                if is_touchpad
                    && self.phase == Phase::Captured
                    && dx.hypot(dy) >= SWIPE_DISTANCE =>
            {
                (Phase::Turning, Action::Trigger(command.clone()))
            }
            (Some(Command::Scroll), Direction::Left | Direction::Right) => {
                (Phase::Scrolling { origin: dx }, Action::ScrollBegin)
            }
            (Some(Command::ControlPanel), Direction::Down) => {
                let x = self.landed.first().map_or(0.0, |(_, landed)| landed.0);
                (Phase::Pulling { origin: dy }, Action::PullBegin(x + dx))
            }
            _ => return Action::Swallow,
        };
        let movement = format!("swipe {direction:?}").to_lowercase();
        self.report = Some(self.describe(&movement, command));
        self.phase = phase;
        if phase == Phase::Turning {
            self.travel = (0.0, 0.0);
        }
        self.history.clear();
        self.history.push_back((time, 0.0));
        action
    }

    fn remember(&mut self, time: Duration, at: f64) {
        self.history.push_back((time, at));
        let is_old = |(t, _): &(Duration, f64)| time.saturating_sub(*t) > VELOCITY_WINDOW;
        while self.history.front().is_some_and(is_old) {
            self.history.pop_front();
        }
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
                let movement = if self.spread.abs() >= PINCH_SLOP {
                    pinch_name(self.pinch())
                } else {
                    "neither a tap, a swipe nor a pinch"
                };
                self.report = Some(self.describe(movement, None));
            }
            return None;
        };
        let found = self.gestures.find(self.most, trigger, &self.places);
        // One and two fingers without an action are for the app.
        if found.is_some() || self.most >= FINGERS {
            let movement = match trigger {
                Trigger::Tap => "tap".to_string(),
                Trigger::Hold => "hold".to_string(),
                Trigger::Swipe(direction) => format!("swipe {direction:?}").to_lowercase(),
                Trigger::Pinch(pinch) => pinch_name(pinch).to_string(),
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

fn pinch_name(pinch: Pinch) -> &'static str {
    match pinch {
        Pinch::In => "pinch in",
        Pinch::Out => "pinch out",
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
    fn the_control_panel_follows_a_finger_from_the_top() {
        let mut r = recognizer();
        // Without one, the app gets the finger.
        assert_eq!(r.down(0, (300.0, 3.0), ms(0)), Action::Forward);
        r.up(0, ms(5));
        r.set_has_panel(true);
        assert_eq!(r.down(0, (300.0, 3.0), ms(100)), Action::Hold);
        let began = r.motion(0, (300.0, 23.0), ms(110));
        assert_eq!(began, Action::PullBegin(300.0));
        let moved = r.motion(0, (310.0, 123.0), ms(120));
        assert_eq!(moved, Action::PullUpdate(100.0));
        assert!(matches!(r.up(0, ms(125)), Action::PullEnd(v) if v > 0.0));
        // Taps and other swipes are still for the app.
        r.down(0, (300.0, 3.0), ms(1000));
        assert_eq!(r.up(0, ms(1050)), Action::ReleaseTap);
        r.down(0, (300.0, 3.0), ms(2000));
        assert_eq!(r.motion(0, (400.0, 8.0), ms(2010)), Action::Release);
    }

    #[test]
    fn three_fingers_that_stay_bring_the_previews_along() {
        let mut r = three_down();
        // Without a bar, there are none.
        assert!(!r.may_hold());
        assert_eq!(r.held_still(), Action::Swallow);
        for i in 0..3 {
            r.up(i, ms(900));
        }

        let down = |r: &mut Recognizer<u32>| {
            r.set_has_panel(true);
            for i in 0..3 {
                r.down(i, (100.0 * f64::from(i + 1), 100.0), ms(1000));
            }
            assert!(r.may_hold());
        };
        down(&mut r);
        // Fingers are never quite still.
        drag(&mut r, 6.0, 3.0, 1100);
        assert_eq!(r.held_still(), Action::PreviewsBegin(Some(206.0)));
        // It counts from there, and they can go up and down as they like.
        assert_eq!(drag(&mut r, 96.0, 80.0, 1500), Action::PreviewsUpdate(90.0));
        assert_eq!(r.up(0, ms(1600)), Action::Swallow);
        assert_eq!(r.up(1, ms(1600)), Action::Swallow);
        assert_eq!(r.up(2, ms(1600)), Action::PreviewsEnd);

        // A swipe that takes long is still a swipe.
        down(&mut r);
        let moved = drag(&mut r, 30.0, 0.0, 1200);
        assert!(matches!(moved, Action::ScrollUpdate(_)));
        assert_eq!(r.held_still(), Action::Swallow);
        for i in 0..3 {
            r.up(i, ms(1700));
        }

        // Fingers that lift are a slow tap at most.
        let mut r = three_down();
        r.set_has_panel(true);
        r.up(0, ms(350));
        r.up(1, ms(360));
        assert_eq!(r.held_still(), Action::Swallow);
    }

    #[test]
    fn a_hold_can_do_other_things_too() {
        let mut r = with("[[gesture]]\nfingers = 4\nhold = true\naction = \"lock\"");
        for i in 0..4 {
            r.down(i, (100.0 * f64::from(i), 100.0), ms(0));
        }
        assert_eq!(r.held_still(), Action::Trigger(Command::Lock));
        // Once is enough.
        assert_eq!(r.held_still(), Action::Swallow);
        for i in 0..4 {
            assert_eq!(r.up(i, ms(500)), Action::Swallow);
        }
    }

    #[test]
    fn a_hold_on_a_touchpad_goes_on_when_the_fingers_move() {
        let mut r = recognizer();
        r.set_has_panel(true);
        r.touchpad_begin(3, false, ms(0));
        assert_eq!(r.held_still(), Action::PreviewsBegin(None));
        // libinput ends the hold as soon as they move, and starts a swipe.
        assert_eq!(r.touchpad_end(true, ms(900)), Action::PreviewsEnd);
        let again = r.touchpad_begin(3, true, ms(900));
        assert_eq!(again, Action::PreviewsBegin(None));
        let moved = r.touchpad_motion((50.0, 0.0), ms(910));
        assert_eq!(moved, Action::PreviewsUpdate(50.0));
        assert_eq!(r.touchpad_end(false, ms(1000)), Action::PreviewsEnd);
        // The next swipe is one again.
        assert_eq!(r.touchpad_begin(3, true, ms(1100)), Action::Swallow);
        assert_eq!(
            r.touchpad_motion((50.0, 0.0), ms(1110)),
            Action::ScrollBegin
        );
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

        let swipe_up = |r: &mut Recognizer<u32>, distance: f64, cancelled| {
            r.touchpad_begin(3, true, ms(0));
            r.touchpad_motion((0.0, -distance), ms(50));
            r.touchpad_end(cancelled, ms(60))
        };
        let done = Action::Trigger(Command::Split);
        assert_eq!(swipe_up(&mut r, 80.0, false), done);
        assert_eq!(swipe_up(&mut r, 80.0, true), Action::Swallow);
        assert_eq!(swipe_up(&mut r, 5.0, false), Action::Swallow);
    }

    #[test]
    fn fingers_on_a_touchpad_go_on_after_opening_the_overview() {
        let mut r = recognizer();
        r.touchpad_begin(3, true, ms(0));
        assert_eq!(r.touchpad_motion((0.0, 40.0), ms(10)), Action::Swallow);
        let opened = r.touchpad_motion((0.0, 40.0), ms(20));
        assert_eq!(opened, Action::Trigger(Command::Overview));
        // Once is enough, and a swipe down is never quite straight.
        for step in 0..20 {
            let moved = r.touchpad_motion((6.0, 20.0), ms(30 + step));
            assert_eq!(moved, Action::Swallow);
        }
        // Then they turn.
        assert_eq!(r.touchpad_motion((-15.0, 2.0), ms(60)), Action::Swallow);
        let turned = r.touchpad_motion((-15.0, 2.0), ms(70));
        assert_eq!(turned, Action::ScrollBegin);
        let moved = r.touchpad_motion((-50.0, 0.0), ms(80));
        assert_eq!(moved, Action::ScrollUpdate(-50.0));
        assert!(matches!(r.touchpad_end(false, ms(90)), Action::ScrollEnd(v) if v < 0.0));

        // Without a turn, lifting does nothing more.
        r.touchpad_begin(3, true, ms(200));
        r.touchpad_motion((0.0, 80.0), ms(210));
        assert_eq!(r.touchpad_end(false, ms(220)), Action::Swallow);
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
    fn swipe_down_counts_unless_taken_back() {
        let mut r = three_down();
        assert_eq!(drag(&mut r, 5.0, 60.0, 10), Action::Swallow);
        assert_eq!(drag(&mut r, 40.0, 300.0, 400), Action::Swallow);
        assert_eq!(lift(&mut r, 410), Action::Trigger(Command::Overview));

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
        assert_eq!(r.motion(3, (600.0, 100.0), ms(20)), Action::Swallow);
        lift(&mut r, 400);
        let done = Action::Trigger(Command::MoveToMonitor);
        assert_eq!(r.up(3, ms(400)), done);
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

    /// Four fingers around the middle of the screen, with the first as the thumb.
    const HAND: [Position; 4] = [
        (400.0, 400.0),
        (450.0, 200.0),
        (520.0, 190.0),
        (590.0, 220.0),
    ];

    fn hand(config: &str) -> Recognizer<u32> {
        let mut r = with(config);
        for (i, at) in (0..).zip(HAND) {
            r.down(i, at, ms(0));
        }
        r
    }

    /// Move each finger this far from where it landed, in steps. Returns all that came of it.
    fn spread(r: &mut Recognizer<u32>, by: [Position; 4]) -> Vec<Action> {
        let mut actions = Vec::new();
        for step in 1..=20 {
            let part = f64::from(step) / 20.0;
            for (i, (at, by)) in (0..).zip(HAND.into_iter().zip(by)) {
                let pos = (at.0 + by.0 * part, at.1 + by.1 * part);
                actions.push(r.motion(i, pos, ms(20 * step as u64)));
            }
        }
        actions.retain(|action| *action != Action::Swallow);
        actions
    }

    fn lift_hand(r: &mut Recognizer<u32>) -> Action {
        (0..4).map(|i| r.up(i, ms(500))).last().unwrap()
    }

    const PINCH_IN: [Position; 4] = [(60.0, -70.0), (20.0, 70.0), (-20.0, 75.0), (-50.0, 60.0)];

    #[test]
    fn four_finger_pinches_follow_the_fingers() {
        let mut r = hand("");
        let actions = spread(&mut r, PINCH_IN);
        assert_eq!(actions[0], Action::PinchBegin(Pinch::In));
        let parts: Vec<_> = actions[1..]
            .iter()
            .map(|action| match action {
                Action::PinchUpdate(part) => *part,
                other => panic!("{other:?}"),
            })
            .collect();
        assert!(parts[0] < 0.1, "it jumped to {}", parts[0]);
        assert!(*parts.last().unwrap() > 0.9);
        assert_eq!(lift_hand(&mut r), Action::PinchEnd(true));

        // A thumb that stays where it is does not make it a swipe.
        let mut r = hand("");
        let still = [(0.0, 0.0), (-30.0, 130.0), (-60.0, 135.0), (-90.0, 120.0)];
        assert_eq!(spread(&mut r, still)[0], Action::PinchBegin(Pinch::In));
        assert_eq!(lift_hand(&mut r), Action::PinchEnd(true));

        let mut r = hand("");
        let out = PINCH_IN.map(|(x, y)| (-x, -y));
        assert_eq!(spread(&mut r, out)[0], Action::PinchBegin(Pinch::Out));
        // Taken back.
        spread(&mut r, [(0.0, 0.0); 4]);
        r.motion(0, HAND[0], ms(450));
        assert_eq!(lift_hand(&mut r), Action::PinchEnd(false));
    }

    #[test]
    fn uneven_swipes_are_not_pinches() {
        let launcher = Action::Trigger(Command::Launcher);
        // Fingers curl on the way, and the thumb does not go as far.
        let mut r = hand("");
        let up = [
            (20.0, -90.0),
            (10.0, -180.0),
            (0.0, -190.0),
            (-20.0, -170.0),
        ];
        assert_eq!(spread(&mut r, up), []);
        assert_eq!(lift_hand(&mut r), launcher);

        // Very fast, with one finger reported after the other.
        let mut r = hand("");
        for step in 1..=3 {
            for (i, at) in (0..).zip(HAND) {
                let pos = (at.0, at.1 - 100.0 * f64::from(step));
                assert_eq!(r.motion(i, pos, ms(8 * step as u64)), Action::Swallow);
            }
        }
        assert_eq!(lift_hand(&mut r), launcher);
        let mut r = recognizer();
        r.down(0, (500.0, 595.0), ms(0));
        r.down(1, (520.0, 595.0), ms(0));
        for step in 1..=3 {
            for i in 0..2 {
                let pos = (500.0 + 20.0 * f64::from(i), 595.0 - 100.0 * f64::from(step));
                assert_eq!(r.motion(i, pos, ms(8 * step as u64)), Action::Swallow);
            }
        }
        r.up(0, ms(40));
        let keyboard = Action::Trigger(Command::OnScreenKeyboard);
        assert_eq!(r.up(1, ms(40)), keyboard);

        // One finger drops out and comes back.
        let mut r = hand("");
        for i in 0..4 {
            let at = HAND[i as usize];
            r.motion(i, (at.0, at.1 - 60.0), ms(50));
        }
        r.up(1, ms(60));
        for i in [0, 2, 3] {
            let at = HAND[i as usize];
            r.motion(i, (at.0, at.1 - 100.0), ms(70));
        }
        assert_eq!(r.down(1, (450.0, 100.0), ms(80)), Action::Swallow);
        for i in 0..4 {
            let at = HAND[i as usize];
            assert_eq!(r.motion(i, (at.0, at.1 - 150.0), ms(90)), Action::Swallow);
        }
        assert_eq!(lift_hand(&mut r), launcher);
    }

    #[test]
    fn pinches_can_do_other_things_or_nothing() {
        let quit = "[[gesture]]\nfingers = 4\npinch = 'in'\naction = 'quit'";
        let mut r = hand(quit);
        assert_eq!(spread(&mut r, PINCH_IN), []);
        assert_eq!(lift_hand(&mut r), Action::Trigger(Command::Quit));
        let mut r = hand(quit);
        spread(&mut r, PINCH_IN);
        for (i, at) in (0..).zip(HAND) {
            r.motion(i, at, ms(450));
        }
        assert_eq!(lift_hand(&mut r), Action::Swallow);

        let mut r = hand("[[gesture]]\nfingers = 4\npinch = 'in'\naction = 'none'");
        assert_eq!(spread(&mut r, PINCH_IN), []);
        assert_eq!(lift_hand(&mut r), Action::Swallow);
        assert_eq!(r.take_report().unwrap(), "4 fingers, pinch in: no action");
    }

    #[test]
    fn two_finger_pinches_need_a_region_and_go_to_the_app_otherwise() {
        let region = "[[region]]\nname = 'r'\nx = 0\ny = 0\nwidth = 50\nheight = 100
            [[gesture]]\nfingers = 2\npinch = 'out'\nregion = 'r'\naction = 'float'";
        let pinch = |r: &mut Recognizer<u32>, y: f64, by: f64| {
            r.down(0, (200.0, y), ms(0));
            r.down(1, (300.0, y), ms(10));
            r.motion(0, (200.0 - by, y), ms(20));
            r.motion(1, (300.0 + by, y), ms(30))
        };
        let mut r = with(region);
        assert_eq!(pinch(&mut r, 300.0, 40.0), Action::Swallow);
        r.up(0, ms(40));
        assert_eq!(r.up(1, ms(50)), Action::Trigger(Command::Float));
        assert_eq!(pinch(&mut with(region), 300.0, -40.0), Action::Release);
        // At an edge with other gestures, the app gets it as soon as it is a pinch.
        assert_eq!(pinch(&mut with(""), 595.0, 40.0), Action::Release);
        assert_eq!(pinch(&mut with(""), 300.0, 40.0), Action::Forward);
    }

    #[test]
    fn touchpad_pinches() {
        let mut r = recognizer();
        r.touchpad_begin(4, true, ms(0));
        assert_eq!(r.touchpad_pinch(0.9, ms(10)), Action::Swallow);
        let begin = Action::PinchBegin(Pinch::In);
        assert_eq!(r.touchpad_pinch(0.75, ms(20)), begin);
        assert_eq!(r.touchpad_pinch(0.3, ms(30)), Action::PinchUpdate(1.0));
        assert_eq!(r.touchpad_end(false, ms(40)), Action::PinchEnd(true));

        r.touchpad_begin(4, true, ms(100));
        r.touchpad_pinch(1.5, ms(110));
        assert_eq!(r.reset(), Action::PinchEnd(false));
        // Three fingers have no pinch.
        r.touchpad_begin(3, true, ms(200));
        assert_eq!(r.touchpad_pinch(0.5, ms(210)), Action::Swallow);
        assert_eq!(r.touchpad_end(false, ms(220)), Action::Swallow);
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
