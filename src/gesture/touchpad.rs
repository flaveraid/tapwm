//! Gestures on a touchpad, which tells how far the fingers went together but not where they are.

use std::{hash::Hash, time::Duration};

use super::{ContinuousKind, GestureEvent, GesturePhase, Phase, Position, Recognizer, Source};

/// Fingers on a touchpad count as this far from their middle, which it does not tell.
const TOUCHPAD_REACH: f64 = 100.0;
/// Fingers on a touchpad that begin to move make a new gesture there. When that comes this soon,
/// it goes on with what they held.
const RESUME: Duration = Duration::from_millis(100);

impl<S: Copy + Eq + Hash> Recognizer<S> {
    /// Whether this many fingers are for the compositor and not for the app.
    pub fn takes_touchpad(&self, fingers: usize) -> bool {
        debug_assert_eq!(self.source, Source::Touchpad);
        self.gestures.uses_touchpad(fingers)
    }

    /// Fingers landed on a touchpad, which reports a movement for all of them
    /// together and not where each one is. `moving` is false while they rest.
    pub fn touchpad_begin(&mut self, fingers: usize, moving: bool, time: Duration) -> GestureEvent {
        debug_assert_eq!(self.source, Source::Touchpad);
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
            return GestureEvent::continuous(
                ContinuousKind::Previews,
                GesturePhase::Begin { anchor: None },
            );
        }
        GestureEvent::Swallow
    }

    /// How large a pinch on a touchpad is, compared to when the fingers landed. The touchpad
    /// tells swipes and pinches apart by itself.
    pub fn touchpad_pinch(&mut self, zoom: f64, time: Duration) -> GestureEvent {
        debug_assert_eq!(self.source, Source::Touchpad);
        self.zoom = zoom.max(0.01);
        self.spread = (self.zoom - 1.0) * TOUCHPAD_REACH;
        self.was_apart = true;
        match self.phase {
            Phase::Captured => self.try_pinch().unwrap_or(GestureEvent::Swallow),
            Phase::Pinching { .. } => self.moved(time),
            _ => GestureEvent::Swallow,
        }
    }

    pub fn touchpad_motion(&mut self, delta: Position, time: Duration) -> GestureEvent {
        debug_assert_eq!(self.source, Source::Touchpad);
        self.travel.0 += delta.0;
        self.travel.1 += delta.1;
        match self.phase {
            Phase::Forwarding => GestureEvent::Swallow,
            _ => self.moved(time),
        }
    }

    /// The fingers lifted. `cancelled` means it became some other gesture.
    pub fn touchpad_end(&mut self, cancelled: bool, time: Duration) -> GestureEvent {
        debug_assert_eq!(self.source, Source::Touchpad);
        let phase = std::mem::replace(&mut self.phase, Phase::Forwarding);
        if !matches!(phase, Phase::Previewing { .. }) {
            self.paused = None;
        }
        match phase {
            // Lifting the fingers unevenly counts as cancelled too, so let the
            // windows go on from where they are.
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
            Phase::Previewing { .. } => {
                self.paused = cancelled.then_some((time, self.most));
                GestureEvent::continuous(
                    ContinuousKind::Previews,
                    GesturePhase::End {
                        velocity: 0.0,
                        commit: true,
                    },
                )
            }
            Phase::Pinching { pinch, origin } => self.end_pinch(pinch, origin),
            Phase::Pinched(pinch) if !cancelled => self.pinched(pinch),
            Phase::Captured if !cancelled => self.finished(time).unwrap_or(GestureEvent::Swallow),
            _ => GestureEvent::Swallow,
        }
    }
}
