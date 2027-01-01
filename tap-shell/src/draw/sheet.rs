//! Draws the menu of a window.

use tapdraw::tiny_skia::PathBuilder;

use super::{add_rounded, ink, mix, Canvas, Labels, CORNERS, HIGHLIGHT};
use crate::{
    map::Rect,
    sheet::{self, Sheet},
};

/// Menus: how wide they are at least, and the space beside the text.
pub(super) const SHEET: f64 = 190.0;
pub(super) const SHEET_ENDS: f64 = 18.0;

impl Canvas {
    /// Draw a menu, which has the whole canvas.
    pub fn sheet(&mut self, labels: &mut Labels, sheet: &Sheet) {
        let colors = labels.colors;
        let width = f64::from(self.size().0) / f64::from(self.scale);
        let whole = Rect {
            w: width,
            h: sheet::HEIGHT,
            ..Rect::default()
        };
        let mut path = PathBuilder::new();
        add_rounded(&mut path, whole, [CORNERS.2; 4]);
        // It can be over a card, so it needs a color and an edge of its own.
        self.fill(
            path.finish(),
            ink(mix(colors.piece, colors.text, 0.07), 1.0),
        );
        let inner = Rect {
            x: 0.5,
            y: 0.5,
            w: whole.w - 1.0,
            h: whole.h - 1.0,
        };
        let mut edge = PathBuilder::new();
        add_rounded(&mut edge, inner, [CORNERS.2 - 0.5; 4]);
        self.stroke(edge.finish(), 1.0, ink(colors.text, 0.18));
        if sheet.is_lit {
            let light = Rect {
                x: sheet::PADDING,
                y: sheet::PADDING,
                w: width - 2.0 * sheet::PADDING,
                h: sheet::ROW,
            };
            let mut path = PathBuilder::new();
            add_rounded(&mut path, light, [CORNERS.0; 4]);
            self.fill(path.finish(), ink(colors.text, HIGHLIGHT));
        }
        if let Some(label) = labels.name(sheet::LABEL, colors.text, self.scale) {
            let at = (SHEET_ENDS + label.width / 2.0, sheet::HEIGHT / 2.0);
            self.put(&label.picture, at, None, 1.0);
        }
    }
}
