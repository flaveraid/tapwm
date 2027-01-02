//! Pure-Rust conversion from `Canvas` `DrawStep` values to GLES2 draw commands.

use std::rc::Rc;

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

/// A single GPU draw command produced from a [`DrawStep`].
pub enum GpuCmd<'a> {
    Rounded {
        scissor: Scissor,
        /// Quad bounds `[x, y, w, h]` in physical pixels (expanded 1px for SDF AA).
        quad: [f32; 4],
        /// Half-size `[w/2, h/2]` of the exact rounded rectangle in physical pixels.
        half: [f32; 2],
        /// Corner radii `[tl, tr, br, bl]` in physical pixels, clamped to `min(w, h) / 2`.
        radii: [f32; 4],
        /// Premultiplied true RGBA color.
        color: [f32; 4],
        blend: GpuBlend,
    },
    Texture {
        scissor: Scissor,
        /// Destination quad `[x, y, w, h]` in physical pixels.
        quad: [f32; 4],
        /// Optional crop rectangle `(x, y, w, h)` in sprite pixels.
        src: Option<(u32, u32, u32, u32)>,
        pixmap: TextureSource<'a>,
        alpha: f32,
        linear: bool,
        blend: GpuBlend,
    },
}

/// Either a borrowed cached `Rc<Pixmap>` or a freshly rasterized path patch.
pub enum TextureSource<'a> {
    Cached(&'a Rc<Pixmap>),
    Owned(Pixmap),
}

/// Convert a [`DrawStep`] into a [`GpuCmd`], returning `None` if empty or degenerate.
pub fn step_to_cmd<'a>(step: DrawStep<'a>, scale: u32) -> Option<GpuCmd<'a>> {
    if step.area.w == 0 || step.area.h == 0 {
        return None;
    }
    let scissor = Scissor::from(step.area);
    let factor = f64::from(scale);
    match step.what {
        DrawWhat::Color(color) => {
            let x = step.area.x as f32;
            let y = step.area.y as f32;
            let w = step.area.w as f32;
            let h = step.area.h as f32;
            Some(GpuCmd::Rounded {
                scissor,
                quad: [x, y, w, h],
                half: [w * 0.5, h * 0.5],
                radii: [0.0; 4],
                color: ink_to_premul_rgba(color),
                blend: GpuBlend::Replace,
            })
        }
        DrawWhat::Rounded {
            place,
            corners,
            color,
        } => {
            // Snap edges to whole physical pixels to match `fill_rounded_fast_at`.
            let x0 = (place.x * factor).round();
            let y0 = (place.y * factor).round();
            let x1 = (place.right() * factor).round();
            let y1 = ((place.y + place.h) * factor).round();
            let w = (x1 - x0) as f32;
            let h = (y1 - y0) as f32;
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            let max_r = w.min(h) * 0.5;
            let radii = corners.map(|r| ((r * factor) as f32).clamp(0.0, max_r));
            Some(GpuCmd::Rounded {
                scissor,
                quad: [x0 as f32, y0 as f32, w, h],
                half: [w * 0.5, h * 0.5],
                radii,
                color: ink_to_premul_rgba(color),
                blend: GpuBlend::SourceOver,
            })
        }
        DrawWhat::Shape { path, color, mode } => {
            let (pixmap, blend) = match mode {
                BlendMode::DestinationOut => (
                    rasterize_fill(path, Ink::WHITE, step.area, scale as f32)?,
                    GpuBlend::DestinationOut,
                ),
                _ => (
                    rasterize_fill(path, color, step.area, scale as f32)?,
                    GpuBlend::SourceOver,
                ),
            };
            Some(GpuCmd::Texture {
                scissor,
                quad: [
                    step.area.x as f32,
                    step.area.y as f32,
                    step.area.w as f32,
                    step.area.h as f32,
                ],
                src: None,
                pixmap: TextureSource::Owned(pixmap),
                alpha: 1.0,
                linear: false,
                blend,
            })
        }
        DrawWhat::Line { path, width, color } => {
            let pixmap = rasterize_stroke(path, width, color, step.area, scale as f32)?;
            Some(GpuCmd::Texture {
                scissor,
                quad: [
                    step.area.x as f32,
                    step.area.y as f32,
                    step.area.w as f32,
                    step.area.h as f32,
                ],
                src: None,
                pixmap: TextureSource::Owned(pixmap),
                alpha: 1.0,
                linear: false,
                blend: GpuBlend::SourceOver,
            })
        }
        DrawWhat::Picture {
            pixmap,
            at: (left, top),
            zoom,
            alpha,
            src,
        } => {
            if alpha <= 0.0 || zoom <= 0.0 {
                return None;
            }
            let (sw, sh, crop) = match src {
                Some(rect) => {
                    let w = rect.width();
                    let h = rect.height();
                    if w == 0 || h == 0 {
                        return None;
                    }
                    (
                        w,
                        h,
                        Some((rect.x().max(0) as u32, rect.y().max(0) as u32, w, h)),
                    )
                }
                None => (pixmap.width(), pixmap.height(), None),
            };
            let w = sw as f32 * zoom;
            let h = sh as f32 * zoom;
            Some(GpuCmd::Texture {
                scissor,
                quad: [left, top, w, h],
                src: crop,
                pixmap: TextureSource::Cached(pixmap),
                alpha,
                linear: (zoom - 1.0).abs() >= f32::EPSILON,
                blend: GpuBlend::SourceOver,
            })
        }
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
        let Some(GpuCmd::Rounded {
            scissor,
            quad,
            radii,
            color,
            blend,
            ..
        }) = step_to_cmd(steps.into_iter().next().unwrap(), 2)
        else {
            panic!("expected Rounded command");
        };
        // Clipped y range is [20*2, 60*2] = [40, 120]; rect bottom is 35*2+1 = 71.
        assert_eq!(scissor.y, 40);
        assert_eq!(scissor.h, 31);
        assert_eq!(quad, [20.0, 30.0, 80.0, 40.0]);
        // Max radius clamped to min(80, 40) / 2 = 20.
        assert_eq!(radii, [20.0, 8.0, 0.0, 4.0]);
        assert_eq!(color, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(blend, GpuBlend::SourceOver);
    }

    #[test]
    fn cutout_and_cropped_picture_map_to_expected_blend_and_crop() {
        let mut canvas = Canvas::new(40.0, 40.0, 1);
        let pic = Rc::new(Pixmap::new(20, 10).unwrap());
        let crop = IntRect::from_xywh(5, 2, 10, 6).unwrap();
        canvas.describe(|c| {
            let mut pb = PathBuilder::new();
            pb.push_circle(10.0, 10.0, 5.0);
            c.cut_out(pb.finish());
            c.put_part(&pic, crop, (20.0, 20.0), 0.75);
        });
        let _ = canvas.commit_described();
        let mut iter = canvas.painted_steps();
        let cut = step_to_cmd(iter.next().unwrap(), 1).unwrap();
        assert!(matches!(
            cut,
            GpuCmd::Texture {
                blend: GpuBlend::DestinationOut,
                ..
            }
        ));
        let pic_cmd = step_to_cmd(iter.next().unwrap(), 1).unwrap();
        match pic_cmd {
            GpuCmd::Texture {
                src,
                alpha,
                linear,
                blend,
                ..
            } => {
                assert_eq!(src, Some((5, 2, 10, 6)));
                assert!((alpha - 0.75).abs() < 1e-6);
                assert!(!linear);
                assert_eq!(blend, GpuBlend::SourceOver);
            }
            _ => panic!("expected Texture command"),
        }
    }
}
