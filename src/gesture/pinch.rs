//! Fingers that get closer to their middle, or further from it.

use std::hash::Hash;

use super::{ContinuousKind, GestureEvent, GesturePhase, Phase, Recognizer};
use crate::config::{ActionKind, Command, Pinch, Trigger};

/// How much closer to their middle, or further from it, fingers have to get on average before
/// they pinch.
pub(super) const PINCH_SLOP: f64 = 20.0;
/// Pinching to this size, or spreading by as much, goes all the way to the overview or back.
const PINCH_SIZE: f64 = 0.5;
/// Part of that way after which it goes on by itself.
const PINCH_ENOUGH: f64 = 0.3;

impl<S: Copy + Eq + Hash> Recognizer<S> {
    pub(super) fn is_pinch(&self, slop: f64) -> bool {
        self.spread.abs() >= slop && self.was_apart && self.is_apart()
    }

    pub(super) fn pinch(&self) -> Pinch {
        if self.spread < 0.0 {
            Pinch::In
        } else {
            Pinch::Out
        }
    }

    pub(super) fn pinch_command(&self) -> Option<&Command> {
        let pinch = Trigger::Pinch(self.pinch());
        self.gestures.find(self.most, pinch, &self.places)
    }

    /// Start a pinch if the fingers clearly make one that does something.
    pub(super) fn try_pinch(&mut self) -> Option<GestureEvent> {
        if !self.is_pinch(PINCH_SLOP) {
            return None;
        }
        let command = self.pinch_command()?.clone();
        Some(self.begin_pinch(&command))
    }

    pub(super) fn begin_pinch(&mut self, command: &Command) -> GestureEvent {
        let pinch = self.pinch();
        self.report = Some(self.describe(pinch_name(pinch), Some(command)));
        if *command != Command::Action(ActionKind::Overview) {
            self.phase = Phase::Pinched(pinch);
            return GestureEvent::Swallow;
        }
        // Measure from here so that nothing jumps.
        let origin = self.zoom;
        self.phase = Phase::Pinching { pinch, origin };
        GestureEvent::continuous(
            ContinuousKind::Pinch(pinch),
            GesturePhase::Begin { anchor: None },
        )
    }

    pub(super) fn pinch_progress(&self, pinch: Pinch, origin: f64) -> f64 {
        let part = (self.zoom / origin).ln() / PINCH_SIZE.ln();
        let part = match pinch {
            Pinch::In => part,
            Pinch::Out => -part,
        };
        part.clamp(0.0, 1.0)
    }

    pub(super) fn end_pinch(&self, pinch: Pinch, origin: f64) -> GestureEvent {
        GestureEvent::continuous(
            ContinuousKind::Pinch(pinch),
            GesturePhase::End {
                velocity: 0.0,
                commit: self.pinch_progress(pinch, origin) >= PINCH_ENOUGH,
            },
        )
    }

    /// The fingers lifted after a pinch, unless they took it back before.
    pub(super) fn pinched(&self, pinch: Pinch) -> GestureEvent {
        if self.spread.abs() < PINCH_SLOP || self.pinch() != pinch {
            return GestureEvent::Swallow;
        }
        let command = self.pinch_command();
        command.map_or(GestureEvent::Swallow, |c| GestureEvent::Trigger(c.clone()))
    }
}

pub(super) fn pinch_name(pinch: Pinch) -> &'static str {
    match pinch {
        Pinch::In => "pinch in",
        Pinch::Out => "pinch out",
    }
}
