//! A picture that is described first and painted after that. What is described gets compared
//! with the last picture, so that only the rows that differ are painted and sent.

use std::{
    collections::{hash_map::DefaultHasher, HashMap, VecDeque},
    hash::{Hash, Hasher},
    rc::Rc,
};

use tapdraw::tiny_skia::{
    BlendMode, Color as Ink, FillRule, FilterQuality, IntRect, IntSize, LineCap, Paint, Path,
    PathBuilder, Pattern, Pixmap, PixmapMut, PixmapPaint, SpreadMode, Stroke, Transform,
};

#[cfg(feature = "clock")]
use crate::{
    clock::{Battery, Now},
    labels::{BATTERY, BETWEEN, BOLT, LOW, NORMAL},
};
use crate::{
    config::Color,
    labels::{ink, Labels, Style},
    rect::Rect,
};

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

/// A 2D dirty rectangle of the picture, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Damage {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Damage {
    pub fn right(self) -> u32 {
        self.x.saturating_add(self.w)
    }

    pub fn bottom(self) -> u32 {
        self.y.saturating_add(self.h)
    }

    pub fn rows(self) -> Rows {
        Rows {
            start: self.y,
            end: self.bottom(),
        }
    }

    pub fn to_tuple(self) -> (u32, u32, u32, u32) {
        (self.x, self.y, self.w, self.h)
    }

    /// Intersection with `other`, if non-empty.
    pub fn within(self, other: Self) -> Option<Self> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        (x0 < x1 && y0 < y1).then_some(Self {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }

    pub fn intersects(self, other: Self) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    /// Merge overlapping or nearby rectangles without turning distant edits into one huge box.
    pub fn joined(all: Vec<Self>) -> Vec<Self> {
        const CLOSE: u32 = 8;
        let mut joined: Vec<(u32, u32, u32, u32)> = Vec::new();
        for area in all {
            if area.w == 0 || area.h == 0 {
                continue;
            }
            let mut rect = (area.x, area.y, area.right(), area.bottom());
            let mut i = 0;
            while i < joined.len() {
                let other = joined[i];
                let near_x = rect.0 <= other.2.saturating_add(CLOSE)
                    && other.0 <= rect.2.saturating_add(CLOSE);
                let near_y = rect.1 <= other.3.saturating_add(CLOSE)
                    && other.1 <= rect.3.saturating_add(CLOSE);
                if near_x && near_y {
                    let merged = (
                        rect.0.min(other.0),
                        rect.1.min(other.1),
                        rect.2.max(other.2),
                        rect.3.max(other.3),
                    );
                    let px = |r: (u32, u32, u32, u32)| u64::from(r.2 - r.0) * u64::from(r.3 - r.1);
                    if px(merged) <= (px(rect) + px(other)).saturating_add(4096) {
                        rect = merged;
                        joined.swap_remove(i);
                        i = 0;
                        continue;
                    }
                }
                i += 1;
            }
            joined.push(rect);
        }
        joined
            .into_iter()
            .map(|(x0, y0, x1, y1)| Self {
                x: x0,
                y: y0,
                w: x1 - x0,
                h: y1 - y0,
            })
            .collect()
    }
}

/// A picture on the canvas, compared by shared allocation identity.
struct Picture(Rc<Pixmap>);

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(PartialEq)]
enum What {
    /// One color everywhere, instead of what was there.
    Color(Ink),
    /// A solid or stroked rounded rectangle, or a rounded cutout (`DestinationOut`).
    Rounded {
        place: Rect,
        corners: [f64; 4],
        color: Ink,
        mode: BlendMode,
        /// Logical stroke width (`0.0` = filled, `> 0.0` = centered outline).
        stroke: f32,
    },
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
    /// With its upper left corner there, in pixels, optionally cropped to `src`.
    Picture {
        picture: Picture,
        at: (f32, f32),
        zoom: f32,
        alpha: f32,
        src: Option<IntRect>,
    },
}

/// One thing after the other makes the picture.
#[derive(PartialEq)]
struct Step {
    /// Tight bounds in physical pixels where it can change anything (already clipped).
    area: Damage,
    what: What,
}

/// Read-only view of what a [`DrawStep`] draws.
pub enum DrawWhat<'a> {
    Color(Ink),
    Rounded {
        place: Rect,
        corners: [f64; 4],
        color: Ink,
        mode: BlendMode,
        stroke: f32,
    },
    Shape {
        path: &'a Path,
        color: Ink,
        mode: BlendMode,
    },
    Line {
        path: &'a Path,
        width: f32,
        color: Ink,
    },
    Picture {
        pixmap: &'a Rc<Pixmap>,
        at: (f32, f32),
        zoom: f32,
        alpha: f32,
        src: Option<IntRect>,
    },
}

/// Read-only view of one step described on a [`Canvas`].
pub struct DrawStep<'a> {
    pub area: Damage,
    pub what: DrawWhat<'a>,
}

impl Step {
    fn as_draw_step(&self) -> DrawStep<'_> {
        let what = match &self.what {
            What::Color(color) => DrawWhat::Color(*color),
            What::Rounded {
                place,
                corners,
                color,
                mode,
                stroke,
            } => DrawWhat::Rounded {
                place: *place,
                corners: *corners,
                color: *color,
                mode: *mode,
                stroke: *stroke,
            },
            What::Shape { path, color, mode } => DrawWhat::Shape {
                path,
                color: *color,
                mode: *mode,
            },
            What::Line { path, width, color } => DrawWhat::Line {
                path,
                width: *width,
                color: *color,
            },
            What::Picture {
                picture,
                at,
                zoom,
                alpha,
                src,
            } => DrawWhat::Picture {
                pixmap: &picture.0,
                at: *at,
                zoom: *zoom,
                alpha: *alpha,
                src: *src,
            },
        };
        DrawStep {
            area: self.area,
            what,
        }
    }
}

fn hash_ink(color: &Ink, h: &mut impl Hasher) {
    color.red().to_bits().hash(h);
    color.green().to_bits().hash(h);
    color.blue().to_bits().hash(h);
    color.alpha().to_bits().hash(h);
}

impl Step {
    fn fingerprint(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.area.to_tuple().hash(&mut h);
        match &self.what {
            What::Color(color) => {
                0_u8.hash(&mut h);
                hash_ink(color, &mut h);
            }
            What::Rounded {
                place,
                corners,
                color,
                mode,
                stroke,
            } => {
                1_u8.hash(&mut h);
                for v in [place.x, place.y, place.w, place.h] {
                    v.to_bits().hash(&mut h);
                }
                for v in corners {
                    v.to_bits().hash(&mut h);
                }
                hash_ink(color, &mut h);
                (*mode as u8).hash(&mut h);
                stroke.to_bits().hash(&mut h);
            }
            What::Shape { path, color, mode } => {
                2_u8.hash(&mut h);
                let b = path.bounds();
                for v in [b.left(), b.top(), b.right(), b.bottom()] {
                    v.to_bits().hash(&mut h);
                }
                path.len().hash(&mut h);
                (*mode as u8).hash(&mut h);
                hash_ink(color, &mut h);
            }
            What::Line { path, width, color } => {
                3_u8.hash(&mut h);
                let b = path.bounds();
                for v in [b.left(), b.top(), b.right(), b.bottom()] {
                    v.to_bits().hash(&mut h);
                }
                width.to_bits().hash(&mut h);
                hash_ink(color, &mut h);
            }
            What::Picture {
                picture,
                at: (x, y),
                zoom,
                alpha,
                src,
            } => {
                4_u8.hash(&mut h);
                Rc::as_ptr(&picture.0).hash(&mut h);
                x.to_bits().hash(&mut h);
                y.to_bits().hash(&mut h);
                zoom.to_bits().hash(&mut h);
                alpha.to_bits().hash(&mut h);
                src.map(|r| (r.x(), r.y(), r.width(), r.height()))
                    .hash(&mut h);
            }
        }
        h.finish()
    }

    /// Paint the part of this step intersecting `dest`, where `pixels` covers `dest`.
    fn paint(&self, pixels: &mut [u8], dest: Damage, scale: f32) {
        let Some(own) = self.area.within(dest) else {
            return;
        };
        let row_bytes = dest.w as usize * 4;
        let start = (own.y - dest.y) as usize * row_bytes;
        let end = (own.bottom() - dest.y) as usize * row_bytes;
        let part = &mut pixels[start..end];
        let height = own.h;
        if let What::Color(color) = &self.what {
            let canvas = PixmapMut::from_bytes(part, dest.w, height);
            canvas
                .into_iter()
                .for_each(|mut canvas| canvas.fill(*color));
            return;
        }
        let Some(mut canvas) = PixmapMut::from_bytes(part, dest.w, height) else {
            return;
        };
        let x_shift = -(dest.x as f32);
        let y_shift = -(own.y as f32);
        let to = Transform::from_scale(scale, scale).post_translate(x_shift, y_shift);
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
            What::Rounded {
                place,
                corners,
                color,
                mode,
                stroke,
            } => {
                if *stroke > 0.0 {
                    if let Some(path) = rounded_path(*place, *corners) {
                        let stroke = Stroke {
                            width: *stroke,
                            ..Stroke::default()
                        };
                        canvas.stroke_path(&path, &paint(color, *mode), &stroke, to, None);
                    }
                } else {
                    fill_rounded_fast_at(
                        &mut canvas,
                        scale as u32,
                        (x_shift, y_shift),
                        *place,
                        *corners,
                        *color,
                        *mode,
                    );
                }
            }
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
                src,
            } => {
                let picture = picture.0.as_ref().as_ref();
                let left = left + x_shift;
                let top = top + y_shift;
                if let Some(src) = src {
                    let dest_rect = tapdraw::tiny_skia::Rect::from_xywh(
                        left,
                        top,
                        src.width() as f32 * *zoom,
                        src.height() as f32 * *zoom,
                    );
                    if let Some(dest_rect) = dest_rect {
                        let quality = if *zoom == 1.0 {
                            FilterQuality::Nearest
                        } else {
                            FilterQuality::Bilinear
                        };
                        let to = Transform::from_translate(-(src.x() as f32), -(src.y() as f32))
                            .post_scale(*zoom, *zoom)
                            .post_translate(left, top);
                        let shader = Pattern::new(picture, SpreadMode::Pad, quality, *alpha, to);
                        let paint = Paint {
                            shader,
                            anti_alias: false,
                            blend_mode: BlendMode::SourceOver,
                            ..Paint::default()
                        };
                        canvas.fill_rect(dest_rect, &paint, Transform::identity(), None);
                    }
                } else {
                    let mut paint = PixmapPaint {
                        opacity: *alpha,
                        ..PixmapPaint::default()
                    };
                    if *zoom == 1.0 {
                        let to = Transform::identity();
                        canvas.draw_pixmap(left as i32, top as i32, picture, &paint, to, None);
                    } else {
                        paint.quality = FilterQuality::Bilinear;
                        let to = Transform::from_scale(*zoom, *zoom).post_translate(left, top);
                        canvas.draw_pixmap(0, 0, picture, &paint, to, None);
                    }
                }
            }
        }
    }
}

/// The 2D regions where these step lists differ, preserving draw order in O(N) time.
fn changed_rects(old: &[Step], new: &[Step]) -> Vec<Damage> {
    let mut prefix = 0;
    let shared = old.len().min(new.len());
    while prefix < shared && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut old_end = old.len();
    let mut new_end = new.len();
    while old_end > prefix && new_end > prefix && old[old_end - 1] == new[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }
    let old_mid = &old[prefix..old_end];
    let new_mid = &new[prefix..new_end];
    if old_mid.is_empty() && new_mid.is_empty() {
        return Vec::new();
    }
    let mut changed = Vec::new();
    if old_mid.is_empty() {
        changed.extend(new_mid.iter().map(|step| step.area));
        return Damage::joined(changed);
    }
    if new_mid.is_empty() {
        changed.extend(old_mid.iter().map(|step| step.area));
        return Damage::joined(changed);
    }
    let mut index: HashMap<u64, VecDeque<usize>> = HashMap::with_capacity(old_mid.len());
    for (i, step) in old_mid.iter().enumerate() {
        index.entry(step.fingerprint()).or_default().push_back(i);
    }
    let mut cursor = 0;
    for step in new_mid {
        let mut matched = None;
        if let Some(bucket) = index.get_mut(&step.fingerprint()) {
            while bucket.front().is_some_and(|&i| i < cursor) {
                bucket.pop_front();
            }
            if let Some(pos) = bucket.iter().position(|&i| old_mid[i] == *step) {
                matched = Some(bucket[pos]);
            }
        }
        match matched {
            Some(gone) => {
                changed.extend(old_mid[cursor..gone].iter().map(|step| step.area));
                cursor = gone + 1;
            }
            None => changed.push(step.area),
        }
    }
    changed.extend(old_mid[cursor..].iter().map(|step| step.area));
    Damage::joined(changed)
}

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
        self.stroke_rounded(outline, [3.5; 4], 1.5, ink(colors.text, 0.6 * shown));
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
    fill_flat_rect_at(
        &mut pixmap.as_mut(),
        scale,
        (0.0, 0.0),
        place,
        color,
        BlendMode::SourceOver,
    );
}

fn fill_flat_rect_at(
    pixmap: &mut PixmapMut,
    scale: u32,
    (x_shift, y_shift): (f32, f32),
    place: Rect,
    color: Ink,
    mode: BlendMode,
) {
    let factor = f64::from(scale);
    let [left, top, right, bottom] =
        [place.x, place.y, place.right(), place.y + place.h].map(|at| (at * factor).round());
    let rect = tapdraw::tiny_skia::Rect::from_ltrb(
        left as f32 + x_shift,
        top as f32 + y_shift,
        right as f32 + x_shift,
        bottom as f32 + y_shift,
    );
    let mut paint = Paint {
        anti_alias: false,
        blend_mode: mode,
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
    fill_rounded_fast_at(
        &mut pixmap.as_mut(),
        scale,
        (0.0, 0.0),
        place,
        corners,
        color,
        BlendMode::SourceOver,
    );
}

fn fill_rounded_fast_at(
    pixmap: &mut PixmapMut,
    scale: u32,
    shift: (f32, f32),
    place: Rect,
    corners: [f64; 4],
    color: Ink,
    mode: BlendMode,
) {
    if place.w <= 0.0 || place.h <= 0.0 {
        return;
    }
    let factor = f64::from(scale);
    let snap = |length: f64| (length * factor).round() / factor;
    let (x, y) = (snap(place.x), snap(place.y));
    let place = Rect {
        x,
        y,
        w: snap(place.right()) - x,
        h: snap(place.y + place.h) - y,
    };
    if place.w <= 0.0 || place.h <= 0.0 {
        return;
    }
    let largest = corners.into_iter().fold(0.0, f64::max);
    let edge = largest.ceil();
    if edge <= 0.0 {
        fill_flat_rect_at(pixmap, scale, shift, place, color, mode);
        return;
    }
    let to = Transform::from_scale(scale as f32, scale as f32).post_translate(shift.0, shift.1);
    let fill_path = |pixmap: &mut PixmapMut, path: Option<Path>| {
        let Some(path) = path else { return };
        let mut paint = Paint {
            blend_mode: mode,
            ..Paint::default()
        };
        paint.set_color(color);
        pixmap.fill_path(&path, &paint, FillRule::Winding, to, None);
    };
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
    fill_flat_rect_at(pixmap, scale, shift, middle, color, mode);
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
        fill_flat_rect_at(pixmap, scale, shift, between, color, mode);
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
