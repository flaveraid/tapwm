//! Rounded rectangle path construction and fast pixel-aligned filling.

use tapdraw::tiny_skia::{
    BlendMode, Color as Ink, FillRule, Paint, Path, PathBuilder, Pixmap, PixmapMut, Transform,
};

use crate::rect::Rect;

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

pub(super) fn fill_rounded_fast_at(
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
