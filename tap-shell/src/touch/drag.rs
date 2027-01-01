//! What a finger does on the windows above the previews.

use tap_gesture::Finger;

use super::OPEN_SLOP;

/// Follows a finger on the windows above the previews, which move along with it.
#[derive(Debug, Default)]
pub struct Drag {
    finger: Option<Finger<()>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DragAct {
    /// Stop the windows.
    Grab,
    /// Distance since then.
    Move(f64),
    /// Let go at this speed, in pixels per second.
    Fling(f64),
    Tap(f64, f64),
}

impl Drag {
    pub fn down(&mut self, id: i32, pos: (f64, f64), at: f64) -> Vec<DragAct> {
        self.finger
            .get_or_insert_with(|| Finger::with_slop(id, pos, at, OPEN_SLOP, ()));
        Vec::new()
    }

    pub fn motion(&mut self, id: i32, pos: (f64, f64), at: f64) -> Vec<DragAct> {
        let Some(finger) = Finger::track(&mut self.finger, id, pos, at) else {
            return Vec::new();
        };
        let gate = &mut finger.gate;
        let was_moving = gate.is_dragging();
        // Only sideways counts.
        if gate.update((pos.0, gate.origin().1)).is_none() {
            return Vec::new();
        }
        if was_moving {
            return vec![DragAct::Move(gate.delta(pos).0)];
        }
        gate.set_origin(pos);
        vec![DragAct::Grab, DragAct::Move(0.0)]
    }

    pub fn up(&mut self, id: i32, at: f64) -> Vec<DragAct> {
        let Some((finger, speed)) = Finger::lift(&mut self.finger, id, at) else {
            return Vec::new();
        };
        if finger.gate.is_dragging() {
            return vec![DragAct::Fling(speed.0)];
        }
        let (x, y) = finger.gate.origin();
        vec![DragAct::Tap(x, y)]
    }

    pub fn cancel(&mut self) -> Vec<DragAct> {
        match self.finger.take() {
            Some(finger) if finger.gate.is_dragging() => vec![DragAct::Fling(0.0)],
            _ => Vec::new(),
        }
    }
}
