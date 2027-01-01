//! What every surface needs to follow one finger and to scroll a list with it.

use std::time::Duration;

use crate::{duration_from_millis, DragGate, Momentum, VelocityTracker2D, SLOP};

/// A finger that is down, with what it holds on to. Times are in milliseconds, as Wayland
/// events have them.
#[derive(Debug, Clone)]
pub struct Finger<G> {
    id: i32,
    pub gate: DragGate,
    pub grab: G,
    trail: VelocityTracker2D,
}

impl<G> Finger<G> {
    pub fn new(id: i32, pos: (f64, f64), at: f64, grab: G) -> Self {
        Self::with_slop(id, pos, at, SLOP, grab)
    }

    pub fn with_slop(id: i32, pos: (f64, f64), at: f64, slop: f64, grab: G) -> Self {
        let mut trail = VelocityTracker2D::new();
        trail.push(duration_from_millis(at), pos);
        Self {
            id,
            gate: DragGate::new(pos, slop),
            grab,
            trail,
        }
    }

    pub const fn id(&self) -> i32 {
        self.id
    }

    /// The finger in `slot` moved, if it is the one with this `id`.
    pub fn track(slot: &mut Option<Self>, id: i32, pos: (f64, f64), at: f64) -> Option<&mut Self> {
        let finger = slot.as_mut().filter(|finger| finger.id == id)?;
        finger.trail.push(duration_from_millis(at), pos);
        Some(finger)
    }

    /// Take the finger out of `slot` if it is the one with this `id`, with its speed in pixels
    /// per second.
    pub fn lift(slot: &mut Option<Self>, id: i32, at: f64) -> Option<(Self, (f64, f64))> {
        let finger = slot.take_if(|finger| finger.id == id)?;
        let speed = finger.trail.velocity(duration_from_millis(at));
        Some((finger, speed))
    }
}

/// How far a list is scrolled, which goes on for a moment after a finger lets go. `most` is how
/// far it can go.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Scroller {
    offset: f64,
    momentum: Momentum,
}

impl Scroller {
    pub const fn new(friction: f64) -> Self {
        Self {
            offset: 0.0,
            momentum: Momentum::new(friction),
        }
    }

    pub const fn offset(&self) -> f64 {
        self.offset
    }

    /// Returns whether it moved.
    pub fn scroll_to(&mut self, offset: f64, most: f64) -> bool {
        let to = offset.clamp(0.0, most.max(0.0));
        std::mem::replace(&mut self.offset, to) != to
    }

    /// Back to the start, and stay there.
    pub fn reset(&mut self) {
        self.offset = 0.0;
        self.momentum.stop();
    }

    /// A finger landed on it. Returns whether it was still moving.
    pub fn catch(&mut self) -> bool {
        self.momentum.stop() != 0.0
    }

    /// A finger let go at this speed, which the list goes against.
    pub fn release(&mut self, finger_speed: f64) {
        self.momentum.speed = -finger_speed;
    }

    pub const fn is_coasting(&self) -> bool {
        self.momentum.is_moving()
    }

    pub fn coast(&mut self, most: f64, passed: Duration) {
        self.offset = self.momentum.step(self.offset, most, passed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_finger_moves_and_lifts() {
        let mut slot = Some(Finger::new(1, (5.0, 5.0), 0.0, ()));
        assert!(Finger::track(&mut slot, 2, (9.0, 9.0), 10.0).is_none());
        assert!(Finger::lift(&mut slot, 2, 10.0).is_none());
        let finger = Finger::track(&mut slot, 1, (25.0, 5.0), 10.0);
        assert_eq!(
            finger.map(|finger| finger.gate.delta((25.0, 5.0)).0),
            Some(20.0)
        );
        let (_, speed) = Finger::lift(&mut slot, 1, 20.0).unwrap();
        assert_eq!(speed, (1000.0, 0.0));
        assert!(slot.is_none());
    }

    #[test]
    fn lists_stay_in_bounds_and_coast_until_caught() {
        let mut list = Scroller::new(3.0);
        assert!(list.scroll_to(900.0, 500.0));
        assert_eq!(list.offset(), 500.0);
        assert!(!list.scroll_to(700.0, 500.0));
        // Shorter than what shows of it.
        assert!(list.scroll_to(10.0, -20.0));
        assert_eq!(list.offset(), 0.0);

        list.release(-600.0);
        list.coast(500.0, Duration::from_millis(16));
        assert!(list.offset() > 0.0 && list.is_coasting());
        assert!(list.catch());
        assert!(!list.catch());
        list.reset();
        assert_eq!(list, Scroller::new(3.0));
    }
}
