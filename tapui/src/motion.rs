//! A spring that does not bounce, for the bar itself. The strip has a livelier one, in tapwm.

use std::time::Duration;

const STIFFNESS: f64 = 400.0;
const DAMPING: f64 = 40.0;
/// It is worked out in steps no longer than this, in seconds.
const STEP: f64 = 0.004;
/// A pause between frames counts as no more than this.
const LONGEST_FRAME: Duration = Duration::from_millis(40);

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spring {
    pub now: f64,
    pub to: f64,
    velocity: f64,
}

impl Spring {
    pub fn is_moving(&self) -> bool {
        self.now != self.to
    }

    pub fn jump(&mut self, to: f64) {
        *self = Self {
            now: to,
            to,
            velocity: 0.0,
        };
    }

    /// `close` is a distance too small to see. `pace` below 1 is slower.
    pub fn tick(&mut self, passed: Duration, pace: f64, close: f64) {
        if !self.is_moving() {
            return;
        }
        let passed = passed.min(LONGEST_FRAME).as_secs_f64() * pace;
        let steps = (passed / STEP).ceil();
        for _ in 0..steps as usize {
            let step = passed / steps;
            self.velocity += ((self.to - self.now) * STIFFNESS - self.velocity * DAMPING) * step;
            self.now += self.velocity * step;
        }
        if (self.to - self.now).abs() < close && self.velocity.abs() < 20.0 * close {
            self.jump(self.to);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_arrives_without_going_too_far() {
        let mut spring = Spring {
            to: 1.0,
            ..Spring::default()
        };
        let mut frames = 0;
        while spring.is_moving() {
            spring.tick(Duration::from_millis(16), 1.0, 0.002);
            assert!(spring.now < 1.002);
            frames += 1;
        }
        assert!((10..40).contains(&frames), "{frames}");
        assert_eq!(spring.now, 1.0);
    }
}
