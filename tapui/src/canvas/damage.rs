//! Vertical row spans and 2D dirty rectangles in physical pixels.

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
    pub(super) fn within(self, other: Self) -> Option<Self> {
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
