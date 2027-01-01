//! Draws the bar into memory.

use std::ops::{Deref, DerefMut};

use tapdraw::tiny_skia::PathBuilder;
use tapui::{
    canvas::{add_rounded, Canvas as Base},
    labels::{behind, ink, mix, Label, Style, BETWEEN, HIGHLIGHT, NORMAL},
};

use crate::{config::Color, map::Rect};

mod bar;
mod finder;
mod home;
mod labels;
mod note;
mod panel;
mod sheet;
#[cfg(test)]
mod tests_canvas;

pub use bar::{hover_places, picture, Hover, HoverPlaces, Scene};
pub use finder::PATIENCE;
pub use labels::Labels;
pub use note::BubbleText;
pub use tapui::canvas::Rows;

const KEYBOARD: &str = "M2 6h20v12H2zM6 10h.01M10 10h.01M14 10h.01M18 10h.01M7 14h10";

/// A rounded rectangle described by its bounds and corner radii (TL, TR, BR, BL).
#[derive(Debug, Clone, Copy)]
struct Shape {
    place: Rect,
    corners: [f64; 4],
}

/// What the bar draws on.
pub struct Canvas(Base);

impl Canvas {
    /// The size is in logical pixels.
    pub fn new(width: f64, height: f64, scale: u32) -> Self {
        Self(Base::new(width, height, scale))
    }

    /// Describe a new picture. Returns whether it differs from the last one that was painted.
    pub fn describe(&mut self, draw: impl FnOnce(&mut Self)) -> bool {
        self.0.begin();
        draw(self);
        self.0.is_new()
    }

    /// Fill a rounded shape with an optional even-odd cutout hole.
    fn fill_shape(&mut self, shape: Shape, hole: Option<Shape>, color: Color, shown: f64) {
        let mut path = PathBuilder::new();
        for shape in [Some(shape), hole].into_iter().flatten() {
            add_rounded(&mut path, shape.place, shape.corners);
        }
        self.fill(path.finish(), ink(color, shown));
    }

    /// Erase anything drawn above or below `list`.
    fn clip_vertical(&mut self, list: Rect) {
        let scale = f64::from(self.scale);
        let (w, h) = (
            f64::from(self.size().0) / scale,
            f64::from(self.size().1) / scale,
        );
        if list.y > 0.0 {
            let mut above = PathBuilder::new();
            let rect = Rect {
                x: 0.0,
                y: 0.0,
                w,
                h: list.y,
            };
            add_rounded(&mut above, rect, [0.0; 4]);
            self.cut_out(above.finish());
        }
        let below_y = list.y + list.h;
        if below_y < h {
            let mut below = PathBuilder::new();
            let rect = Rect {
                x: 0.0,
                y: below_y,
                w,
                h: h - below_y,
            };
            add_rounded(&mut below, rect, [0.0; 4]);
            self.cut_out(below.finish());
        }
    }

    /// One pixel for a cover.
    pub fn shade(&mut self, shade: f64) {
        self.fill_all(ink([0; 3], shade));
    }

    /// What stands for searching.
    fn magnifier(&mut self, (x, y): (f64, f64), shown: f64, color: Color) {
        let (x, y) = (x as f32, y as f32);
        let mut glass = PathBuilder::new();
        glass.push_circle(x - 1.5, y - 1.5, 6.0);
        glass.move_to(x + 3.0, y + 3.0);
        glass.line_to(x + 7.5, y + 7.5);
        self.stroke(glass.finish(), 2.0, ink(color, shown));
    }

    /// Paint this picture whole, whatever the last one was.
    pub fn paint_anew(&mut self, draw: impl FnOnce(&mut Self)) -> Vec<Rows> {
        self.0.forget();
        self.describe(draw);
        self.0.paint()
    }
}

impl Deref for Canvas {
    type Target = Base;

    fn deref(&self) -> &Base {
        &self.0
    }
}

impl DerefMut for Canvas {
    fn deref_mut(&mut self) -> &mut Base {
        &mut self.0
    }
}

/// Sizes in logical pixels.
const ICON_FOOT: f64 = 18.0;
/// Corners of the pieces: thin, large, with previews.
const CORNERS: (f64, f64, f64) = (12.0, 18.0, 20.0);

/// The symbol on the button for the on-screen keyboard.
const KEYS: f64 = 20.0;

/// How much of something shows that does nothing now.
const FAINT: f64 = 0.45;
