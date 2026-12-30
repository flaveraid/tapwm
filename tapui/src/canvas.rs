//! A picture that is described first and painted after that. What is described gets compared
//! with the last picture, so that only the rows that differ are painted and sent.

use std::rc::Rc;

use tapdraw::tiny_skia::{
    BlendMode, Color as Ink, FillRule, FilterQuality, LineCap, Paint, Path, PathBuilder, Pixmap,
    PixmapMut, PixmapPaint, Stroke, Transform,
};

#[cfg(feature = "clock")]
use crate::{
    clock::{Battery, Now},
    labels::{BATTERY, BETWEEN, BOLT, LOW, NORMAL},
};
use crate::{
    config::Color,
    glass::{Glass, Shape},
    labels::{ink, Labels, Style},
    rect::Rect,
};

/// How much of what is behind glass comes through. More looks nicer, but makes text harder to
/// read.
const SEE_THROUGH: f64 = 0.3;

/// Rows of the picture, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rows {
    pub start: u32,
    pub end: u32,
}

impl Rows {
    fn and(self, other: Self) -> Self {
        Self {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    /// What is in both of them, if there is anything.
    fn within(self, other: Self) -> Option<Self> {
        let start = self.start.max(other.start);
        let end = self.end.min(other.end);
        (start < end).then_some(Self { start, end })
    }

    /// The same rows from the top to the bottom, where those that are close are together.
    pub fn joined(mut all: Vec<Self>) -> Vec<Self> {
        const CLOSE: u32 = 16;
        all.sort_by_key(|rows| rows.start);
        let mut joined: Vec<Self> = Vec::new();
        for rows in all {
            match joined.last_mut() {
                Some(last) if rows.start <= last.end + CLOSE => *last = last.and(rows),
                _ => joined.push(rows),
            }
        }
        joined
    }
}

/// A picture on the canvas. One that was painted anew can still be the same.
struct Picture(Rc<Pixmap>);

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

#[derive(PartialEq)]
enum What {
    /// One color everywhere, instead of what was there.
    Color(Ink),
    Shape {
        path: Path,
        color: Ink,
        mode: BlendMode,
    },
    Line {
        path: Path,
        width: f32,
        color: Ink,
    },
    /// With its upper left corner there, in pixels.
    Picture {
        picture: Picture,
        at: (f32, f32),
        zoom: f32,
        alpha: f32,
    },
}

/// One thing after the other makes the picture.
#[derive(PartialEq)]
struct Step {
    /// Where it can change anything.
    rows: Rows,
    what: What,
}

impl Step {
    /// Paint the part of it that is in these rows, which are all that `pixels` has.
    fn paint(&self, pixels: &mut [u8], width: u32, rows: Rows, scale: f32) {
        let Some(own) = self.rows.within(rows) else {
            return;
        };
        if let What::Color(color) = &self.what {
            let row = width as usize * 4;
            let start = (own.start - rows.start) as usize * row;
            let end = (own.end - rows.start) as usize * row;
            let part = PixmapMut::from_bytes(&mut pixels[start..end], width, own.end - own.start);
            part.into_iter().for_each(|mut part| part.fill(*color));
            return;
        }
        let Some(mut canvas) = PixmapMut::from_bytes(pixels, width, rows.end - rows.start) else {
            return;
        };
        let up = -(rows.start as f32);
        let to = Transform::from_scale(scale, scale).post_translate(0.0, up);
        let paint = |color: &Ink, mode| {
            let mut paint = Paint {
                anti_alias: true,
                blend_mode: mode,
                ..Paint::default()
            };
            paint.set_color(*color);
            paint
        };
        match &self.what {
            What::Color(_) => {}
            What::Shape { path, color, mode } => {
                canvas.fill_path(path, &paint(color, *mode), FillRule::EvenOdd, to, None);
            }
            What::Line { path, width, color } => {
                let stroke = Stroke {
                    width: *width,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                };
                let paint = paint(color, BlendMode::SourceOver);
                canvas.stroke_path(path, &paint, &stroke, to, None);
            }
            What::Picture {
                picture,
                at: (left, top),
                zoom,
                alpha,
            } => {
                let mut paint = PixmapPaint {
                    opacity: *alpha,
                    ..PixmapPaint::default()
                };
                let picture = picture.0.as_ref().as_ref();
                let top = top + up;
                if *zoom == 1.0 {
                    let to = Transform::identity();
                    canvas.draw_pixmap(*left as i32, top as i32, picture, &paint, to, None);
                } else {
                    paint.quality = FilterQuality::Bilinear;
                    let to = Transform::from_scale(*zoom, *zoom).post_translate(*left, top);
                    canvas.draw_pixmap(0, 0, picture, &paint, to, None);
                }
            }
        }
    }
}

/// The rows where these lead to another picture. What is in both of them in the same order
/// makes no difference.
fn changed(old: &[Step], new: &[Step]) -> Vec<Rows> {
    let mut changed = Vec::new();
    let mut left = old;
    for step in new {
        match left.iter().position(|old| old == step) {
            Some(gone) => {
                changed.extend(left[..gone].iter().map(|step| step.rows));
                left = &left[gone + 1..];
            }
            None => changed.push(step.rows),
        }
    }
    changed.extend(left.iter().map(|step| step.rows));
    Rows::joined(changed)
}

/// The picture of one surface.
pub struct Canvas {
    /// In pixels.
    size: (u32, u32),
    pub scale: u32,
    /// The new picture.
    steps: Vec<Step>,
    /// The last one that was painted.
    painted: Option<Vec<Step>>,
    /// That one, unless its memory was freed.
    pixels: Option<Pixmap>,
    /// Where the new picture is see-through, and what is behind it is to be blurred.
    glass: Vec<Glass>,
}

impl Canvas {
    /// The size is in logical pixels.
    pub fn new(width: f64, height: f64, scale: u32) -> Self {
        let pixels = |length: f64| (length * f64::from(scale)).round().max(1.0) as u32;
        Self {
            size: (pixels(width), pixels(height)),
            scale,
            steps: Vec::new(),
            painted: None,
            pixels: None,
            glass: Vec::new(),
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

    pub fn glass(&self) -> &[Glass] {
        &self.glass
    }

    pub fn has_pixels(&self) -> bool {
        self.pixels.is_some()
    }

    /// Free most of the memory until there is something new to paint.
    pub fn rest(&mut self) {
        self.pixels = None;
        self.steps = Vec::new();
    }

    /// Describe a new picture. Returns whether it differs from the last one that was painted.
    pub fn describe(&mut self, draw: impl FnOnce(&mut Self)) -> bool {
        let _span = tap_profile::span("describe");
        self.begin();
        draw(self);
        self.is_new()
    }

    /// Start to describe a new picture.
    pub fn begin(&mut self) {
        self.steps.clear();
        self.glass.clear();
    }

    /// Whether what was described differs from the last one that was painted.
    pub fn is_new(&self) -> bool {
        self.painted.as_ref() != Some(&self.steps)
    }

    /// Paint what was described. Returns the rows that changed.
    pub fn paint(&mut self) -> Vec<Rows> {
        let _span = tap_profile::span("paint");
        let (width, height) = self.size;
        let all = Rows {
            start: 0,
            end: height,
        };
        let new = std::mem::take(&mut self.steps);
        let changed = match (&self.painted, &self.pixels) {
            (Some(old), Some(_)) => changed(old, &new),
            _ => vec![all],
        };
        if self.pixels.is_none() {
            self.pixels = Pixmap::new(width, height);
        }
        let Some(pixels) = &mut self.pixels else {
            return Vec::new();
        };
        let row = width as usize * 4;
        for rows in &changed {
            let part = rows.start as usize * row..rows.end as usize * row;
            let part = &mut pixels.data_mut()[part];
            part.fill(0);
            for step in &new {
                step.paint(part, width, *rows, self.scale as f32);
            }
        }
        self.painted = Some(new);
        changed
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

    /// Add something between these heights, which are in pixels.
    fn add(&mut self, what: What, (top, end): (f32, f32)) {
        // Soft edges can take one more.
        let rows = Rows {
            start: (top.floor() - 1.0).max(0.0) as u32,
            end: ((end.ceil() + 1.0).max(0.0) as u32).min(self.size.1),
        };
        if rows.start < rows.end {
            self.steps.push(Step { rows, what });
        }
    }

    fn add_shape(&mut self, path: Option<Path>, color: Ink, mode: BlendMode) {
        if let Some(path) = path {
            let (scale, bounds) = (self.scale as f32, path.bounds());
            let ends = (bounds.top() * scale, bounds.bottom() * scale);
            self.add(What::Shape { path, color, mode }, ends);
        }
    }

    pub fn fill(&mut self, path: Option<Path>, color: Ink) {
        self.add_shape(path, color, BlendMode::SourceOver);
    }

    /// The same, but only over what is there already.
    pub fn fill_over(&mut self, path: Option<Path>, color: Ink) {
        self.add_shape(path, color, BlendMode::SourceAtop);
    }

    /// Fill a shape, except for a hole in it, instead of what is there. It is see-through where
    /// tapwm can blur what is behind it, but not for as much as it is `solid`. `shown` is for
    /// things that come and go.
    pub fn fill_glass(
        &mut self,
        shape: Shape,
        hole: Option<Shape>,
        color: Color,
        (is_blurred, solid, shown): (bool, f64, f64),
    ) {
        let mut path = PathBuilder::new();
        for shape in [Some(shape), hole].into_iter().flatten() {
            add_rounded(&mut path, shape.place, shape.corners);
        }
        let see_through = if is_blurred {
            SEE_THROUGH * (1.0 - solid)
        } else {
            0.0
        };
        let color = ink(color, (1.0 - see_through) * shown);
        self.add_shape(path.finish(), color, BlendMode::Source);
        if see_through > 0.0 && shown > 0.5 {
            self.glass.push(Glass { shape, hole });
        }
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
        let height = self.size.1;
        let rows = Rows {
            start: row(top).min(height),
            end: row(end).min(height),
        };
        if rows.start < rows.end {
            let what = What::Color(color);
            self.steps.push(Step { rows, what });
        }
    }

    pub fn stroke(&mut self, path: Option<Path>, width: f64, color: Ink) {
        if let Some(path) = path {
            let (scale, bounds, width) = (self.scale as f32, path.bounds(), width as f32);
            // Sharp corners reach further out than the line is wide.
            let out = width / 2.0 * Stroke::default().miter_limit;
            let ends = (
                (bounds.top() - out) * scale,
                (bounds.bottom() + out) * scale,
            );
            self.add(What::Line { path, width, color }, ends);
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
        };
        self.add(what, (top as f32, (top + h * zoom) as f32));
    }

    pub fn block(&mut self, place: Rect, corners: [f64; 4], color: Color) {
        let mut path = PathBuilder::new();
        add_rounded(&mut path, place, corners);
        self.fill(path.finish(), ink(color, 1.0));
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

    /// The battery and how full it is, up to `right`.
    #[cfg(feature = "clock")]
    pub fn battery(&mut self, labels: &mut Labels, (right, y): (f64, f64), now: &Now, shown: f64) {
        let Some(battery) = now.battery else { return };
        let colors = labels.colors;
        let text = format!("{}%", battery.percent);
        let label = labels.text(&text, NORMAL, colors.text, self.scale);
        let width = label.as_ref().map_or(0.0, |label| label.width);
        if let Some(label) = label {
            let at = (right - width / 2.0, y);
            self.put(&label.picture, at, None, shown);
        }
        let x = right - width - BETWEEN - 2.0 - BATTERY.0;
        self.battery_symbol(labels, (x, y), battery, shown);
    }

    /// The battery without the number, from `x` on.
    #[cfg(feature = "clock")]
    pub fn battery_symbol(
        &mut self,
        labels: &mut Labels,
        (x, y): (f64, f64),
        battery: Battery,
        shown: f64,
    ) {
        let colors = labels.colors;
        let (w, h) = BATTERY;
        let outline = Rect {
            x: x + 0.75,
            y: y - h / 2.0 + 0.75,
            w: w - 1.5,
            h: h - 1.5,
        };
        let mut path = PathBuilder::new();
        add_rounded(&mut path, outline, [3.5; 4]);
        self.stroke(path.finish(), 1.5, ink(colors.text, 0.6 * shown));
        let level = Rect {
            x: x + 2.5,
            y: y - h / 2.0 + 2.5,
            w: ((w - 5.0) * f64::from(battery.percent) / 100.0).max(1.5),
            h: h - 5.0,
        };
        let knob = Rect {
            x: x + w + 0.75,
            y: y - 2.0,
            w: 1.75,
            h: 4.0,
        };
        let is_low = battery.percent <= LOW && !battery.charging;
        let color = if is_low { colors.active } else { colors.text };
        let mut path = PathBuilder::new();
        add_rounded(&mut path, level, [1.5; 4]);
        add_rounded(&mut path, knob, [0.8; 4]);
        self.fill(path.finish(), ink(color, shown));
        if battery.charging {
            let bolt = labels.symbol(BOLT, 15.0, colors.text, self.scale);
            if let Some(bolt) = bolt {
                // On the level it would not show, so it gets an edge.
                let mut round = PathBuilder::new();
                round.push_circle((x + w / 2.0) as f32, y as f32, 6.0);
                self.fill(round.finish(), ink(colors.piece, 0.8 * shown));
                self.put(&bolt, (x + w / 2.0, y), None, shown);
            }
        }
    }
}

pub fn rounded_path(place: Rect, corners: [f64; 4]) -> Option<Path> {
    let mut path = PathBuilder::new();
    add_rounded(&mut path, place, corners);
    path.finish()
}

/// Fill an axis-aligned rectangle snapped to whole pixels without anti-aliasing.
pub fn fill_flat_rect(pixmap: &mut Pixmap, scale: u32, place: Rect, color: Ink) {
    let factor = f64::from(scale);
    let [left, top, right, bottom] =
        [place.x, place.y, place.right(), place.y + place.h].map(|at| (at * factor).round());
    let rect =
        tapdraw::tiny_skia::Rect::from_ltrb(left as f32, top as f32, right as f32, bottom as f32);
    let mut paint = Paint {
        anti_alias: false,
        ..Paint::default()
    };
    paint.set_color(color);
    if let Some(rect) = rect.filter(|rect| rect.width() > 0.0 && rect.height() > 0.0) {
        pixmap.fill_rect(rect, &paint, Transform::identity(), None);
    }
}

/// Fill a rounded rectangle using flat pixel-aligned rects for its interior and paths only for corners.
pub fn fill_rounded_fast(
    pixmap: &mut Pixmap,
    scale: u32,
    place: Rect,
    corners: [f64; 4],
    color: Ink,
) {
    let factor = f64::from(scale);
    let snap = |length: f64| (length * factor).round() / factor;
    let (x, y) = (snap(place.x), snap(place.y));
    let place = Rect {
        x,
        y,
        w: snap(place.right()) - x,
        h: snap(place.y + place.h) - y,
    };
    let to = Transform::from_scale(scale as f32, scale as f32);
    let fill_path = |pixmap: &mut Pixmap, path: Option<Path>| {
        let Some(path) = path else { return };
        let mut paint = Paint::default();
        paint.set_color(color);
        pixmap.fill_path(&path, &paint, FillRule::Winding, to, None);
    };
    let largest = corners.into_iter().fold(0.0, f64::max);
    let edge = largest.ceil();
    if place.w <= 4.0 * edge || place.h <= 2.0 * edge {
        fill_path(pixmap, rounded_path(place, corners));
        return;
    }
    let [a, b, c, d] = corners;
    let middle = Rect {
        y: place.y + edge,
        h: place.h - 2.0 * edge,
        ..place
    };
    fill_flat_rect(pixmap, scale, middle, color);
    let bottom = place.y + place.h - edge;
    for (y, left, right) in [
        (place.y, [a, 0.0, 0.0, 0.0], [0.0, b, 0.0, 0.0]),
        (bottom, [0.0, 0.0, 0.0, d], [0.0, 0.0, c, 0.0]),
    ] {
        let between = Rect {
            x: place.x + 2.0 * edge,
            y,
            w: place.w - 4.0 * edge,
            h: edge,
        };
        fill_flat_rect(pixmap, scale, between, color);
        for (x, corners) in [(place.x, left), (place.right() - 2.0 * edge, right)] {
            let end = Rect {
                x,
                y,
                w: 2.0 * edge,
                h: edge,
            };
            let mut path = PathBuilder::new();
            add_rounded_raw(&mut path, end, corners.map(|corner| corner.max(0.0) as f32));
            fill_path(pixmap, path.finish());
        }
    }
}

pub fn add_rounded(path: &mut PathBuilder, place: Rect, corners: [f64; 4]) {
    if place.w <= 0.0 || place.h <= 0.0 {
        return;
    }
    let most = place.w.min(place.h) / 2.0;
    add_rounded_raw(
        path,
        place,
        corners.map(|corner| corner.clamp(0.0, most) as f32),
    );
}

fn add_rounded_raw(path: &mut PathBuilder, place: Rect, [a, b, c, d]: [f32; 4]) {
    /// Makes a curve like a quarter of a circle.
    const ARC: f32 = 0.5523;
    if place.w <= 0.0 || place.h <= 0.0 {
        return;
    }
    let (l, t) = (place.x as f32, place.y as f32);
    let (r, u) = (place.right() as f32, (place.y + place.h) as f32);
    let rest = 1.0 - ARC;
    path.move_to(l + a, t);
    path.line_to(r - b, t);
    path.cubic_to(r - b * rest, t, r, t + b * rest, r, t + b);
    path.line_to(r, u - c);
    path.cubic_to(r, u - c * rest, r - c * rest, u, r - c, u);
    path.line_to(l + d, u);
    path.cubic_to(l + d * rest, u, l, u - d * rest, l, u - d);
    path.line_to(l, t + a);
    path.cubic_to(l, t + a * rest, l + a * rest, t, l + a, t);
    path.close();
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
}
