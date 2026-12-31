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

mod pinch;
mod touchpad;

use std::{collections::HashMap, hash::Hash, time::Duration};

use tap_gesture::VelocityTracker;

use crate::config::{ActionKind, Command, Direction, Edge, Gestures, Pinch, Place, Trigger};
use pinch::{pinch_name, PINCH_SLOP};

/// Fingers needed for the compositor to take over anywhere on the screen.
const FINGERS: usize = 3;
/// Movement in logical pixels before the windows start to follow.
const SLOP: f64 = 8.0;
/// Movement before deciding whether held fingers are making a gesture.
const HOLD_SLOP: f64 = tap_gesture::EDGE_SLOP;
/// Distance a swipe has to cover, unless it scrolls.
const SWIPE_DISTANCE: f64 = 60.0;
/// In a swipe, no finger goes less than this part of the way that all go on average.
const LAG: f64 = 0.4;
/// Once a swipe has opened the overview, the fingers turn to the side when they go this far
/// mostly sideways.
const TURN: f64 = 24.0;
/// A tap is shorter than this, and no finger strays further than this.
const TAP_TIME: Duration = Duration::from_millis(300);
const TAP_WANDER: f64 = 24.0;
/// Fingers resting at an edge go to the app after this long.
pub const HOLD_TIME: Duration = tap_gesture::HOLD_SHORT;
/// Three or four fingers that stay in place for this long make a gesture of their own.
pub const LONG_HOLD: Duration = Duration::from_millis(400);

type Position = (f64, f64);

/// Which continuous compositor gesture is in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuousKind {
    Scroll,
    PullPanel,
    Previews,
    Pinch(Pinch),
}

/// Lifecycle phase of a continuous gesture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GesturePhase {
    /// Started. `anchor` is the horizontal position in logical pixels, if known.
    Begin { anchor: Option<f64> },
    /// Progress along the gesture: pixels for scroll/pull/previews, 0..=1 for pinch.
    Update(f64),
    /// Finished normally. `velocity` is pixels per second; `commit` tells pinches
    /// whether they moved far enough.
    End { velocity: f64, commit: bool },
    /// Aborted by device reset or cancellation.
    Cancel,
}

/// What to do with a touch event.
#[derive(Debug, Clone, PartialEq)]
pub enum GestureEvent {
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
    /// A gesture that tracks the fingers as they move.
    Continuous(ContinuousKind, GesturePhase),
}

impl GestureEvent {
    const fn continuous(kind: ContinuousKind, phase: GesturePhase) -> Self {
        Self::Continuous(kind, phase)
    }
}

/// Input device feeding a [`Recognizer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Touchscreen,
    Touchpad,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Forwarding,
    /// Might be an edge or region gesture. The app has not been told.
    Held,
    /// Started on the bar and forwarded immediately so taps and slides have zero delay,
    /// while still watching for edge/region swipes or a third finger.
    Shadow,
    /// The compositor owns the fingers but does not know the gesture yet.
    Captured,
    /// A swipe has opened the overview or left it. The same fingers can go on to scroll.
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
    source: Source,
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
    history: VelocityTracker,
}

impl<S: Copy + Eq + Hash> Recognizer<S> {
    pub fn new(gestures: Gestures) -> Self {
        Self::with_source(gestures, Source::Touchscreen)
    }

    pub fn touchpad(gestures: Gestures) -> Self {
        Self::with_source(gestures, Source::Touchpad)
    }

    pub fn with_source(gestures: Gestures, source: Source) -> Self {
        Self {
            source,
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
            history: VelocityTracker::new(),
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

    pub fn down(&mut self, slot: S, pos: Position, time: Duration) -> GestureEvent {
        self.route_down(slot, pos, time, false, false)
    }

    /// Track a finger that landed on the bar without holding it back.
    ///
    /// When `extra_bottom` is true, the bar's resting strip counts as [`Edge::Bottom`] even if
    /// it is taller than `edge-size`.
    pub fn down_on_bar(
        &mut self,
        slot: S,
        pos: Position,
        time: Duration,
        extra_bottom: bool,
    ) -> GestureEvent {
        self.route_down(slot, pos, time, true, extra_bottom)
    }

    fn route_down(
        &mut self,
        slot: S,
        pos: Position,
        time: Duration,
        on_bar: bool,
        extra_bottom: bool,
    ) -> GestureEvent {
        debug_assert_eq!(self.source, Source::Touchscreen);
        self.record_down(slot, pos, time, extra_bottom);
        let count = self.fingers.len();
        match self.phase {
            Phase::Forwarding if count == 1 && self.gestures.may_start(1, &self.places) => {
                if on_bar {
                    self.phase = Phase::Shadow;
                    GestureEvent::Forward
                } else {
                    self.phase = Phase::Held;
                    GestureEvent::Hold
                }
            }
            Phase::Forwarding if count < FINGERS => GestureEvent::Forward,
            Phase::Forwarding | Phase::Shadow if count >= FINGERS => {
                self.capture();
                GestureEvent::TakeOver
            }
            Phase::Shadow if !self.gestures.may_start(count, &self.places) => {
                self.phase = Phase::Forwarding;
                GestureEvent::Forward
            }
            Phase::Forwarding | Phase::Shadow => GestureEvent::Forward,
            Phase::Held if count >= FINGERS => {
                self.capture();
                GestureEvent::Swallow
            }
            Phase::Held if !self.gestures.may_start(count, &self.places) => self.release(),
            Phase::Captured if count > 4 => {
                self.phase = Phase::Draining;
                GestureEvent::Swallow
            }
            _ => GestureEvent::Swallow,
        }
    }

    fn record_down(&mut self, slot: S, pos: Position, time: Duration, extra_bottom: bool) {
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
            if extra_bottom && !self.places.contains(&Place::Edge(Edge::Bottom)) {
                self.places.push(Place::Edge(Edge::Bottom));
            }
        }
    }

    pub fn motion(&mut self, slot: S, pos: Position, time: Duration) -> GestureEvent {
        debug_assert_eq!(self.source, Source::Touchscreen);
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
    fn moved(&mut self, time: Duration) -> GestureEvent {
        let (dx, dy) = self.travel;
        match self.phase {
            Phase::Forwarding => GestureEvent::Forward,
            Phase::Draining => GestureEvent::Swallow,
            Phase::Pinched(_) => GestureEvent::Swallow,
            Phase::Shadow if self.is_pinch(HOLD_SLOP) => {
                let Some(command) = self.pinch_command().cloned() else {
                    self.phase = Phase::Forwarding;
                    return GestureEvent::Forward;
                };
                self.begin_pinch(&command)
            }
            Phase::Shadow if dx.hypot(dy) < HOLD_SLOP => GestureEvent::Forward,
            Phase::Shadow if self.is_apart() && !self.was_apart => GestureEvent::Forward,
            Phase::Shadow => {
                let swipe = Trigger::Swipe(self.direction());
                let gesture = self.gestures.find(self.most, swipe, &self.places).is_some();
                if !gesture {
                    self.phase = Phase::Forwarding;
                    return GestureEvent::Forward;
                }
                self.phase = Phase::Captured;
                self.try_scroll(time)
            }
            Phase::Held if self.is_pinch(HOLD_SLOP) => {
                let Some(command) = self.pinch_command().cloned() else {
                    return self.release();
                };
                self.begin_pinch(&command)
            }
            Phase::Held if dx.hypot(dy) < HOLD_SLOP => GestureEvent::Swallow,
            // The others may be about to follow.
            Phase::Held if self.is_apart() && !self.was_apart => GestureEvent::Swallow,
            Phase::Held => {
                let swipe = Trigger::Swipe(self.direction());
                let gesture = self.gestures.find(self.most, swipe, &self.places).is_some();
                if !gesture {
                    return self.release();
                }
                self.phase = Phase::Captured;
                self.try_scroll(time)
            }
            Phase::Captured => self.try_pinch().unwrap_or_else(|| self.try_scroll(time)),
            Phase::Turning if dx.abs().max(dy.abs()) < TURN => GestureEvent::Swallow,
            Phase::Turning => {
                let action = if dx.abs() > dy.abs() {
                    self.try_scroll(time)
                } else {
                    GestureEvent::Swallow
                };
                if self.phase == Phase::Turning {
                    // However far they went down, only the latest bit counts.
                    self.travel = (0.0, 0.0);
                }
                action
            }
            Phase::Pinching { pinch, origin } => GestureEvent::continuous(
                ContinuousKind::Pinch(pinch),
                GesturePhase::Update(self.pinch_progress(pinch, origin)),
            ),
            Phase::Scrolling { origin } => {
                self.history.push(time, dx - origin);
                GestureEvent::continuous(ContinuousKind::Scroll, GesturePhase::Update(dx - origin))
            }
            Phase::Previewing { origin } => GestureEvent::continuous(
                ContinuousKind::Previews,
                GesturePhase::Update(dx - origin),
            ),
            Phase::Pulling { origin } => {
                self.history.push(time, dy - origin);
                GestureEvent::continuous(
                    ContinuousKind::PullPanel,
                    GesturePhase::Update(dy - origin),
                )
            }
        }
    }

    pub fn up(&mut self, slot: S, time: Duration) -> GestureEvent {
        debug_assert_eq!(self.source, Source::Touchscreen);
        let known = self.fingers.remove(&slot).is_some();
        let last = self.fingers.is_empty();
        if matches!(self.phase, Phase::Forwarding | Phase::Shadow) {
            if last {
                self.phase = Phase::Forwarding;
            }
            return if known {
                GestureEvent::Forward
            } else {
                GestureEvent::Swallow
            };
        }
        if !last {
            return GestureEvent::Swallow;
        }
        match std::mem::replace(&mut self.phase, Phase::Forwarding) {
            Phase::Scrolling { .. } => GestureEvent::continuous(
                ContinuousKind::Scroll,
                GesturePhase::End {
                    velocity: self.history.velocity(time),
                    commit: true,
                },
            ),
            Phase::Pulling { .. } => GestureEvent::continuous(
                ContinuousKind::PullPanel,
                GesturePhase::End {
                    velocity: self.history.velocity(time),
                    commit: true,
                },
            ),
            Phase::Previewing { .. } => GestureEvent::continuous(
                ContinuousKind::Previews,
                GesturePhase::End {
                    velocity: 0.0,
                    commit: true,
                },
            ),
            Phase::Pinching { pinch, origin } => self.end_pinch(pinch, origin),
            Phase::Pinched(pinch) => self.pinched(pinch),
            Phase::Held => self.finished(time).unwrap_or(GestureEvent::ReleaseTap),
            Phase::Captured => self.finished(time).unwrap_or(GestureEvent::Swallow),
            Phase::Forwarding | Phase::Shadow | Phase::Turning | Phase::Draining => {
                GestureEvent::Swallow
            }
        }
    }

    /// Whether a finger landing here would be held back at first.
    pub fn holds(&self, pos: Position) -> bool {
        self.gestures
            .may_start(1, &self.gestures.places(pos, self.screen))
    }

    /// Stop holding fingers back if they are still undecided.
    pub fn give_up(&mut self) -> GestureEvent {
        if self.phase == Phase::Held {
            self.release()
        } else {
            GestureEvent::Swallow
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
    pub fn held_still(&mut self) -> GestureEvent {
        let (dx, dy) = self.travel;
        let moves = dx.hypot(dy) >= SLOP || self.spread.abs() >= SLOP;
        // A lost finger may come back, but with one left they are lifting.
        let lifts = self.source == Source::Touchscreen && self.fingers.len() < 2;
        if !self.may_hold() || moves || lifts {
            return GestureEvent::Swallow;
        }
        let found = self.gestures.find(self.most, Trigger::Hold, &self.places);
        let Some(command) = found.cloned() else {
            return GestureEvent::Swallow;
        };
        self.report = Some(self.describe("hold", Some(&command)));
        if command != Command::Action(ActionKind::Previews) {
            self.phase = Phase::Draining;
            return GestureEvent::Trigger(command);
        }
        self.phase = Phase::Previewing { origin: dx };
        let anchor = (self.source == Source::Touchscreen && !self.fingers.is_empty()).then(|| {
            self.fingers
                .values()
                .map(|finger| finger.pos.0)
                .sum::<f64>()
                / self.fingers.len() as f64
        });
        GestureEvent::continuous(ContinuousKind::Previews, GesturePhase::Begin { anchor })
    }

    /// Whether the app is not getting the current touches.
    pub fn is_captured(&self) -> bool {
        !matches!(self.phase, Phase::Forwarding | Phase::Shadow)
    }

    /// Whether this finger is currently tracked by the recognizer.
    pub fn tracks(&self, slot: &S) -> bool {
        self.fingers.contains_key(slot)
    }

    /// Forget all fingers, for example when the touch device goes away.
    pub fn reset(&mut self) -> GestureEvent {
        self.fingers.clear();
        self.landed.clear();
        self.paused = None;
        match std::mem::replace(&mut self.phase, Phase::Forwarding) {
            Phase::Scrolling { .. } => {
                GestureEvent::continuous(ContinuousKind::Scroll, GesturePhase::Cancel)
            }
            Phase::Pulling { .. } => {
                GestureEvent::continuous(ContinuousKind::PullPanel, GesturePhase::Cancel)
            }
            Phase::Previewing { .. } => {
                GestureEvent::continuous(ContinuousKind::Previews, GesturePhase::Cancel)
            }
            Phase::Pinching { pinch, .. } => {
                GestureEvent::continuous(ContinuousKind::Pinch(pinch), GesturePhase::Cancel)
            }
            _ => GestureEvent::Swallow,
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

    /// The middle of the fingers of the last gesture, at the highest one, also once they have
    /// lifted. `None` on a touchpad.
    pub fn place(&self) -> Option<Position> {
        if self.source == Source::Touchpad {
            return None;
        }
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

    fn release(&mut self) -> GestureEvent {
        self.phase = Phase::Forwarding;
        GestureEvent::Release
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
    fn try_scroll(&mut self, time: Duration) -> GestureEvent {
        let (dx, dy) = self.travel;
        let direction = self.direction();
        if dx.abs().max(dy.abs()) < SLOP || dx.abs() == dy.abs() {
            return GestureEvent::Swallow;
        }
        let swipe = Trigger::Swipe(direction);
        let command = self.gestures.find(self.most, swipe, &self.places);
        let is_touchpad = self.source == Source::Touchpad;
        // Measure from here so that nothing jumps by the slop.
        let (phase, action) = match (command, direction) {
            // It opens before the fingers lift, so that they can go on in it.
            (Some(command @ Command::Action(ActionKind::Overview)), _)
                if self.phase == Phase::Captured && dx.hypot(dy) >= SWIPE_DISTANCE =>
            {
                (Phase::Turning, GestureEvent::Trigger(command.clone()))
            }
            (Some(Command::Action(ActionKind::Scroll)), Direction::Left | Direction::Right) => (
                Phase::Scrolling { origin: dx },
                GestureEvent::continuous(
                    ContinuousKind::Scroll,
                    GesturePhase::Begin { anchor: None },
                ),
            ),
            (Some(Command::Action(ActionKind::ControlPanel)), Direction::Down) => {
                let anchor = (!is_touchpad)
                    .then(|| self.landed.first().map(|(_, landed)| landed.0 + dx))
                    .flatten();
                (
                    Phase::Pulling { origin: dy },
                    GestureEvent::continuous(
                        ContinuousKind::PullPanel,
                        GesturePhase::Begin { anchor },
                    ),
                )
            }
            _ => return GestureEvent::Swallow,
        };
        let movement = format!("swipe {direction:?}").to_lowercase();
        self.report = Some(self.describe(&movement, command));
        self.phase = phase;
        if phase == Phase::Turning {
            self.travel = (0.0, 0.0);
        }
        self.history.reset(time, 0.0);
        action
    }

    /// The gesture that was made, now that all fingers have lifted.
    fn finished(&mut self, time: Duration) -> Option<GestureEvent> {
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
            Command::Action(ActionKind::Scroll) => None,
            command => Some(GestureEvent::Trigger(command.clone())),
        }
    }
}

#[cfg(test)]
mod tests;
