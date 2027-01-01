//! Shared gesture schema, validation, and touch physics primitives.

mod finger;
mod physics;
mod schema;

pub use finger::{Finger, Scroller};
pub use physics::{
    duration_from_millis, Axis, DragGate, Momentum, Spring, VelocityTracker, VelocityTracker2D,
    COAST_STOP, EDGE_SLOP, HOLD_CONTEXT, HOLD_DESTRUCTIVE, HOLD_SHORT, MAX_DT, SLOP,
    VELOCITY_WINDOW,
};
pub use schema::{
    validate_action, validate_gesture, validate_place, validate_trigger, ActionKind, Direction,
    Edge, Pinch, Place, Trigger, UnknownValue,
};
