//! Scroll position and momentum.

use super::*;

/// The part of its speed that a page loses in a second.
const FRICTION: f64 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scroll {
    pub at: f64,
    pub(super) momentum: Momentum,
    /// How far it can go.
    pub(super) most: f64,
}

impl Default for Scroll {
    fn default() -> Self {
        Self {
            at: 0.0,
            momentum: Momentum::new(FRICTION),
            most: 0.0,
        }
    }
}

impl Scroll {
    pub(super) fn set_most(&mut self, most: f64) {
        self.most = most.max(0.0);
        self.go(self.at);
    }

    pub(super) fn go(&mut self, to: f64) {
        self.at = to.clamp(0.0, self.most);
        if self.at != to {
            self.momentum.stop();
        }
    }

    pub(super) fn tick(&mut self, passed: Duration) {
        self.at = self.momentum.step(self.at, self.most, passed);
    }
}
