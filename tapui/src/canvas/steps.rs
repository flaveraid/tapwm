//! Draw step representation, fingerprinting, diffing, and CPU rasterization.

use std::{
    collections::{hash_map::DefaultHasher, HashMap, VecDeque},
    hash::{Hash, Hasher},
    rc::Rc,
};

use tapdraw::tiny_skia::{
    BlendMode, Color as Ink, FillRule, FilterQuality, IntRect, LineCap, Paint, Path, Pattern,
    Pixmap, PixmapMut, PixmapPaint, SpreadMode, Stroke, Transform,
};

use super::{
    damage::Damage,
    rounded::{fill_rounded_fast_at, rounded_path},
};
use crate::rect::Rect;

/// A picture on the canvas, compared by shared allocation identity.
pub(super) struct Picture(pub(super) Rc<Pixmap>);

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(PartialEq)]
pub(super) enum What {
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
pub(super) struct Step {
    /// Tight bounds in physical pixels where it can change anything (already clipped).
    pub(super) area: Damage,
    pub(super) what: What,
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

/// Read-only view of one step described on a [`Canvas`](super::Canvas).
pub struct DrawStep<'a> {
    pub area: Damage,
    pub what: DrawWhat<'a>,
}

fn hash_ink(color: &Ink, h: &mut impl Hasher) {
    color.red().to_bits().hash(h);
    color.green().to_bits().hash(h);
    color.blue().to_bits().hash(h);
    color.alpha().to_bits().hash(h);
}

impl Step {
    pub(super) fn as_draw_step(&self) -> DrawStep<'_> {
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
    pub(super) fn paint(&self, pixels: &mut [u8], dest: Damage, scale: f32) {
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
pub(super) fn changed_rects(old: &[Step], new: &[Step]) -> Vec<Damage> {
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
