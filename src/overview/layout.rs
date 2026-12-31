//! Where screenfuls go: the row, the grid, and the parts for other screens.

use smithay::utils::{Logical, Point, Rectangle, Size};

use super::Rect;
use crate::monitors::Side;

/// Room around the screenfuls, as a fraction of the width.
const MARGIN: f64 = 0.03;
/// Largest size of a screenful from another screen, for when there are few.
const MAX_ZOOM: f64 = 0.6;
/// Size of a screenful in the row. Those next to the one in the middle show in part.
const ROW_ZOOM: f64 = 0.58;
/// How much of the screen goes to the other screens on one side.
const ZONE: f64 = 0.24;
/// Room around these parts, in logical pixels.
const ZONE_MARGIN: f64 = 12.0;

/// The part for each of the other screens, given the side that it is on, and what is left.
pub fn divide(area: Rect, sides: &[Side]) -> (Rect, Vec<Rect>) {
    let has = |side| sides.contains(&side);
    let (across, down) = (area.size.w * ZONE, area.size.h * ZONE);
    let start = |side, room| if has(side) { room } else { 0.0 };
    let (left, top) = (start(Side::Left, across), start(Side::Above, down));
    let (right, bottom) = (start(Side::Right, across), start(Side::Below, down));
    let rest = Rectangle::new(
        area.loc + Point::from((left, top)),
        (area.size.w - left - right, area.size.h - top - bottom).into(),
    );
    let zones = sides.iter().enumerate().map(|(index, side)| {
        // Several on one side share it.
        let before = sides[..index].iter().filter(|s| *s == side).count() as f64;
        let share = 1.0 / sides.iter().filter(|s| *s == side).count() as f64;
        let (x, y) = (area.size.w * share * before, area.size.h * share * before);
        let (corner, size) = match side {
            Side::Left => ((0.0, y), (across, area.size.h * share)),
            Side::Right => ((area.size.w - across, y), (across, area.size.h * share)),
            Side::Above => ((x, 0.0), (area.size.w * share, down)),
            Side::Below => ((x, area.size.h - down), (area.size.w * share, down)),
        };
        let margin = Point::from((ZONE_MARGIN, ZONE_MARGIN));
        let size = Size::from(size) - margin.upscale(2.0).to_size();
        Rectangle::new(area.loc + Point::from(corner) + margin, size)
    });
    (rest, zones.collect())
}

/// Places in one row with the shape of a `screen`, for `count` screenfuls, where number `view`
/// is in the middle. Also returns how far it is from one to the next.
pub(super) fn row(
    count: usize,
    area: Rect,
    screen: Size<f64, Logical>,
    footer: f64,
    view: f64,
) -> (Vec<Rect>, f64) {
    let Size { w, h, .. } = area.size;
    let margin = w * MARGIN;
    let below = margin.max(footer);
    let across = w * ROW_ZOOM / screen.w;
    let down = (h - margin - below) / screen.h;
    let size = screen.upscale(across.min(down).clamp(0.01, ROW_ZOOM));
    let pitch = size.w + margin;
    // It looks centred if what is below it counts, but only beyond the usual margin.
    let top = (h - size.h - (below - margin)) / 2.0;
    let place = |index: usize| {
        let left = (w - size.w) / 2.0 + (index as f64 - view) * pitch;
        Rectangle::new(area.loc + Point::from((left, top)), size)
    };
    ((0..count).map(place).collect(), pitch)
}

/// Rows of places with the shape of a `screen`, as large as fits, for `count` screenfuls. Each
/// has at least `footer` of room below it.
pub(super) fn grid(count: usize, area: Rect, screen: Size<f64, Logical>, footer: f64) -> Vec<Rect> {
    if count == 0 {
        return Vec::new();
    }
    let Size { w, h, .. } = area.size;
    let margin = w * MARGIN;
    let below = margin.max(footer);
    let fit = |columns: usize| {
        let rows = count.div_ceil(columns);
        let (columns, rows) = (columns as f64, rows as f64);
        let across = (w - margin * (columns + 1.0)) / columns / screen.w;
        let down = (h - margin - below * rows) / rows / screen.h;
        across.min(down).clamp(0.01, MAX_ZOOM)
    };
    let columns = (1..=count)
        // With equal sizes, prefer a wide row.
        .max_by(|a, b| fit(*a).total_cmp(&fit(*b)))
        .unwrap_or(1);
    let size = screen.upscale(fit(columns));
    let rows = count.div_ceil(columns);
    let total = |n: usize, one: f64, gap: f64| n as f64 * one + (n - 1) as f64 * gap;
    // Rows look centred if what is below the last one counts, but only the part beyond the
    // usual margin.
    let height = total(rows, size.h, below) + below - margin;
    (0..count)
        .map(|index| {
            let (row, column) = (index / columns, index % columns);
            let in_row = (count - row * columns).min(columns);
            let left = (w - total(in_row, size.w, margin)) / 2.0;
            let top = (h - height) / 2.0;
            let corner = Point::from((
                left + column as f64 * (size.w + margin),
                top + row as f64 * (size.h + below),
            ));
            Rectangle::new(area.loc + corner, size)
        })
        .collect()
}
