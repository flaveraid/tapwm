//! Shared touch constants, velocity tracking, drag gating, and momentum physics.

use std::{collections::VecDeque, time::Duration};

/// Standard movement in logical pixels before a press becomes a drag or scroll.
pub const SLOP: f64 = 10.0;
/// Movement in logical pixels before held fingers decide on an edge or region gesture.
pub const EDGE_SLOP: f64 = 16.0;
/// Release velocity is measured over this tail of the gesture.
pub const VELOCITY_WINDOW: Duration = Duration::from_millis(80);
/// Short hold before releasing held edge/region touches to the app.
pub const HOLD_SHORT: Duration = Duration::from_millis(250);
/// Context hold for long-press menus and dragging items.
pub const HOLD_CONTEXT: Duration = Duration::from_millis(450);
/// Long hold for destructive power menu actions.
pub const HOLD_DESTRUCTIVE: Duration = Duration::from_millis(900);
/// Speed in pixels per second below which coasting stops.
pub const COAST_STOP: f64 = 12.0;
/// Longest frame step applied to momentum/coasting physics.
pub const MAX_DT: Duration = Duration::from_millis(40);

/// Convert milliseconds (for example from Wayland timestamps) into a `Duration`
/// without losing precision on integer milliseconds.
pub fn duration_from_millis(ms: f64) -> Duration {
    if !ms.is_finite() || ms <= 0.0 {
        return if ms.is_sign_positive() && ms.is_infinite() {
            Duration::MAX
        } else {
            Duration::ZERO
        };
    }
    let nanos = ms * 1_000_000.0;
    if nanos >= u64::MAX as f64 {
        Duration::try_from_secs_f64(ms / 1000.0).unwrap_or(Duration::MAX)
    } else {
        Duration::from_nanos(nanos.round() as u64)
    }
}

/// Recent 1D position samples for release velocity in units per second.
#[derive(Debug, Clone)]
pub struct VelocityTracker {
    samples: VecDeque<(Duration, f64)>,
    window: Duration,
}

impl Default for VelocityTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl VelocityTracker {
    pub const fn new() -> Self {
        Self::with_window(VELOCITY_WINDOW)
    }

    pub const fn with_window(window: Duration) -> Self {
        Self {
            samples: VecDeque::new(),
            window,
        }
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    pub fn reset(&mut self, time: Duration, value: f64) {
        self.samples.clear();
        self.samples.push_back((time, value));
    }

    pub fn push(&mut self, time: Duration, value: f64) {
        self.samples.push_back((time, value));
        while self
            .samples
            .front()
            .is_some_and(|(t, _)| time.saturating_sub(*t) > self.window)
        {
            self.samples.pop_front();
        }
    }

    /// Velocity in units per second at `now`, or `0.0` if no sample falls within the window
    /// or `now` does not exceed the oldest recent sample.
    pub fn velocity(&self, now: Duration) -> f64 {
        self.velocity_with_min_dt(now, Duration::ZERO)
    }

    /// Like [`Self::velocity`], clamping the elapsed denominator to at least `min_dt`.
    pub fn velocity_with_min_dt(&self, now: Duration, min_dt: Duration) -> f64 {
        let first = self
            .samples
            .iter()
            .find(|(t, _)| now.saturating_sub(*t) <= self.window);
        match (first, self.samples.back()) {
            (Some((t0, x0)), Some((_, x1))) if now > *t0 => {
                let dt = (now - *t0).max(min_dt).as_secs_f64();
                (x1 - x0) / dt
            }
            _ => 0.0,
        }
    }
}

/// Recent 2D position samples for release velocity in units per second.
#[derive(Debug, Clone)]
pub struct VelocityTracker2D {
    samples: VecDeque<(Duration, f64, f64)>,
    window: Duration,
}

impl Default for VelocityTracker2D {
    fn default() -> Self {
        Self::new()
    }
}

impl VelocityTracker2D {
    pub const fn new() -> Self {
        Self::with_window(VELOCITY_WINDOW)
    }

    pub const fn with_window(window: Duration) -> Self {
        Self {
            samples: VecDeque::new(),
            window,
        }
    }

    pub fn reset(&mut self, time: Duration, pos: (f64, f64)) {
        self.samples.clear();
        self.samples.push_back((time, pos.0, pos.1));
    }

    pub fn push(&mut self, time: Duration, pos: (f64, f64)) {
        self.samples.push_back((time, pos.0, pos.1));
        while self
            .samples
            .front()
            .is_some_and(|(t, _, _)| time.saturating_sub(*t) > self.window)
        {
            self.samples.pop_front();
        }
    }

    /// Shift all stored samples by `delta` when the surface coordinate origin moves mid-touch.
    pub fn shift(&mut self, delta: (f64, f64)) {
        for (_, x, y) in &mut self.samples {
            *x += delta.0;
            *y += delta.1;
        }
    }

    /// Velocity in units per second at `now`, or `(0.0, 0.0)` if no sample falls within the
    /// window or `now` does not exceed the oldest recent sample.
    pub fn velocity(&self, now: Duration) -> (f64, f64) {
        let first = self
            .samples
            .iter()
            .find(|(t, _, _)| now.saturating_sub(*t) <= self.window);
        match (first, self.samples.back()) {
            (Some((t0, x0, y0)), Some((_, x1, y1))) if now > *t0 => {
                let dt = (now - *t0).as_secs_f64();
                ((x1 - x0) / dt, (y1 - y0) / dt)
            }
            _ => (0.0, 0.0),
        }
    }
}

/// Primary drag axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

impl Axis {
    /// Dominant axis for a delta. Ties resolve to [`Axis::Vertical`].
    pub fn from_delta(dx: f64, dy: f64) -> Self {
        if dx.abs() > dy.abs() {
            Self::Horizontal
        } else {
            Self::Vertical
        }
    }
}

/// Tracks whether a touch has moved past its slop threshold and locked to an axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DragGate {
    origin: (f64, f64),
    slop: f64,
    axis: Option<Axis>,
}

impl DragGate {
    pub const fn new(origin: (f64, f64), slop: f64) -> Self {
        Self {
            origin,
            slop,
            axis: None,
        }
    }

    pub const fn standard(origin: (f64, f64)) -> Self {
        Self::new(origin, SLOP)
    }

    pub const fn origin(&self) -> (f64, f64) {
        self.origin
    }

    pub fn reset(&mut self, origin: (f64, f64)) {
        self.origin = origin;
        self.axis = None;
    }

    /// Shift the drag origin without clearing the locked axis.
    pub fn set_origin(&mut self, origin: (f64, f64)) {
        self.origin = origin;
    }

    pub const fn is_dragging(&self) -> bool {
        self.axis.is_some()
    }

    pub const fn axis(&self) -> Option<Axis> {
        self.axis
    }

    pub fn delta(&self, pos: (f64, f64)) -> (f64, f64) {
        (pos.0 - self.origin.0, pos.1 - self.origin.1)
    }

    /// Update with `pos`, locking the axis the first time distance exceeds `slop`.
    pub fn update(&mut self, pos: (f64, f64)) -> Option<Axis> {
        if let Some(axis) = self.axis {
            return Some(axis);
        }
        let (dx, dy) = self.delta(pos);
        if dx.hypot(dy) > self.slop {
            self.axis = Some(Axis::from_delta(dx, dy));
        }
        self.axis
    }
}

/// Exponential decay coasting for scrollable lists.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Momentum {
    pub speed: f64,
    pub friction: f64,
    pub stop_speed: f64,
}

impl Default for Momentum {
    fn default() -> Self {
        Self::new(3.0)
    }
}

impl Momentum {
    pub const fn new(friction: f64) -> Self {
        Self {
            speed: 0.0,
            friction,
            stop_speed: COAST_STOP,
        }
    }

    pub const fn is_moving(&self) -> bool {
        self.speed != 0.0
    }

    pub fn stop(&mut self) -> f64 {
        std::mem::take(&mut self.speed)
    }

    /// Advance speed by `dt` (clamped to [`MAX_DT`]), returning the displacement for this step.
    pub fn tick(&mut self, dt: Duration) -> f64 {
        let dt = dt.min(MAX_DT).as_secs_f64();
        let delta = self.speed * dt;
        self.speed *= (-self.friction * dt).exp();
        if self.speed.abs() < self.stop_speed {
            self.speed = 0.0;
        }
        delta
    }

    /// Advance `scroll` clamped to `0.0..=max`, stopping on contact with either bound
    /// or once speed drops below `stop_speed`.
    pub fn step(&mut self, scroll: f64, max: f64, dt: Duration) -> f64 {
        let wanted = scroll + self.tick(dt);
        let clamped = wanted.clamp(0.0, max.max(0.0));
        if clamped != wanted {
            self.speed = 0.0;
        }
        clamped
    }
}

/// Damped spring integrated with fixed-cap Euler substeps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub value: f64,
    pub target: f64,
    pub velocity: f64,
    pub stiffness: f64,
    pub damping: f64,
    pub max_step: f64,
}

impl Spring {
    pub const fn new(stiffness: f64, damping: f64, max_step: f64) -> Self {
        Self {
            value: 0.0,
            target: 0.0,
            velocity: 0.0,
            stiffness,
            damping,
            max_step,
        }
    }

    pub fn is_moving(&self) -> bool {
        self.value != self.target
    }

    pub fn jump(&mut self, target: f64) {
        self.value = target;
        self.target = target;
        self.velocity = 0.0;
    }

    /// Number of equal substeps and step duration (seconds) for `passed_secs`.
    pub fn substeps(passed_secs: f64, max_step: f64) -> (usize, f64) {
        if passed_secs <= 0.0 {
            return (0, 0.0);
        }
        let steps = (passed_secs / max_step).ceil();
        (steps as usize, passed_secs / steps)
    }

    /// Advance by one Euler substep in seconds.
    pub fn step_euler(&mut self, step: f64) {
        self.velocity +=
            ((self.target - self.value) * self.stiffness - self.velocity * self.damping) * step;
        self.value += self.velocity * step;
    }

    /// Integrate across `passed_secs` using substeps capped at `self.max_step`.
    pub fn advance_secs(&mut self, passed_secs: f64) {
        let (steps, step) = Self::substeps(passed_secs, self.max_step);
        for _ in 0..steps {
            self.step_euler(step);
        }
    }

    /// Integrate across `passed` clamped to [`MAX_DT`].
    pub fn tick(&mut self, passed: Duration) {
        self.advance_secs(passed.min(MAX_DT).as_secs_f64());
    }

    pub fn is_settled(&self, pos_tol: f64, vel_tol: f64) -> bool {
        (self.target - self.value).abs() < pos_tol && self.velocity.abs() < vel_tol
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn duration_conversion_handles_boundaries() {
        assert_eq!(duration_from_millis(-5.0), Duration::ZERO);
        assert_eq!(duration_from_millis(f64::NAN), Duration::ZERO);
        assert_eq!(duration_from_millis(f64::INFINITY), Duration::MAX);
        assert_eq!(duration_from_millis(280.0), ms(280));
        assert_eq!(
            duration_from_millis(280.0) - duration_from_millis(200.0),
            ms(80)
        );
    }

    #[test]
    fn velocity_tracker_damps_pauses_and_expires_old_samples() {
        let mut tracker = VelocityTracker::new();
        tracker.push(ms(200), 0.0);
        tracker.push(ms(210), 30.0);
        tracker.push(ms(220), 60.0);

        assert!((tracker.velocity(ms(220)) - 3000.0).abs() < 1e-6);
        // Pause within VELOCITY_WINDOW damps velocity using `now - t0`.
        assert!((tracker.velocity(ms(280)) - 750.0).abs() < 1e-6);
        // Pause past VELOCITY_WINDOW drops velocity to zero.
        assert_eq!(tracker.velocity(ms(301)), 0.0);
        // Same timestamp yields zero instead of infinity.
        tracker.reset(ms(10), 5.0);
        assert_eq!(tracker.velocity(ms(10)), 0.0);
        // min_dt caps spikes from very closely spaced events.
        tracker.push(ms(12), 13.0);
        assert!((tracker.velocity_with_min_dt(ms(12), ms(8)) - 1000.0).abs() < 1e-6);
    }

    #[test]
    fn velocity_tracker_2d_tracks_both_axes() {
        let mut tracker = VelocityTracker2D::new();
        tracker.reset(ms(0), (10.0, 20.0));
        tracker.push(ms(20), (30.0, 10.0));
        tracker.push(ms(40), (50.0, 0.0));
        let (vx, vy) = tracker.velocity(ms(40));
        assert!((vx - 1000.0).abs() < 1e-6);
        assert!((vy + 500.0).abs() < 1e-6);
        tracker.shift((0.0, 200.0));
        tracker.push(ms(60), (70.0, 190.0));
        let (vx, vy) = tracker.velocity(ms(60));
        assert!((vx - 1000.0).abs() < 1e-6);
        assert!((vy + 500.0).abs() < 1e-6);
        assert_eq!(tracker.velocity(ms(200)), (0.0, 0.0));
    }

    #[test]
    fn drag_gate_locks_axis_after_slop() {
        let mut gate = DragGate::standard((10.0, 20.0));
        assert_eq!(gate.update((16.0, 26.0)), None);
        assert!(!gate.is_dragging());
        assert_eq!(gate.update((25.0, 22.0)), Some(Axis::Horizontal));
        assert!(gate.is_dragging());
        // Once locked, moving vertically keeps Horizontal.
        assert_eq!(gate.update((25.0, 200.0)), Some(Axis::Horizontal));
        gate.reset((0.0, 0.0));
        assert!(!gate.is_dragging());
        assert_eq!(gate.axis(), None);
        // Diagonal tie resolves to Vertical.
        assert_eq!(gate.update((10.0, 10.0)), Some(Axis::Vertical));
    }

    #[test]
    fn momentum_decays_clamps_and_stops() {
        let mut m = Momentum::new(3.0);
        m.speed = 600.0;
        let next = m.step(10.0, 500.0, ms(16));
        assert!(next > 10.0 && m.speed < 600.0 && m.is_moving());

        // MAX_DT caps large frame deltas.
        let mut a = Momentum::new(3.0);
        let mut b = Momentum::new(3.0);
        a.speed = 400.0;
        b.speed = 400.0;
        assert_eq!(a.step(0.0, 1000.0, ms(40)), b.step(0.0, 1000.0, ms(500)));

        // Hitting a bound stops momentum.
        let mut wall = Momentum::new(3.0);
        wall.speed = 500.0;
        assert_eq!(wall.step(95.0, 100.0, ms(40)), 100.0);
        assert!(!wall.is_moving());

        // Dropping below stop_speed stops momentum.
        let mut slow = Momentum::new(3.0);
        slow.speed = COAST_STOP - 1.0;
        slow.tick(ms(16));
        assert!(!slow.is_moving());
    }

    #[test]
    fn spring_converges_and_clamps_dt() {
        let mut a = Spring::new(400.0, 40.0, 0.004);
        let mut b = Spring::new(400.0, 40.0, 0.004);
        a.target = 1.0;
        b.target = 1.0;
        a.tick(ms(40));
        b.tick(ms(500));
        assert_eq!(a, b);
        for _ in 0..60 {
            a.tick(ms(16));
        }
        assert!(a.is_settled(0.002, 0.04));
        a.jump(1.0);
        assert!(!a.is_moving());
    }
}
