//! Geometry for the simplified Home screen: search bar, pinned apps, and flat all-apps grid.
//! All lengths are in logical pixels.

use super::{Home, Thing};
use crate::map::Rect;

const WIDEST: f64 = 1040.0;
const MOST_WIDTH: f64 = 1680.0;
const LEAST_HEIGHT: f64 = 520.0;
const PAD: f64 = 16.0;
const GAP: f64 = 10.0;
const BETWEEN: f64 = 8.0;
const SEARCH_H: f64 = 52.0;
const LOW_SEARCH_H: f64 = 44.0;
const SECTION_H: f64 = 32.0;
const MENU_W: f64 = 180.0;
const MENU_H: f64 = 56.0;
const MENU_PAD: f64 = 6.0;
const EDGE: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    pub cell: f64,
    pub icon: f64,
    pub gap: f64,
    pub side: f64,
    pub search_h: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Heading(&'static str),
    Thing(Thing),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Places {
    pub search: Rect,
    pub list: Rect,
    pub items: Vec<(Item, Rect)>,
    pub max_scroll: f64,
    pub popup: Option<Rect>,
    pub menu_button: Option<Rect>,
}

struct Grid {
    left: f64,
    top: f64,
    width: f64,
    columns: usize,
    cell: f64,
    next: usize,
}

impl Grid {
    fn place(&mut self) -> Rect {
        let w = (self.width - (self.columns as f64 - 1.0) * BETWEEN) / self.columns as f64;
        let (col, row) = (self.next % self.columns, self.next / self.columns);
        self.next += 1;
        Rect {
            x: self.left + col as f64 * (w + BETWEEN),
            y: self.top + row as f64 * (self.cell + BETWEEN),
            w,
            h: self.cell,
        }
    }

    fn end(&self) -> f64 {
        if self.next == 0 {
            return self.top;
        }
        self.top + self.next.div_ceil(self.columns) as f64 * (self.cell + BETWEEN)
    }
}

impl Home {
    pub fn size(&self) -> (f64, f64) {
        let (width, height) = self.room;
        (width.clamp(200.0, MOST_WIDTH), height.max(120.0))
    }

    pub fn sizes(&self) -> Sizes {
        let (width, height) = self.size();
        let is_low = height < LEAST_HEIGHT;
        let side = if width <= 820.0 { 12.0 } else { 20.0 };
        let (cell, icon, search_h) = if is_low {
            (76.0, 36.0, LOW_SEARCH_H)
        } else if width <= 560.0 {
            (88.0, 42.0, SEARCH_H)
        } else {
            (100.0, 46.0, SEARCH_H)
        };
        Sizes {
            cell,
            icon,
            gap: GAP,
            side,
            search_h,
        }
    }

    pub fn places(&self) -> Places {
        let sizes = self.sizes();
        let (width, height) = self.size();
        let whole = (width - 2.0 * sizes.side).min(WIDEST);
        let left = ((width - whole) / 2.0).round();
        let top = if height < LEAST_HEIGHT { 6.0 } else { PAD };

        let search = Rect {
            x: left,
            y: top,
            w: whole,
            h: sizes.search_h,
        };
        let list_y = search.y + search.h + sizes.gap;
        let list = Rect {
            x: left,
            y: list_y,
            w: whole,
            h: (height - list_y - top).max(0.0),
        };

        let min_cell_w = if height < LEAST_HEIGHT { 84.0 } else { 112.0 };
        let columns = ((list.w + BETWEEN) / (min_cell_w + BETWEEN))
            .floor()
            .clamp(1.0, 8.0) as usize;

        let mut raw = Vec::new();
        let mut y = 0.0;
        let pinned = self.pinned_apps();
        if !pinned.is_empty() {
            raw.push((
                Item::Heading("Pinned"),
                Rect {
                    x: list.x,
                    y,
                    w: list.w,
                    h: SECTION_H,
                },
            ));
            y += SECTION_H;
            let mut grid = Grid {
                left: list.x,
                top: y,
                width: list.w,
                columns,
                cell: sizes.cell,
                next: 0,
            };
            for (pin_index, _) in pinned {
                raw.push((Item::Thing(Thing::Pinned(pin_index)), grid.place()));
            }
            y = grid.end() + sizes.gap;
        }

        if self.apps.is_empty() {
            raw.push((
                Item::Heading("No apps installed"),
                Rect {
                    x: list.x,
                    y,
                    w: list.w,
                    h: SECTION_H,
                },
            ));
            y += SECTION_H;
        } else {
            raw.push((
                Item::Heading("All apps"),
                Rect {
                    x: list.x,
                    y,
                    w: list.w,
                    h: SECTION_H,
                },
            ));
            y += SECTION_H;
            let mut grid = Grid {
                left: list.x,
                top: y,
                width: list.w,
                columns,
                cell: sizes.cell,
                next: 0,
            };
            for index in 0..self.apps.len() {
                raw.push((Item::Thing(Thing::App(index)), grid.place()));
            }
            y = grid.end();
        }

        let content_h = y;
        let max_scroll = (content_h - list.h).max(0.0);
        let scroll = self.scroll.offset().clamp(0.0, max_scroll);
        let items = raw
            .into_iter()
            .filter_map(|(item, rect)| {
                let rect = Rect {
                    y: list.y + rect.y - scroll,
                    ..rect
                };
                (rect.y + rect.h > list.y && rect.y < list.y + list.h).then_some((item, rect))
            })
            .collect();

        let (popup, menu_button) = self.place_popup((width, height));
        Places {
            search,
            list,
            items,
            max_scroll,
            popup,
            menu_button,
        }
    }

    fn place_popup(&self, (width, height): (f64, f64)) -> (Option<Rect>, Option<Rect>) {
        let Some((_, by)) = &self.popup else {
            return (None, None);
        };
        let w = MENU_W.min(width - 2.0 * EDGE).max(80.0);
        let h = MENU_H.min(height - 2.0 * EDGE).max(36.0);
        let above = by.y - h - BETWEEN;
        let below = by.y + by.h + BETWEEN;
        let y = if above >= EDGE || below + h > height {
            above
        } else {
            below
        };
        let popup = Rect {
            x: (by.x + (by.w - w) / 2.0).clamp(EDGE, (width - w - EDGE).max(EDGE)),
            y: y.clamp(EDGE.min((height - h).max(0.0)), (height - h).max(0.0)),
            w,
            h,
        };
        let button = Rect {
            x: popup.x + MENU_PAD,
            y: popup.y + MENU_PAD,
            w: (popup.w - 2.0 * MENU_PAD).max(1.0),
            h: (popup.h - 2.0 * MENU_PAD).max(1.0),
        };
        (Some(popup), Some(button))
    }
}
