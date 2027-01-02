//! Pure-Rust conversion from `Canvas` `DrawStep` values to GLES2 draw commands.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

use tapdraw::tiny_skia::{
    BlendMode, Color as Ink, FillRule, LineCap, Paint, Path, Pixmap, Stroke, Transform,
};

use crate::draw::{Damage, DrawStep, DrawWhat};

/// Blend mode matching premultiplied RGBA output into `DRM_FORMAT_ARGB8888`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuBlend {
    /// Replace destination pixels (`What::Color`, matches `PixmapMut::fill`).
    Replace,
    /// Premultiplied source-over (`GL_ONE, GL_ONE_MINUS_SRC_ALPHA`).
    SourceOver,
    /// Premultiplied cutout (`GL_ZERO, GL_ONE_MINUS_SRC_ALPHA`).
    DestinationOut,
}

/// Convert `tapui`'s BGRA-ordered premultiplied `Ink` into true premultiplied RGBA.
///
/// `tapui::labels::ink` stores `(b, g, r, a)` in `tiny_skia::Color` so CPU writes `[B, G, R, A]`.
/// GLES framebuffers treat channels as RGBA, so we swap red and blue and premultiply by alpha.
pub fn ink_to_premul_rgba(color: Ink) -> [f32; 4] {
    let a = color.alpha();
    [color.blue() * a, color.green() * a, color.red() * a, a]
}

/// Scissor rectangle in top-left physical pixels (matches FBO row-0-at-top layout).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scissor {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Scissor {
    /// Intersection with `other`, returning `None` if empty.
    pub fn intersect(self, other: Self) -> Option<Self> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self
            .x
            .saturating_add(self.w)
            .min(other.x.saturating_add(other.w));
        let y1 = self
            .y
            .saturating_add(self.h)
            .min(other.y.saturating_add(other.h));
        (x0 < x1 && y0 < y1).then_some(Self {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }
}

impl From<Damage> for Scissor {
    fn from(area: Damage) -> Self {
        Self {
            x: area.x as i32,
            y: area.y as i32,
            w: area.w as i32,
            h: area.h as i32,
        }
    }
}

fn hash_f32(v: f32, h: &mut impl Hasher) {
    // Normalize -0.0 to +0.0 so identical geometry hashes identically.
    let bits = if v == 0.0 {
        0.0_f32.to_bits()
    } else {
        v.to_bits()
    };
    bits.hash(h);
}

fn hash_ink(color: Ink, h: &mut impl Hasher) {
    hash_f32(color.red(), h);
    hash_f32(color.green(), h);
    hash_f32(color.blue(), h);
    hash_f32(color.alpha(), h);
}

fn hash_path(path: &Path, h: &mut impl Hasher) {
    path.verbs().len().hash(h);
    for verb in path.verbs() {
        (*verb as u8).hash(h);
    }
    path.points().len().hash(h);
    for pt in path.points() {
        hash_f32(pt.x, h);
        hash_f32(pt.y, h);
    }
}

/// Stable fingerprint for a rasterized `Shape` or `Line` step (allocation-free).
pub fn path_fingerprint(step: &DrawStep<'_>, scale: u32) -> Option<u64> {
    if step.area.w == 0 || step.area.h == 0 {
        return None;
    }
    let mut h = DefaultHasher::new();
    match step.what {
        DrawWhat::Shape { path, color, mode } => {
            0_u8.hash(&mut h);
            let is_cutout = matches!(mode, BlendMode::DestinationOut);
            is_cutout.hash(&mut h);
            let paint_color = if is_cutout { Ink::WHITE } else { color };
            hash_ink(paint_color, &mut h);
            step.area.to_tuple().hash(&mut h);
            scale.hash(&mut h);
            hash_path(path, &mut h);
            Some(h.finish())
        }
        DrawWhat::Line { path, width, color } => {
            1_u8.hash(&mut h);
            hash_f32(width, &mut h);
            hash_ink(color, &mut h);
            step.area.to_tuple().hash(&mut h);
            scale.hash(&mut h);
            hash_path(path, &mut h);
            Some(h.finish())
        }
        _ => None,
    }
}

/// Rasterize a `Shape` or `Line` step to a tight `Pixmap` with its corresponding blend mode.
pub fn rasterize_step(step: &DrawStep<'_>, scale: u32) -> Option<(Pixmap, GpuBlend)> {
    if step.area.w == 0 || step.area.h == 0 {
        return None;
    }
    match step.what {
        DrawWhat::Shape { path, color, mode } => match mode {
            BlendMode::DestinationOut => Some((
                rasterize_fill(path, Ink::WHITE, step.area, scale as f32)?,
                GpuBlend::DestinationOut,
            )),
            _ => Some((
                rasterize_fill(path, color, step.area, scale as f32)?,
                GpuBlend::SourceOver,
            )),
        },
        DrawWhat::Line { path, width, color } => Some((
            rasterize_stroke(path, width, color, step.area, scale as f32)?,
            GpuBlend::SourceOver,
        )),
        _ => None,
    }
}

/// Physical-pixel geometry and color for a `Color` or `Rounded` draw step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoundedQuad {
    pub quad: [f32; 4],
    pub half: [f32; 2],
    pub radii: [f32; 4],
    pub color: [f32; 4],
    pub border: f32,
    pub blend: GpuBlend,
}

/// Convert a `Color` or `Rounded` step into physical-pixel SDF parameters.
pub fn step_to_rounded(step: &DrawStep<'_>, scale: u32) -> Option<RoundedQuad> {
    if step.area.w == 0 || step.area.h == 0 {
        return None;
    }
    let factor = f64::from(scale);
    match step.what {
        DrawWhat::Color(color) => {
            let w = step.area.w as f32;
            let h = step.area.h as f32;
            Some(RoundedQuad {
                quad: [step.area.x as f32, step.area.y as f32, w, h],
                half: [w * 0.5, h * 0.5],
                radii: [0.0; 4],
                color: ink_to_premul_rgba(color),
                border: 0.0,
                blend: GpuBlend::Replace,
            })
        }
        DrawWhat::Rounded {
            place,
            corners,
            color,
            mode,
            stroke,
        } => {
            let border = if stroke > 0.0 {
                stroke * scale as f32
            } else {
                0.0
            };
            // Keep exact sub-pixel centers for stroked borders so 1px hairlines stay crisp;
            // snap filled edges to whole physical pixels to match `fill_rounded_fast_at`.
            let (x0, y0, x1, y1) = if border > 0.0 {
                (
                    place.x * factor,
                    place.y * factor,
                    place.right() * factor,
                    (place.y + place.h) * factor,
                )
            } else {
                (
                    (place.x * factor).round(),
                    (place.y * factor).round(),
                    (place.right() * factor).round(),
                    ((place.y + place.h) * factor).round(),
                )
            };
            let w = (x1 - x0) as f32;
            let h = (y1 - y0) as f32;
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            let max_r = w.min(h) * 0.5;
            let radii = corners.map(|r| ((r * factor) as f32).clamp(0.0, max_r));
            let pad = if border > 0.0 {
                border * 0.5 + 1.0
            } else {
                0.0
            };
            let blend = match mode {
                BlendMode::DestinationOut => GpuBlend::DestinationOut,
                _ => GpuBlend::SourceOver,
            };
            Some(RoundedQuad {
                quad: [
                    x0 as f32 - pad,
                    y0 as f32 - pad,
                    w + 2.0 * pad,
                    h + 2.0 * pad,
                ],
                half: [w * 0.5, h * 0.5],
                radii,
                color: ink_to_premul_rgba(color),
                border,
                blend,
            })
        }
        _ => None,
    }
}

/// Source pixel crop rectangle `(x, y, w, h)`.
pub type CropRect = (u32, u32, u32, u32);

/// Resolve optional sprite crop rectangle to `(src_w, src_h, crop_xywh)`.
pub fn picture_crop(
    pixmap_size: (u32, u32),
    src: Option<tapdraw::tiny_skia::IntRect>,
) -> Option<(u32, u32, Option<CropRect>)> {
    match src {
        Some(rect) => {
            let w = rect.width();
            let h = rect.height();
            if w == 0 || h == 0 {
                return None;
            }
            Some((
                w,
                h,
                Some((rect.x().max(0) as u32, rect.y().max(0) as u32, w, h)),
            ))
        }
        None => Some((pixmap_size.0, pixmap_size.1, None)),
    }
}

fn rasterize_fill(path: &Path, color: Ink, area: Damage, scale: f32) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(area.w, area.h)?;
    let mut paint = Paint {
        anti_alias: true,
        blend_mode: BlendMode::SourceOver,
        ..Paint::default()
    };
    paint.set_color(color);
    let to = Transform::from_scale(scale, scale).post_translate(-(area.x as f32), -(area.y as f32));
    pixmap.fill_path(path, &paint, FillRule::EvenOdd, to, None);
    Some(pixmap)
}

fn rasterize_stroke(
    path: &Path,
    width: f32,
    color: Ink,
    area: Damage,
    scale: f32,
) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(area.w, area.h)?;
    let mut paint = Paint {
        anti_alias: true,
        blend_mode: BlendMode::SourceOver,
        ..Paint::default()
    };
    paint.set_color(color);
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    let to = Transform::from_scale(scale, scale).post_translate(-(area.x as f32), -(area.y as f32));
    pixmap.stroke_path(path, &paint, &stroke, to, None);
    Some(pixmap)
}

#[cfg(test)]
mod tests {
    use tapdraw::tiny_skia::{IntRect, PathBuilder};
    use tapui::{canvas::Canvas, labels::ink, rect::Rect};

    use super::*;

    #[test]
    fn ink_swizzles_bgra_to_premultiplied_rgba() {
        // Pure red in tapui is stored as (b=0, g=0, r=255, a=0.5).
        let half_red = ink([255, 0, 0], 0.5);
        let rgba = ink_to_premul_rgba(half_red);
        assert!((rgba[0] - 0.5).abs() < 1e-5);
        assert!(rgba[1].abs() < 1e-5);
        assert!(rgba[2].abs() < 1e-5);
        assert!((rgba[3] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn rounded_and_clip_produce_snapped_sdf_and_top_left_scissor() {
        let mut canvas = Canvas::new(100.0, 100.0, 2);
        let clip = Rect {
            x: 0.0,
            y: 20.0,
            w: 100.0,
            h: 40.0,
        };
        canvas.describe(|c| {
            c.with_vertical_clip(clip, |c| {
                c.rounded(
                    Rect {
                        x: 10.0,
                        y: 15.0,
                        w: 40.0,
                        h: 20.0,
                    },
                    [30.0, 4.0, 0.0, 2.0],
                    ink([0, 255, 0], 1.0),
                );
            });
        });
        let _ = canvas.commit_described();
        let steps: Vec<_> = canvas.painted_steps().collect();
        assert_eq!(steps.len(), 1);
        let step = &steps[0];
        let scissor = Scissor::from(step.area);
        let r = step_to_rounded(step, 2).expect("expected RoundedQuad");
        // Clipped y range is [20*2, 60*2] = [40, 120]; rect bottom is 35*2+1 = 71.
        assert_eq!(scissor.y, 40);
        assert_eq!(scissor.h, 31);
        assert_eq!(r.quad, [20.0, 30.0, 80.0, 40.0]);
        // Max radius clamped to min(80, 40) / 2 = 20.
        assert_eq!(r.radii, [20.0, 8.0, 0.0, 4.0]);
        assert_eq!(r.color, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(r.border, 0.0);
        assert_eq!(r.blend, GpuBlend::SourceOver);
    }

    #[test]
    fn rounded_cutout_and_stroke_preserve_blend_and_expand_quad() {
        let mut canvas = Canvas::new(100.0, 100.0, 2);
        canvas.describe(|c| {
            c.cut_out_rounded(
                Rect {
                    x: 10.0,
                    y: 20.0,
                    w: 30.0,
                    h: 15.0,
                },
                [4.0; 4],
            );
            c.stroke_rounded(
                Rect {
                    x: 5.5,
                    y: 10.5,
                    w: 20.0,
                    h: 10.0,
                },
                [3.0; 4],
                1.5,
                ink([255, 255, 255], 1.0),
            );
        });
        let _ = canvas.commit_described();
        let steps: Vec<_> = canvas.painted_steps().collect();
        assert_eq!(steps.len(), 2);

        let hole = step_to_rounded(&steps[0], 2).expect("expected RoundedQuad cutout");
        assert_eq!(hole.blend, GpuBlend::DestinationOut);
        assert_eq!(hole.border, 0.0);
        assert_eq!(hole.quad, [20.0, 40.0, 60.0, 30.0]);
        assert_eq!(hole.color, [0.0, 0.0, 0.0, 1.0]);

        let ring = step_to_rounded(&steps[1], 2).expect("expected RoundedQuad stroke");
        assert_eq!(ring.blend, GpuBlend::SourceOver);
        // border = 1.5 * 2 = 3.0 px; pad = 3.0 * 0.5 + 1.0 = 2.5 px.
        // Place at scale 2 is (11.0, 21.0, 40.0, 20.0), expanded to (8.5, 18.5, 45.0, 25.0).
        assert_eq!(ring.border, 3.0);
        assert_eq!(ring.half, [20.0, 10.0]);
        assert_eq!(ring.quad, [8.5, 18.5, 45.0, 25.0]);
    }

    #[test]
    fn cutout_and_cropped_picture_map_to_expected_blend_and_crop() {
        let mut canvas = Canvas::new(40.0, 40.0, 1);
        let pic = std::rc::Rc::new(Pixmap::new(20, 10).unwrap());
        let crop = IntRect::from_xywh(5, 2, 10, 6).unwrap();
        canvas.describe(|c| {
            let mut pb = PathBuilder::new();
            pb.push_circle(10.0, 10.0, 5.0);
            c.cut_out(pb.finish());
            c.put_part(&pic, crop, (20.0, 20.0), 0.75);
        });
        let _ = canvas.commit_described();
        let mut iter = canvas.painted_steps();
        let cut_step = iter.next().unwrap();
        let (_, blend) = rasterize_step(&cut_step, 1).unwrap();
        assert_eq!(blend, GpuBlend::DestinationOut);

        let pic_step = iter.next().unwrap();
        match pic_step.what {
            DrawWhat::Picture {
                pixmap, alpha, src, ..
            } => {
                assert_eq!(
                    picture_crop((pixmap.width(), pixmap.height()), src),
                    Some((10, 6, Some((5, 2, 10, 6))))
                );
                assert!((alpha - 0.75).abs() < 1e-6);
            }
            _ => panic!("expected Picture step"),
        }
    }

    #[test]
    fn path_fingerprint_distinguishes_color_width_offset_and_mode() {
        let mut pb = PathBuilder::new();
        pb.push_circle(10.0, 10.0, 5.0);
        let path = pb.finish().unwrap();
        let area_a = Damage {
            x: 0,
            y: 0,
            w: 20,
            h: 20,
        };
        let area_b = Damage {
            x: 4,
            y: 0,
            w: 20,
            h: 20,
        };
        let red = ink([255, 0, 0], 1.0);
        let blue = ink([0, 0, 255], 1.0);

        let shape = |area, color, mode| DrawStep {
            area,
            what: DrawWhat::Shape {
                path: &path,
                color,
                mode,
            },
        };
        let line = |area, width, color| DrawStep {
            area,
            what: DrawWhat::Line {
                path: &path,
                width,
                color,
            },
        };

        let fp_base = path_fingerprint(&shape(area_a, red, BlendMode::SourceOver), 2).unwrap();
        assert_eq!(
            fp_base,
            path_fingerprint(&shape(area_a, red, BlendMode::SourceOver), 2).unwrap()
        );
        assert_ne!(
            fp_base,
            path_fingerprint(&shape(area_a, blue, BlendMode::SourceOver), 2).unwrap()
        );
        assert_ne!(
            fp_base,
            path_fingerprint(&shape(area_b, red, BlendMode::SourceOver), 2).unwrap()
        );
        assert_ne!(
            fp_base,
            path_fingerprint(&shape(area_a, red, BlendMode::DestinationOut), 2).unwrap()
        );
        assert_ne!(
            fp_base,
            path_fingerprint(&shape(area_a, red, BlendMode::SourceOver), 1).unwrap()
        );
        // Cutouts always rasterize with Ink::WHITE regardless of input color.
        assert_eq!(
            path_fingerprint(&shape(area_a, red, BlendMode::DestinationOut), 2),
            path_fingerprint(&shape(area_a, blue, BlendMode::DestinationOut), 2)
        );

        let fp_line = path_fingerprint(&line(area_a, 2.0, red), 2).unwrap();
        assert_ne!(fp_line, fp_base);
        assert_ne!(
            fp_line,
            path_fingerprint(&line(area_a, 3.0, red), 2).unwrap()
        );

        // Scissor intersection.
        let s1 = Scissor {
            x: 10,
            y: 10,
            w: 20,
            h: 20,
        };
        let s2 = Scissor {
            x: 20,
            y: 15,
            w: 30,
            h: 10,
        };
        assert_eq!(
            s1.intersect(s2),
            Some(Scissor {
                x: 20,
                y: 15,
                w: 10,
                h: 10
            })
        );
        assert_eq!(
            s1.intersect(Scissor {
                x: 30,
                y: 10,
                w: 10,
                h: 10
            }),
            None
        );
    }
}
