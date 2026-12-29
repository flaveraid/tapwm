//! What fingers and keys do on the lock screen. It is closed at first and shows the time, and
//! opens to show a field for the password.

use std::time::Duration;

use tap_gesture::DragGate;
use tapui::{keys::Key, motion::Spring};

use crate::{checker::Reply, secret::Secret};

/// It closes when nobody did anything for this long, and forgets what was typed.
const PATIENCE: Duration = Duration::from_secs(30);
/// Something is stuck if checking a password takes this long.
const LONGEST_CHECK: Duration = Duration::from_secs(60);
/// How far a finger moves to open or close it, and how far before it counts as moving.
const REACH: f64 = 220.0;
const SLOP: f64 = 12.0;
/// The part of the way that is enough.
const ENOUGH: f64 = 0.25;
/// Shaking the head at a wrong password.
const SHAKE: Duration = Duration::from_millis(420);
const SHAKE_WIDTH: f64 = 12.0;

const WRONG: &str = "Wrong password";
const BROKEN: &str = "The password could not be checked. Try again";
const CAPS_LOCK: &str = "Caps Lock is on";

/// What is below a finger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum On {
    Nothing,
    Eye,
    Enter,
}

struct Finger {
    id: i32,
    on: On,
    gate: DragGate,
    /// How open it was then.
    open: f64,
}

#[derive(Default)]
pub struct Gate {
    pub secret: Secret,
    /// From closed to open.
    pub open: Spring,
    finger: Option<Finger>,
    /// How long the password is that is being checked.
    busy: Option<usize>,
    /// What to say about the last one.
    said: String,
    is_caps_lock_on: bool,
    shaking_since: Option<Duration>,
    /// When something was last done.
    used: Duration,
    /// Something looks different.
    pub is_new: bool,
}

impl Gate {
    /// Whether there is a field to type in, or will be in a moment.
    pub fn is_open(&self) -> bool {
        self.open.to > 0.5
    }

    fn set_open(&mut self, open: bool) {
        self.is_new = true;
        self.open.to = if open { 1.0 } else { 0.0 };
        if !open {
            self.secret.clear();
            self.said.clear();
        }
    }

    pub fn count(&self) -> usize {
        self.busy.unwrap_or_else(|| self.secret.count())
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    pub fn has_finger(&self, id: i32) -> bool {
        self.finger.as_ref().is_some_and(|finger| finger.id == id)
    }

    pub fn is_on(&self, on: On) -> bool {
        self.finger.as_ref().is_some_and(|finger| finger.on == on)
    }

    pub fn note(&self) -> &str {
        match self.said.as_str() {
            "" if self.is_caps_lock_on => CAPS_LOCK,
            said => said,
        }
    }

    pub fn set_caps_lock(&mut self, on: bool) {
        self.is_new |= on != self.is_caps_lock_on;
        self.is_caps_lock_on = on;
    }

    // ---- Fingers and keys. These return true if the password is to be checked. ----

    pub fn down(&mut self, id: i32, on: On, y: f64, now: Duration) {
        self.touch(now);
        if self.finger.is_none() {
            self.is_new = true;
            self.finger = Some(Finger {
                id,
                on,
                gate: DragGate::new((0.0, y), SLOP),
                open: self.open.now,
            });
        }
    }

    pub fn motion(&mut self, id: i32, y: f64, now: Duration) {
        self.touch(now);
        let is_busy = self.is_busy();
        let Some(finger) = self.finger.as_mut().filter(|finger| finger.id == id) else {
            return;
        };
        if finger.gate.update((0.0, y)).is_some() && finger.on == On::Nothing && !is_busy {
            let way = -finger.gate.delta((0.0, y)).1;
            let to = self.open.to;
            self.open.jump((finger.open + way / REACH).clamp(0.0, 1.0));
            // It stays open or closed until the finger lets go.
            self.open.to = to;
            self.is_new = true;
        }
    }

    pub fn up(&mut self, id: i32, now: Duration) -> bool {
        self.touch(now);
        let Some(finger) = self.finger.take_if(|finger| finger.id == id) else {
            return false;
        };
        self.is_new = true;
        let moves = finger.gate.is_dragging();
        match finger.on {
            On::Enter => return !moves && self.is_ready(),
            On::Nothing if self.is_busy() => {}
            On::Nothing if !moves => self.set_open(true),
            On::Nothing if self.is_open() => self.set_open(self.open.now > 1.0 - ENOUGH),
            On::Nothing => self.set_open(self.open.now > ENOUGH),
            On::Eye => {}
        }
        false
    }

    fn touch(&mut self, now: Duration) {
        // A check does not get more time from this.
        if !self.is_busy() {
            self.used = now;
        }
    }

    pub fn cancel(&mut self) {
        self.is_new |= self.finger.take().is_some();
    }

    pub fn key(&mut self, key: &Key, now: Duration) -> bool {
        self.touch(now);
        if self.is_busy() {
            return false;
        }
        self.is_new = true;
        let was_open = self.is_open();
        match key {
            Key::Escape if was_open && self.secret.count() == 0 => {
                self.set_open(false);
                return false;
            }
            Key::Escape | Key::BackWord => self.secret.clear(),
            Key::Back => self.secret.pop(),
            Key::Enter => return was_open && self.is_ready() || self.just_open(),
            // This is how many people wake a screen up.
            Key::Text(text) if was_open || text != " " => {
                self.secret.push(text);
                self.said.clear();
            }
            _ => {}
        }
        self.just_open()
    }

    fn just_open(&mut self) -> bool {
        if !self.is_open() {
            self.set_open(true);
        }
        false
    }

    fn is_ready(&self) -> bool {
        self.secret.count() > 0 && !self.is_busy()
    }

    // ---- The password ----

    /// The password was sent off.
    pub fn sent(&mut self, now: Duration) {
        self.used = now;
        self.busy = Some(self.secret.count());
        self.secret.clear();
        self.said.clear();
        self.is_new = true;
    }

    pub fn failed(&mut self) {
        self.busy = None;
        self.secret.clear();
        self.said = BROKEN.into();
        self.is_new = true;
    }

    /// Returns true if the password was right.
    pub fn reply(&mut self, reply: Reply, now: Duration) -> bool {
        // An answer to nothing does not count.
        if !self.is_busy() {
            return false;
        }
        self.used = now;
        self.is_new = true;
        match reply {
            Reply::Yes => return true,
            Reply::Say(text) => self.said = text,
            Reply::Gone => self.failed(),
            Reply::No => {
                self.busy = None;
                self.shaking_since = Some(now);
                if self.said.is_empty() {
                    self.said = WRONG.into();
                }
            }
        }
        false
    }

    // ---- Time ----

    /// Move on by the time since the last call.
    pub fn tick(&mut self, now: Duration, passed: Duration) {
        if self
            .finger
            .as_ref()
            .is_none_or(|finger| !finger.gate.is_dragging())
        {
            self.open.tick(passed, 1.0, 0.002);
        }
        self.shaking_since.take_if(|since| now >= *since + SHAKE);
        if self.deadline().is_some_and(|deadline| now >= deadline) {
            if self.is_busy() {
                self.failed();
            } else {
                self.set_open(false);
            }
        }
    }

    pub fn is_moving(&self) -> bool {
        self.open.is_moving() || self.shaking_since.is_some()
    }

    /// When it closes by itself, or gives up checking.
    pub fn deadline(&self) -> Option<Duration> {
        if self.is_busy() {
            return Some(self.used + LONGEST_CHECK);
        }
        let waits = self.is_open() && self.finger.is_none();
        waits.then(|| self.used + PATIENCE)
    }

    /// How far the field is from its place, to the side.
    pub fn shake(&self, now: Duration) -> f64 {
        self.shaking_since.map_or(0.0, |since| {
            let part = (now.saturating_sub(since)).as_secs_f64() / SHAKE.as_secs_f64();
            let left = (1.0 - part).max(0.0);
            (part * 6.0 * std::f64::consts::PI).sin() * SHAKE_WIDTH * left
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Duration = Duration::from_secs(10);

    fn typed(gate: &mut Gate, text: &str) {
        for letter in text.chars() {
            assert!(!gate.key(&Key::Text(letter.into()), START));
        }
    }

    fn settle(gate: &mut Gate, now: Duration) {
        while gate.is_moving() {
            gate.tick(now + SHAKE, Duration::from_millis(16));
        }
    }

    fn drag(gate: &mut Gate, way: f64) {
        gate.down(1, On::Nothing, 500.0, START);
        gate.motion(1, 500.0 - way / 2.0, START);
        gate.motion(1, 500.0 - way, START);
    }

    #[test]
    fn a_tap_or_a_swipe_opens_it() {
        let mut gate = Gate::default();
        drag(&mut gate, 5.0);
        gate.up(1, START);
        assert!(gate.is_open());

        let mut gate = Gate::default();
        drag(&mut gate, 110.0);
        assert!(!gate.is_open() && gate.open.now == 0.5);
        gate.tick(START, Duration::from_millis(16));
        assert_eq!(gate.open.now, 0.5, "it left the finger");
        gate.up(1, START);
        assert!(gate.is_open());
        settle(&mut gate, START);
        assert_eq!(gate.open.now, 1.0);

        let mut gate = Gate::default();
        drag(&mut gate, 30.0);
        gate.up(1, START);
        assert!(!gate.is_open());
    }

    #[test]
    fn a_swipe_down_closes_it_and_forgets_the_password() {
        let mut gate = Gate::default();
        typed(&mut gate, "abc");
        settle(&mut gate, START);
        drag(&mut gate, -30.0);
        gate.up(1, START);
        assert!(gate.is_open() && gate.count() == 3);
        settle(&mut gate, START);
        drag(&mut gate, -150.0);
        gate.up(1, START);
        assert!(!gate.is_open() && gate.count() == 0);
    }

    #[test]
    fn the_first_letter_counts_but_not_a_space() {
        let mut gate = Gate::default();
        typed(&mut gate, " ");
        assert!(gate.is_open() && gate.count() == 0);
        assert!(!gate.key(&Key::Enter, START));
        // Any other key opens it as well, and Escape closes it once there is nothing to delete.
        let mut gate = Gate::default();
        for is_open in [true, false] {
            gate.key(&Key::Escape, START);
            assert_eq!(gate.is_open(), is_open);
        }
        typed(&mut gate, "a b");
        assert_eq!(gate.secret.text(), "a b");
        assert!(gate.key(&Key::Enter, START));
    }

    #[test]
    fn only_a_yes_to_a_question_counts() {
        let mut gate = Gate::default();
        assert!(!gate.reply(Reply::Yes, START));
        typed(&mut gate, "abc");
        assert!(!gate.reply(Reply::Yes, START));
        gate.sent(START);
        assert_eq!((gate.secret.count(), gate.count()), (0, 3));
        // Nothing else happens meanwhile.
        typed(&mut gate, "x");
        assert!(!gate.key(&Key::Enter, START));
        assert!(!gate.reply(Reply::No, START));
        assert_eq!((gate.note(), gate.count()), (WRONG, 0));
        assert!(gate.is_moving());
        assert!(!gate.reply(Reply::Yes, START));

        typed(&mut gate, "abc");
        assert_eq!(gate.note(), "");
        gate.sent(START);
        assert!(!gate.reply(Reply::Say("Locked for 5 minutes".into()), START));
        assert!(!gate.reply(Reply::No, START));
        assert_eq!(gate.note(), "Locked for 5 minutes");
        typed(&mut gate, "abc");
        gate.sent(START);
        assert!(!gate.reply(Reply::Gone, START));
        assert_eq!(gate.note(), BROKEN);
        typed(&mut gate, "abc");
        gate.sent(START);
        assert!(gate.reply(Reply::Yes, START));
    }

    #[test]
    fn it_closes_when_nobody_is_there() {
        let mut gate = Gate::default();
        typed(&mut gate, "abc");
        gate.tick(START + PATIENCE / 2, Duration::ZERO);
        assert_eq!(gate.count(), 3);
        gate.tick(START + PATIENCE, Duration::ZERO);
        assert!(!gate.is_open() && gate.count() == 0);
        assert_eq!(gate.deadline(), None);
    }

    #[test]
    fn a_check_that_hangs_ends_at_some_point() {
        let mut gate = Gate::default();
        typed(&mut gate, "abc");
        gate.sent(START);
        typed(&mut gate, "abc");
        gate.tick(START + PATIENCE, Duration::ZERO);
        assert!(gate.is_open() && gate.is_busy());
        gate.tick(START + LONGEST_CHECK, Duration::ZERO);
        assert!(gate.is_open() && !gate.is_busy());
        assert_eq!(gate.note(), BROKEN);
    }

    #[test]
    fn the_password_shows_only_while_the_eye_is_held() {
        let mut gate = Gate::default();
        typed(&mut gate, "abc");
        gate.down(1, On::Eye, 100.0, START);
        gate.down(2, On::Enter, 100.0, START);
        assert!(gate.is_on(On::Eye) && !gate.up(2, START));
        assert!(!gate.up(1, START) && !gate.is_on(On::Eye));
        gate.down(1, On::Enter, 100.0, START);
        assert!(gate.up(1, START));
        gate.down(1, On::Eye, 100.0, START);
        gate.cancel();
        assert!(!gate.is_on(On::Eye));
    }
}
