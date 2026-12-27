//! A picture that is described first and painted after that. What is described gets compared
//! with the last picture, so that only the rows that differ are painted and sent.

use std::rc::Rc;

use tapdraw::tiny_skia::{
    BlendMode, Color as Ink, FillRule, FilterQuality, LineCap, Paint, Path, PathBuilder, Pixmap,
    PixmapMut, PixmapPaint, Stroke, Transform,
};

use super::{add_rounded, ink};
use crate::{
    config::Color,
    glass::{Glass, Shape},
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
    pub(super) scale: u32,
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
        self.steps.clear();
        self.glass.clear();
        draw(self);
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

    /// Paint this picture whole, whatever the last one was.
    pub fn paint_anew(&mut self, draw: impl FnOnce(&mut Self)) -> Vec<Rows> {
        self.painted = None;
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

    pub(super) fn fill(&mut self, path: Option<Path>, color: Ink) {
        self.add_shape(path, color, BlendMode::SourceOver);
    }

    /// The same, but only over what is there already.
    pub(super) fn fill_over(&mut self, path: Option<Path>, color: Ink) {
        self.add_shape(path, color, BlendMode::SourceAtop);
    }

    /// Fill a shape, except for a hole in it, instead of what is there. It is see-through where
    /// tapwm can blur what is behind it, but not for as much as it is `solid`. `shown` is for
    /// things that come and go.
    pub(super) fn fill_glass(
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
    pub(super) fn cut_out(&mut self, path: Option<Path>) {
        self.add_shape(path, Ink::BLACK, BlendMode::DestinationOut);
    }

    /// Have one color everywhere, instead of what is there.
    pub(super) fn fill_all(&mut self, color: Ink) {
        self.fill_rows((0.0, f64::from(self.size.1)), color);
    }

    /// The same between these heights.
    pub(super) fn fill_rows(&mut self, (top, end): (f64, f64), color: Ink) {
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

    pub(super) fn stroke(&mut self, path: Option<Path>, width: f64, color: Ink) {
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
    pub(super) fn put(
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
}

#[cfg(test)]
mod tests {
    use std::{rc::Rc, time::Duration};

    use tapdraw::{App, Library};

    use super::*;
    use crate::{
        config::Config,
        draw::Labels,
        home::{Home, Pin},
    };

    type Pos = (f64, f64);

    fn dot(canvas: &mut Canvas, y: f32, color: Ink) {
        let mut path = PathBuilder::new();
        path.push_circle(20.0, y, 5.0);
        canvas.fill(path.finish(), color);
    }

    #[test]
    fn only_what_differs_is_painted() {
        let red = Ink::from_rgba8(255, 0, 0, 255);
        let mut canvas = Canvas::new(40.0, 400.0, 1);
        let mut paint = |ys: &[f32]| {
            canvas.describe(|canvas| ys.iter().for_each(|y| dot(canvas, *y, red)));
            canvas.paint()
        };
        let rows = |start, end| Rows { start, end };
        assert_eq!(paint(&[50.0, 200.0]), [rows(0, 400)]);
        assert_eq!(paint(&[50.0, 200.0]), []);
        // It moves, something comes before it, and both are gone.
        assert_eq!(paint(&[50.0, 300.0]), [rows(194, 206), rows(294, 306)]);
        assert_eq!(paint(&[100.0, 50.0, 300.0]), [rows(94, 106)]);
        assert_eq!(paint(&[300.0]), [rows(44, 56), rows(94, 106)]);
        // In another order, something else can be on top.
        assert_eq!(paint(&[300.0, 100.0]), [rows(94, 106)]);
        assert_ne!(paint(&[100.0, 300.0]), []);
    }

    #[test]
    fn a_picture_stays_known_without_its_memory() {
        let mut canvas = Canvas::new(40.0, 40.0, 1);
        let draw = |canvas: &mut Canvas| dot(canvas, 20.0, Ink::WHITE);
        assert!(canvas.describe(draw));
        canvas.paint();
        canvas.rest();
        assert!(!canvas.describe(draw) && !canvas.has_pixels());
        assert!(canvas.describe(|canvas| dot(canvas, 21.0, Ink::WHITE)));
        // The rest of it is gone, so it has to be whole.
        assert_eq!(canvas.paint(), [Rows { start: 0, end: 40 }]);
    }

    /// Follow a finger, where each picture is made from the last one, and compare these with
    /// pictures that are painted from nothing. Returns the part of the rows that was painted.
    fn follow(from: Pos, hold: bool, ways: &[Pos]) -> f64 {
        let names = ["Browser", "Chess", "Draw", "Go", "Mail", "Paint", "Write"];
        let apps = names
            .iter()
            .zip(["Network;", "Game;", "Graphics;"].iter().cycle());
        let apps = apps.map(|(name, categories)| App {
            id: name.to_string(),
            name: name.to_string(),
            categories: categories.to_string(),
            ..App::default()
        });
        let app = |name: &str| Pin::App(name.into());
        let pair = Pin::Pair(["Go".into(), "Mail".into()]);
        let pins = vec![app("Browser"), app("Draw"), pair, app("Paint")];
        let mut home = Home::new(Rc::new(apps.collect()), Rc::new(pins), false);
        home.set_room((1368.0, 856.0));
        home.set_recents(vec![(1, "now".into()), (2, "1 min".into())]);

        let mut labels = Labels::new(&Config::default(), &Library::of(Vec::new()));
        let mut canvas = Canvas::new(1368.0, 856.0, 1);
        let mut whole = Canvas::new(1368.0, 856.0, 1);
        let since = Duration::from_secs(1);
        home.down(0, from, 0.0, since);
        assert_eq!(home.wait(since * 2), hold);
        let mut is_first = true;
        let (mut at, mut painted, mut pictures) = (from, 0, 0);
        for to in ways {
            for step in 1..=6 {
                let part = f64::from(step) / 6.0;
                let pos = (at.0 + (to.0 - at.0) * part, at.1 + (to.1 - at.1) * part);
                home.motion(0, pos, 0.0);
                let places = home.places();
                // Until all names are there.
                let mut is_whole = false;
                while !is_whole {
                    whole.paint_anew(|canvas| is_whole = canvas.home(&mut labels, &home, &places));
                }
                canvas.describe(|canvas| {
                    canvas.home(&mut labels, &home, &places);
                });
                let rows = canvas.paint();
                if !is_first {
                    painted += rows.iter().map(|rows| rows.end - rows.start).sum::<u32>();
                    pictures += 1;
                }
                is_first = false;
                // Curves get slightly other edges where a part of the picture cuts them.
                let pairs = canvas.pixels().iter().zip(whole.pixels());
                let off = pairs.map(|(a, b)| a.abs_diff(*b)).filter(|off| *off > 2);
                let off: Vec<u8> = off.collect();
                let most = off.iter().max().copied().unwrap_or(0);
                let what = format!("{} by {most} at {pos:?}, painted {rows:?}", off.len());
                assert!(most < 120 && off.len() < 3000, "{what}");
            }
            at = *to;
        }
        f64::from(painted) / f64::from(pictures) / 856.0
    }

    #[test]
    fn a_fan_that_is_painted_in_parts_is_whole() {
        let start = (684.0, 820.0);
        let ways = [(560.0, 700.0), (640.0, 560.0), start, (820.0, 640.0)];
        let part = follow(start, false, &ways);
        assert!(part < 0.35, "{part}");
        // Until the first places are forgotten.
        let ways = [(700.0, 780.0), (670.0, 790.0)].repeat(9);
        let part = follow(start, false, &ways);
        assert!(part < 0.15, "{part}");
    }

    #[test]
    fn a_carried_app_that_is_painted_in_parts_is_whole() {
        let ways = [(300.0, 330.0), (900.0, 280.0), (700.0, 640.0)];
        let part = follow((230.0, 300.0), true, &ways);
        assert!(part < 0.45, "{part}");
    }
}
