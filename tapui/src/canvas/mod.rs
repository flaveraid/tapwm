//! A picture that is described first and painted after that. What is described gets compared
//! with the last picture, so that only the rows that differ are painted and sent.

#[cfg(feature = "clock")]
mod battery;
mod damage;
mod rounded;
mod steps;

use std::rc::Rc;

use tapdraw::tiny_skia::{BlendMode, Color as Ink, IntRect, IntSize, Path, Pixmap, Stroke};

use self::steps::{changed_rects, Picture, Step, What};
pub use self::{
    damage::{Damage, Rows},
    rounded::{add_rounded, fill_flat_rect, fill_rounded_fast, rounded_path},
    steps::{DrawStep, DrawWhat},
};
use crate::{
    config::Color,
    labels::{ink, Labels, Style},
    rect::Rect,
};

fn to_pixels(length: f64, scale: u32) -> u32 {
    (length * f64::from(scale)).round().max(1.0) as u32
}

/// The picture of one surface.
pub struct Canvas {
    /// In pixels.
    size: (u32, u32),
    pub scale: u32,
    /// Active vertical clip range in physical pixels while describing steps.
    clip: Option<Rows>,
    /// The new picture.
    steps: Vec<Step>,
    /// The last one that was painted.
    painted: Option<Vec<Step>>,
    /// That one, unless its memory was freed.
    pixels: Option<Pixmap>,
    /// Reusable buffer for painting partial-width 2D dirty rectangles.
    scratch: Vec<u8>,
}

impl Canvas {
    /// The size is in logical pixels.
    pub fn new(width: f64, height: f64, scale: u32) -> Self {
        Self {
            size: (to_pixels(width, scale), to_pixels(height, scale)),
            scale,
            clip: None,
            steps: Vec::new(),
            painted: None,
            pixels: None,
            scratch: Vec::new(),
        }
    }

    /// In pixels.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn scale(&self) -> u32 {
        self.scale
    }

    /// Rows of blue, green, red and alpha, which are empty before `paint`.
    pub fn pixels(&self) -> &[u8] {
        self.pixels.as_ref().map_or(&[], Pixmap::data)
    }

    pub fn has_pixels(&self) -> bool {
        self.pixels.is_some()
    }

    /// Free most of the memory until there is something new to paint.
    pub fn rest(&mut self) {
        self.pixels = None;
        self.steps = Vec::new();
        self.scratch = Vec::new();
    }

    /// Have another height in logical pixels, and paint all of the next picture. This keeps the
    /// memory of a taller one until `trim`.
    pub fn set_height(&mut self, height: f64) {
        let (width, height) = (self.size.0, to_pixels(height, self.scale));
        if self.size.1 == height {
            return;
        }
        self.size.1 = height;
        self.forget();
        self.pixels = self.pixels.take().and_then(|pixels| {
            let mut bytes = pixels.take();
            bytes.resize(width as usize * height as usize * 4, 0);
            Pixmap::from_vec(bytes, IntSize::from_wh(width, height)?)
        });
    }

    /// Free the memory that is left from a taller picture.
    pub fn trim(&mut self) {
        self.pixels = self.pixels.take().and_then(|pixels| {
            let size = IntSize::from_wh(pixels.width(), pixels.height())?;
            let mut bytes = pixels.take();
            bytes.shrink_to_fit();
            Pixmap::from_vec(bytes, size)
        });
        self.scratch.shrink_to_fit();
    }

    /// Describe a new picture. Returns whether it differs from the last one that was painted.
    pub fn describe(&mut self, draw: impl FnOnce(&mut Self)) -> bool {
        self.begin();
        draw(self);
        self.is_new()
    }

    /// Start to describe a new picture.
    pub fn begin(&mut self) {
        self.clip = None;
        self.steps.clear();
    }

    /// Whether what was described differs from the last one that was painted.
    pub fn is_new(&self) -> bool {
        self.painted.as_ref() != Some(&self.steps)
    }

    /// Paint what was described. Returns the 2D rectangles that changed.
    pub fn paint_damaged(&mut self) -> Vec<Damage> {
        let (width, height) = self.size;
        let all = Damage {
            x: 0,
            y: 0,
            w: width,
            h: height,
        };
        let new = std::mem::take(&mut self.steps);
        let changed = match (&self.painted, &self.pixels) {
            (Some(old), Some(_)) => changed_rects(old, &new),
            _ => vec![all],
        };
        if self.pixels.is_none() {
            self.pixels = Pixmap::new(width, height);
        }
        let Some(pixels) = &mut self.pixels else {
            return Vec::new();
        };
        let stride = width as usize * 4;
        let scale = self.scale as f32;
        for area in &changed {
            if area.x == 0 && area.w == width {
                let start = area.y as usize * stride;
                let end = area.bottom() as usize * stride;
                let part = &mut pixels.data_mut()[start..end];
                part.fill(0);
                for step in &new {
                    if step.area.intersects(*area) {
                        step.paint(part, *area, scale);
                    }
                }
            } else {
                let row_bytes = area.w as usize * 4;
                let total = row_bytes * area.h as usize;
                if self.scratch.len() < total {
                    self.scratch.resize(total, 0);
                }
                let scratch = &mut self.scratch[..total];
                scratch.fill(0);
                for step in &new {
                    if step.area.intersects(*area) {
                        step.paint(scratch, *area, scale);
                    }
                }
                let dst = pixels.data_mut();
                let left = area.x as usize * 4;
                for row in 0..area.h as usize {
                    let src_start = row * row_bytes;
                    let dst_start = (area.y as usize + row) * stride + left;
                    dst[dst_start..dst_start + row_bytes]
                        .copy_from_slice(&scratch[src_start..src_start + row_bytes]);
                }
            }
        }
        self.painted = Some(new);
        changed
    }

    /// Compute the 2D rectangles that changed since the previous committed description
    /// without consuming or replacing the current steps.
    pub fn described_damage(&self) -> Vec<Damage> {
        let (width, height) = self.size;
        match &self.painted {
            Some(old) => changed_rects(old, &self.steps),
            None => vec![Damage {
                x: 0,
                y: 0,
                w: width,
                h: height,
            }],
        }
    }

    /// Accept the currently described steps as committed without rasterizing on CPU.
    pub fn accept_described(&mut self) {
        self.painted = Some(std::mem::take(&mut self.steps));
    }

    /// Commit described steps for an external renderer (such as GPU) without rasterizing on CPU.
    /// Returns the 2D rectangles that changed since the previous committed description.
    pub fn commit_described(&mut self) -> Vec<Damage> {
        let changed = self.described_damage();
        self.accept_described();
        changed
    }

    /// Read-only iterator over the currently described (not yet committed) steps.
    pub fn described_steps(&self) -> impl Iterator<Item = DrawStep<'_>> {
        self.steps.iter().map(Step::as_draw_step)
    }

    /// Read-only iterator over the last committed steps.
    pub fn painted_steps(&self) -> impl Iterator<Item = DrawStep<'_>> {
        self.painted
            .as_deref()
            .into_iter()
            .flatten()
            .map(Step::as_draw_step)
    }

    /// Paint what was described. Returns the merged row spans that changed.
    pub fn paint(&mut self) -> Vec<Rows> {
        let rows = self.paint_damaged().into_iter().map(Damage::rows).collect();
        Rows::joined(rows)
    }

    /// Paint all of the next picture.
    pub fn forget(&mut self) {
        self.painted = None;
    }

    /// Paint this picture whole, whatever the last one was.
    pub fn paint_anew(&mut self, draw: impl FnOnce(&mut Self)) -> Vec<Rows> {
        self.forget();
        self.describe(draw);
        self.paint()
    }

    // ---- What a picture is made of. Lengths are in logical pixels. ----

    /// Set the active vertical clip range to the intersection of the current clip and `rect`,
    /// returning the previous clip to pass back to [`Self::pop_vertical_clip`].
    pub fn push_vertical_clip(&mut self, rect: Rect) -> Option<Rows> {
        let scale = f64::from(self.scale);
        let height = self.size.1;
        let start = (rect.y * scale).round().max(0.0).min(f64::from(height)) as u32;
        let end = ((rect.y + rect.h) * scale)
            .round()
            .max(0.0)
            .min(f64::from(height)) as u32;
        let clip = Rows { start, end };
        let prev = self.clip;
        self.clip = Some(match prev {
            Some(old) => old.within(clip).unwrap_or(Rows { start: 0, end: 0 }),
            None => clip,
        });
        prev
    }

    /// Restore a vertical clip range saved by [`Self::push_vertical_clip`].
    pub fn pop_vertical_clip(&mut self, prev: Option<Rows>) {
        self.clip = prev;
    }

    /// Restrict steps emitted inside `draw` to the vertical span of `rect`.
    pub fn with_vertical_clip(&mut self, rect: Rect, draw: impl FnOnce(&mut Self)) {
        let prev = self.push_vertical_clip(rect);
        draw(self);
        self.pop_vertical_clip(prev);
    }

    /// Current vertical clip range in logical pixels, if any.
    pub fn clip_vertical_bounds(&self) -> Option<(f64, f64)> {
        let clip = self.clip?;
        let scale = f64::from(self.scale);
        Some((f64::from(clip.start) / scale, f64::from(clip.end) / scale))
    }

    /// Add something bounded by `(left, right)` and `(top, bottom)` in physical pixels.
    fn add_rect(&mut self, what: What, (left, right): (f32, f32), (top, bottom): (f32, f32)) {
        // Soft edges can take one more pixel on each side.
        let x0 = (left.floor() - 1.0).max(0.0) as u32;
        let x1 = ((right.ceil() + 1.0).max(0.0) as u32).min(self.size.0);
        let mut y0 = (top.floor() - 1.0).max(0.0) as u32;
        let mut y1 = ((bottom.ceil() + 1.0).max(0.0) as u32).min(self.size.1);
        if let Some(clip) = self.clip {
            y0 = y0.max(clip.start);
            y1 = y1.min(clip.end);
        }
        if x0 < x1 && y0 < y1 {
            self.steps.push(Step {
                area: Damage {
                    x: x0,
                    y: y0,
                    w: x1 - x0,
                    h: y1 - y0,
                },
                what,
            });
        }
    }

    fn add_shape(&mut self, path: Option<Path>, color: Ink, mode: BlendMode) {
        if let Some(path) = path {
            let (scale, bounds) = (self.scale as f32, path.bounds());
            self.add_rect(
                What::Shape { path, color, mode },
                (bounds.left() * scale, bounds.right() * scale),
                (bounds.top() * scale, bounds.bottom() * scale),
            );
        }
    }

    pub fn fill(&mut self, path: Option<Path>, color: Ink) {
        self.add_shape(path, color, BlendMode::SourceOver);
    }

    /// Take away what is there.
    pub fn cut_out(&mut self, path: Option<Path>) {
        self.add_shape(path, Ink::BLACK, BlendMode::DestinationOut);
    }

    /// Have one color everywhere, instead of what is there.
    pub fn fill_all(&mut self, color: Ink) {
        self.fill_rows((0.0, f64::from(self.size.1)), color);
    }

    /// The same between these heights.
    pub fn fill_rows(&mut self, (top, end): (f64, f64), color: Ink) {
        let row = |y: f64| (y * f64::from(self.scale)).round().max(0.0) as u32;
        let (width, height) = self.size;
        let mut y0 = row(top).min(height);
        let mut y1 = row(end).min(height);
        if let Some(clip) = self.clip {
            y0 = y0.max(clip.start);
            y1 = y1.min(clip.end);
        }
        if y0 < y1 {
            self.steps.push(Step {
                area: Damage {
                    x: 0,
                    y: y0,
                    w: width,
                    h: y1 - y0,
                },
                what: What::Color(color),
            });
        }
    }

    pub fn stroke(&mut self, path: Option<Path>, width: f64, color: Ink) {
        if let Some(path) = path {
            let (scale, bounds, width) = (self.scale as f32, path.bounds(), width as f32);
            // Sharp corners reach further out than the line is wide.
            let out = width / 2.0 * Stroke::default().miter_limit;
            self.add_rect(
                What::Line { path, width, color },
                (
                    (bounds.left() - out) * scale,
                    (bounds.right() + out) * scale,
                ),
                (
                    (bounds.top() - out) * scale,
                    (bounds.bottom() + out) * scale,
                ),
            );
        }
    }

    /// Put a picture with its middle at `(x, y)` and this height.
    pub fn put(
        &mut self,
        picture: &Rc<Pixmap>,
        (x, y): (f64, f64),
        height: Option<f64>,
        alpha: f64,
    ) {
        if alpha <= 0.0 {
            return;
        }
        let factor = f64::from(self.scale);
        let (w, h) = (f64::from(picture.width()), f64::from(picture.height()));
        let zoom = height.map_or(1.0, |height| height * factor / h);
        let (mut left, mut top) = (x * factor - w * zoom / 2.0, y * factor - h * zoom / 2.0);
        let is_same_size = (zoom - 1.0).abs() < 0.01;
        if is_same_size {
            // To whole pixels, so that it stays sharp.
            (left, top) = (left.round(), top.round());
        }
        let what = What::Picture {
            picture: Picture(picture.clone()),
            at: (left as f32, top as f32),
            zoom: if is_same_size { 1.0 } else { zoom as f32 },
            alpha: alpha.min(1.0) as f32,
            src: None,
        };
        self.add_rect(
            what,
            (left as f32, (left + w * zoom) as f32),
            (top as f32, (top + h * zoom) as f32),
        );
    }

    /// Put a cropped `src` sub-rectangle of `picture` with its middle at `(x, y)` at 1:1 pixels.
    pub fn put_part(&mut self, picture: &Rc<Pixmap>, src: IntRect, (x, y): (f64, f64), alpha: f64) {
        if alpha <= 0.0 {
            return;
        }
        let x0 = src.x().max(0);
        let y0 = src.y().max(0);
        let x1 = (src.x() + src.width() as i32).min(picture.width() as i32);
        let y1 = (src.y() + src.height() as i32).min(picture.height() as i32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let Some(src) = IntRect::from_ltrb(x0, y0, x1, y1) else {
            return;
        };
        let factor = f64::from(self.scale);
        let (w, h) = (f64::from(src.width()), f64::from(src.height()));
        let left = (x * factor - w / 2.0).round();
        let top = (y * factor - h / 2.0).round();
        let what = What::Picture {
            picture: Picture(picture.clone()),
            at: (left as f32, top as f32),
            zoom: 1.0,
            alpha: alpha.min(1.0) as f32,
            src: Some(src),
        };
        self.add_rect(
            what,
            (left as f32, (left + w) as f32),
            (top as f32, (top + h) as f32),
        );
    }

    /// Fill a solid rounded rectangle using fast pixel-aligned flat interior rects.
    pub fn rounded(&mut self, place: Rect, corners: [f64; 4], color: Ink) {
        if place.w <= 0.0 || place.h <= 0.0 || color.alpha() <= 0.0 {
            return;
        }
        let scale = self.scale as f32;
        self.add_rect(
            What::Rounded {
                place,
                corners,
                color,
                mode: BlendMode::SourceOver,
                stroke: 0.0,
            },
            (place.x as f32 * scale, place.right() as f32 * scale),
            (place.y as f32 * scale, (place.y + place.h) as f32 * scale),
        );
    }

    /// Punch a transparent rounded-rectangle hole out of what is already painted.
    pub fn cut_out_rounded(&mut self, place: Rect, corners: [f64; 4]) {
        if place.w <= 0.0 || place.h <= 0.0 {
            return;
        }
        let scale = self.scale as f32;
        self.add_rect(
            What::Rounded {
                place,
                corners,
                color: Ink::BLACK,
                mode: BlendMode::DestinationOut,
                stroke: 0.0,
            },
            (place.x as f32 * scale, place.right() as f32 * scale),
            (place.y as f32 * scale, (place.y + place.h) as f32 * scale),
        );
    }

    /// Stroke a rounded-rectangle outline centered on `place` with logical width `width`.
    pub fn stroke_rounded(&mut self, place: Rect, corners: [f64; 4], width: f64, color: Ink) {
        if place.w <= 0.0 || place.h <= 0.0 || width <= 0.0 || color.alpha() <= 0.0 {
            return;
        }
        let scale = self.scale as f32;
        let half = width as f32 * 0.5;
        self.add_rect(
            What::Rounded {
                place,
                corners,
                color,
                mode: BlendMode::SourceOver,
                stroke: width as f32,
            },
            (
                (place.x as f32 - half) * scale,
                (place.right() as f32 + half) * scale,
            ),
            (
                (place.y as f32 - half) * scale,
                ((place.y + place.h) as f32 + half) * scale,
            ),
        );
    }

    pub fn block(&mut self, place: Rect, corners: [f64; 4], color: Color) {
        self.rounded(place, corners, ink(color, 1.0));
    }

    /// Text that starts here, where all digits are as wide as each other. Returns its width.
    pub fn write_steady(
        &mut self,
        labels: &mut Labels,
        (text, style): (&str, Style),
        (x, y): (f64, f64),
        shown: f64,
    ) -> f64 {
        let (parts, width) = labels.steady(text, style, self.scale);
        for (part, middle) in parts {
            if let Some(label) = labels.mark(&part, style, self.scale) {
                self.put(&label.picture, (x + middle, y), None, shown);
            }
        }
        width
    }

    /// Text that starts here. Returns its width.
    pub fn write(
        &mut self,
        labels: &mut Labels,
        (text, style): (&str, Style),
        (x, y): (f64, f64),
        shown: f64,
    ) -> f64 {
        let label = labels.text(text, style, labels.colors.text, self.scale);
        label.map_or(0.0, |label| {
            self.put(&label.picture, (x + label.width / 2.0, y), None, shown);
            label.width
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_rounded_fast_keeps_full_corner_radius() {
        let mut pixmap = Pixmap::new(120, 60).unwrap();
        let place = Rect {
            x: 0.0,
            y: 0.0,
            w: 120.0,
            h: 60.0,
        };
        let r = 16.0;
        fill_rounded_fast(&mut pixmap, 1, place, [r; 4], Ink::WHITE);
        // For r = 16, (3, 3) (center 3.5, 3.5) is outside the corner arc (~17.7 px from (16, 16)).
        // If the corner patch were clamped to r / 2 = 8, (3, 3) would be solidly inside (alpha 255).
        for (x, y) in [(3, 3), (116, 3), (3, 56), (116, 56)] {
            assert_eq!(pixmap.pixel(x, y).unwrap().alpha(), 0, "corner ({x}, {y})");
        }
        assert_eq!(pixmap.pixel(16, 16).unwrap().alpha(), 255);
        assert_eq!(pixmap.pixel(60, 30).unwrap().alpha(), 255);
        assert!(rounded_path(Rect { h: -0.5, ..place }, [r; 4]).is_none());
    }

    #[test]
    fn picture_uses_pointer_identity_and_put_part_crops_without_allocating() {
        let mut a = Pixmap::new(10, 4).unwrap();
        a.fill(Ink::from_rgba8(255, 0, 0, 255));
        let mut b = Pixmap::new(10, 4).unwrap();
        b.fill(Ink::from_rgba8(0, 0, 255, 255));
        let same_pixels = a.clone();
        let (a, b, same_pixels) = (Rc::new(a), Rc::new(b), Rc::new(same_pixels));
        assert!(Picture(a.clone()) == Picture(a.clone()));
        assert!(Picture(a.clone()) != Picture(same_pixels));

        let mut canvas = Canvas::new(20.0, 10.0, 1);
        let left = IntRect::from_xywh(0, 0, 4, 4).unwrap();
        let right = IntRect::from_xywh(4, 0, 6, 4).unwrap();
        canvas.paint_anew(|canvas| {
            canvas.put_part(&a, left, (2.0, 5.0), 1.0);
            canvas.put_part(&b, right, (7.0, 5.0), 1.0);
        });
        let data = canvas.pixels();
        let px = |x: usize, y: usize| {
            let i = (y * 20 + x) * 4;
            [data[i], data[i + 1], data[i + 2], data[i + 3]]
        };
        assert_eq!(px(1, 5), [255, 0, 0, 255]);
        assert_eq!(px(6, 5), [0, 0, 255, 255]);
        assert_eq!(px(12, 5)[3], 0);
    }

    #[test]
    fn vertical_clip_omits_out_of_range_steps_and_clips_edges() {
        let mut canvas = Canvas::new(40.0, 100.0, 1);
        let clip = Rect {
            x: 0.0,
            y: 30.0,
            w: 40.0,
            h: 40.0,
        };
        canvas.describe(|canvas| {
            canvas.with_vertical_clip(clip, |canvas| {
                canvas.block(
                    Rect {
                        x: 5.0,
                        y: 0.0,
                        w: 20.0,
                        h: 20.0,
                    },
                    [0.0; 4],
                    [255, 0, 0],
                );
                canvas.block(
                    Rect {
                        x: 5.0,
                        y: 20.0,
                        w: 20.0,
                        h: 30.0,
                    },
                    [0.0; 4],
                    [255, 0, 0],
                );
            });
        });
        assert_eq!(canvas.steps.len(), 1);
        canvas.paint();
        let data = canvas.pixels();
        let alpha = |x: usize, y: usize| data[(y * 40 + x) * 4 + 3];
        assert_eq!(alpha(10, 29), 0);
        assert_eq!(alpha(10, 30), 255);
        assert_eq!(alpha(10, 49), 255);
        assert_eq!(alpha(10, 50), 0);
    }

    #[test]
    fn damage_rects_stay_tight_for_horizontal_edits() {
        let mut canvas = Canvas::new(400.0, 40.0, 1);
        let draw = |canvas: &mut Canvas, x: f64| {
            canvas.block(
                Rect {
                    x,
                    y: 10.0,
                    w: 20.0,
                    h: 20.0,
                },
                [4.0; 4],
                [255, 255, 255],
            );
        };
        canvas.describe(|c| {
            draw(c, 10.0);
            draw(c, 350.0);
        });
        assert_eq!(
            canvas.paint_damaged(),
            vec![Damage {
                x: 0,
                y: 0,
                w: 400,
                h: 40
            }]
        );
        canvas.describe(|c| {
            draw(c, 10.0);
            draw(c, 360.0);
        });
        let rects = canvas.paint_damaged();
        assert_eq!(rects.len(), 1);
        assert!(rects[0].x >= 340);
        assert!(rects[0].w <= 50);
    }

    #[test]
    fn cut_out_rounded_punches_transparent_hole_inside_filled_rect() {
        let mut canvas = Canvas::new(60.0, 60.0, 1);
        canvas.paint_anew(|c| {
            c.rounded(
                Rect {
                    x: 4.0,
                    y: 4.0,
                    w: 52.0,
                    h: 52.0,
                },
                [8.0; 4],
                Ink::WHITE,
            );
            c.cut_out_rounded(
                Rect {
                    x: 14.0,
                    y: 14.0,
                    w: 32.0,
                    h: 32.0,
                },
                [6.0; 4],
            );
        });
        let data = canvas.pixels();
        let alpha = |x: usize, y: usize| data[(y * 60 + x) * 4 + 3];
        // Center of hole is transparent; surrounding rim is opaque; outside is transparent.
        assert_eq!(alpha(30, 30), 0);
        assert_eq!(alpha(8, 30), 255);
        assert_eq!(alpha(52, 30), 255);
        assert_eq!(alpha(0, 0), 0);
    }

    #[test]
    fn stroke_rounded_draws_outline_with_transparent_interior_and_padded_bounds() {
        let mut canvas = Canvas::new(60.0, 60.0, 1);
        let place = Rect {
            x: 10.0,
            y: 10.0,
            w: 40.0,
            h: 40.0,
        };
        canvas.describe(|c| {
            c.stroke_rounded(place, [8.0; 4], 4.0, Ink::WHITE);
        });
        // Stroke half-width is 2.0 + 1.0 AA fringe => left bound at 10 - 3 = 7, right at 50 + 3 = 53.
        assert_eq!(canvas.steps.len(), 1);
        assert_eq!(canvas.steps[0].area.x, 7);
        assert_eq!(canvas.steps[0].area.y, 7);
        assert_eq!(canvas.steps[0].area.w, 46);
        assert_eq!(canvas.steps[0].area.h, 46);

        canvas.paint();
        let data = canvas.pixels();
        let alpha = |x: usize, y: usize| data[(y * 60 + x) * 4 + 3];
        assert_eq!(alpha(30, 10), 255);
        assert_eq!(alpha(10, 30), 255);
        assert_eq!(alpha(30, 30), 0);
        assert_eq!(alpha(0, 0), 0);
    }
}
