//! The see-through parts of a picture.

use crate::rect::Rect;

/// A rectangle with round corners, from the top left on, clockwise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub place: Rect,
    pub corners: [f64; 4],
}

/// A see-through part, perhaps with a hole in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glass {
    pub shape: Shape,
    pub hole: Option<Shape>,
}
