//! Where everything goes on Home's responsive 12-column widget grid. All lengths are in logical
//! pixels.

use super::{
    category::Category,
    layout::{AppsSource, ViewMode, WidgetKind, DEFAULT_ROWS, GRID_COLS},
    pins::Pin,
    Home, Popup, Thing,
};
use crate::{bands::Row, map::Rect};

/// Maximum content width; fingers outside it can still swipe the strip.
const WIDEST: f64 = 1080.0;
const MOST_WIDTH: f64 = 1680.0;
const GAP: f64 = 10.0;
const LOW_GAP: f64 = 6.0;
/// Between two items in an apps container, and inner padding.
const BETWEEN: f64 = 6.0;
const PAD: f64 = 10.0;
const BUTTON: f64 = 44.0;
const SECTION: f64 = 42.0;
const HINT: f64 = 48.0;
const ROW: f64 = 52.0;
const LOW_ROW: f64 = 44.0;
/// Below this height, header info widgets (Clock/Weather) collapse outside edit mode.
const LEAST_HEIGHT: f64 = 560.0;
/// Height reserved for the Edit mode toolbar.
const EDIT_BAR_H: f64 = 52.0;
/// Edit mode corner controls.
const HANDLE: f64 = 32.0;
const BADGE_H: f64 = 28.0;
/// Popup sizing.
const MENU: f64 = 240.0;
const OPTIONS_W: f64 = 280.0;
const ADD_W: f64 = 360.0;
const GROUP: f64 = 440.0;
const GROUP_HEAD: f64 = 56.0;
const GROUP_COLUMNS: usize = 4;
const EDGE: f64 = 10.0;

/// What depends on the room there is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    pub cell: f64,
    pub icon: f64,
    pub is_low: bool,
    pub gap: f64,
    side: f64,
}

/// Text above a part of a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Title {
    /// Nothing is pinned yet.
    Hint,
    /// No apps installed / none in this category.
    Empty,
    Category(Category),
}

/// Placed widget card and optional inner controls.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedWidget {
    pub id: u32,
    pub place: Rect,
    /// Inner edit controls (populated only when editing).
    pub remove: Option<Rect>,
    pub resize: Option<Rect>,
    pub view_toggle: Option<Rect>,
}

/// Computed layout for one Apps container widget.
#[derive(Debug, Clone, PartialEq)]
pub struct ListLayout {
    pub widget: u32,
    pub source: AppsSource,
    pub view: ViewMode,
    /// Outer card rectangle.
    pub card: Rect,
    /// Card header area (title + optional Pin category button).
    pub header: Rect,
    /// Optional Pin/Unpin category button in the header (for single Category containers).
    pub header_button: Option<(Category, Rect)>,
    /// Scrollable viewport on the card surface (whole logical pixels).
    pub list: Rect,
    /// All rows in list-local coordinates (starting at y = 0).
    pub rows: Vec<Row<What>>,
    /// Total scrollable content height.
    pub height: f64,
}

/// Toolbar shown at the top of Home in edit mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditBar {
    pub bar: Rect,
    pub add: Rect,
    pub reset: Rect,
    pub done: Rect,
}

/// Grid geometry for converting pointer coordinates to grid cells while editing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridMetrics {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub col_w: f64,
    pub row_h: f64,
    pub gap: f64,
    pub rows: usize,
}

impl GridMetrics {
    pub fn cell_rect(&self, col: usize, row: usize, col_span: usize, row_span: usize) -> Rect {
        Rect {
            x: self.left + col as f64 * (self.col_w + self.gap),
            y: self.top + row as f64 * (self.row_h + self.gap),
            w: self.col_w * col_span as f64 + self.gap * (col_span.saturating_sub(1)) as f64,
            h: self.row_h * row_span as f64 + self.gap * (row_span.saturating_sub(1)) as f64,
        }
    }

    pub fn cell_at(&self, pos: (f64, f64)) -> (usize, usize) {
        let step_x = (self.col_w + self.gap).max(1.0);
        let step_y = (self.row_h + self.gap).max(1.0);
        let col = ((pos.0 - self.left) / step_x).floor().max(0.0) as usize;
        let row = ((pos.1 - self.top) / step_y).floor().max(0.0) as usize;
        (col.min(GRID_COLS - 1), row.min(self.rows.saturating_sub(1)))
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Places {
    pub grid: Option<GridMetrics>,
    pub edit_bar: Option<EditBar>,
    pub widgets: Vec<PlacedWidget>,
    pub lists: Vec<ListLayout>,
    /// Visible hittable items in screen coordinates (for non-list widgets and edit handles).
    pub widget_things: Vec<(Thing, Rect)>,
    /// Visible hittable items inside Apps containers (with owning widget id).
    pub list_things: Vec<(u32, Thing, Rect)>,
    /// Visible titles inside Apps containers (for fallback drawing when covered/editing).
    pub list_titles: Vec<(u32, Title, Rect)>,
    /// Maximum outer vertical scroll when widgets extend beyond the viewport.
    pub grid_max_scroll: f64,
    pub popup: Option<Rect>,
    pub popup_things: Vec<(Thing, Rect)>,
}

impl Places {
    pub fn widget_rect(&self, id: u32) -> Option<Rect> {
        self.widgets.iter().find(|w| w.id == id).map(|w| w.place)
    }

    pub fn list(&self, id: u32) -> Option<&ListLayout> {
        self.lists.iter().find(|l| l.widget == id)
    }

    pub fn widget_of_kind(
        &self,
        home: &Home,
        matches_fn: impl Fn(&WidgetKind) -> bool,
    ) -> Option<Rect> {
        let id = home.layout.widgets.iter().find(|w| matches_fn(&w.kind))?.id;
        self.widget_rect(id)
    }
}

/// What is inside a scrollable Apps container list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum What {
    Title(Title),
    Thing(Thing),
}

/// Puts items in icon grid rows from left to right.
struct IconGrid {
    left: f64,
    top: f64,
    width: f64,
    columns: usize,
    cell: f64,
    next: usize,
}

impl IconGrid {
    fn place(&mut self, span: usize) -> Rect {
        let span = span.min(self.columns);
        if self.next % self.columns + span > self.columns {
            self.next = self.next.next_multiple_of(self.columns);
        }
        let w = (self.width - (self.columns as f64 - 1.0) * BETWEEN) / self.columns as f64;
        let (column, row) = (self.next % self.columns, self.next / self.columns);
        self.next += span;
        Rect {
            x: self.left + column as f64 * (w + BETWEEN),
            y: self.top + row as f64 * (self.cell + BETWEEN),
            w: w * span as f64 + BETWEEN * (span.saturating_sub(1)) as f64,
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
    /// The size of the Home surface.
    pub fn size(&self) -> (f64, f64) {
        let (width, height) = self.room;
        (width.clamp(200.0, MOST_WIDTH), height.max(120.0))
    }

    pub fn sizes(&self) -> Sizes {
        let (width, height) = self.size();
        let is_low = height < LEAST_HEIGHT;
        let side = if width <= 820.0 { 12.0 } else { 20.0 };
        let (cell, icon) = if is_low {
            (76.0, 36.0)
        } else if width <= 560.0 {
            (88.0, 42.0)
        } else {
            (100.0, 46.0)
        };
        Sizes {
            cell,
            icon,
            is_low,
            gap: if is_low { LOW_GAP } else { GAP },
            side,
        }
    }

    pub fn places(&self) -> Places {
        let sizes = self.sizes();
        let (width, height) = self.size();
        let whole = (width - 2.0 * sizes.side).min(WIDEST);
        let left = ((width - whole) / 2.0).round();
        let gap = sizes.gap;
        let col_w = (whole - (GRID_COLS - 1) as f64 * gap) / GRID_COLS as f64;

        let edit_bar = self.editing.then(|| {
            let bar = Rect {
                x: left,
                y: 4.0,
                w: whole,
                h: EDIT_BAR_H - 8.0,
            };
            let btn_h = bar.h - 8.0;
            let btn_y = bar.y + 4.0;
            let done_w = 88.0_f64.min(bar.w * 0.25);
            let reset_w = 88.0_f64.min(bar.w * 0.25);
            let add_w = 136.0_f64.min((bar.w - done_w - reset_w - 24.0).max(52.0));
            let add = Rect {
                x: bar.x + 6.0,
                y: btn_y,
                w: add_w,
                h: btn_h,
            };
            let done = Rect {
                x: bar.right() - done_w - 6.0,
                y: btn_y,
                w: done_w,
                h: btn_h,
            };
            let reset = Rect {
                x: done.x - reset_w - 6.0,
                y: btn_y,
                w: reset_w,
                h: btn_h,
            };
            EditBar {
                bar,
                add,
                reset,
                done,
            }
        });

        let top = if edit_bar.is_some() {
            EDIT_BAR_H + gap
        } else {
            0.0
        };
        let avail_h = (height - top).max(80.0);

        let total_rows = self.layout.row_count();
        let show_rows = if self.editing {
            total_rows.max(DEFAULT_ROWS).max(total_rows + 1)
        } else {
            total_rows
        };

        let (row_ys, row_hs, grid_metrics, content_h) = if sizes.is_low && !self.editing {
            let (ys, hs, total_h) = compact_rows(&self.layout.widgets, total_rows, avail_h, gap);
            (ys, hs, None, total_h)
        } else {
            let fit_rows = total_rows.clamp(1, DEFAULT_ROWS);
            let row_h =
                ((avail_h - (fit_rows - 1) as f64 * gap) / fit_rows as f64).clamp(44.0, 120.0);
            let mut ys = Vec::with_capacity(show_rows);
            let mut hs = Vec::with_capacity(show_rows);
            let mut y = 0.0;
            for _ in 0..show_rows {
                ys.push(y);
                hs.push(row_h);
                y += row_h + gap;
            }
            let total_h = (y - gap).max(0.0);
            let metrics = GridMetrics {
                left,
                top: top - self.grid_scroll,
                width: whole,
                col_w,
                row_h,
                gap,
                rows: show_rows,
            };
            (ys, hs, Some(metrics), total_h)
        };

        let grid_max_scroll = (content_h - avail_h).max(0.0);
        let mut places = Places {
            grid: grid_metrics,
            edit_bar,
            grid_max_scroll,
            ..Places::default()
        };

        if let Some(bar) = edit_bar {
            places.widget_things.push((Thing::EditAdd, bar.add));
            places.widget_things.push((Thing::EditReset, bar.reset));
            places.widget_things.push((Thing::EditDone, bar.done));
        }

        for widget in &self.layout.widgets {
            if sizes.is_low && !self.editing && widget.kind.is_header_info() {
                continue;
            }
            let r_start = widget.row;
            let r_end = widget.row + widget.row_span;
            if r_start >= row_ys.len() || r_end == 0 {
                continue;
            }
            let y0 = row_ys[r_start];
            let last = (r_end - 1).min(row_ys.len() - 1);
            let y1 = row_ys[last] + row_hs[last];
            let h = y1 - y0;
            if h < 1.0 {
                continue;
            }
            let x = left + widget.col as f64 * (col_w + gap);
            let w =
                col_w * widget.col_span as f64 + gap * (widget.col_span.saturating_sub(1)) as f64;
            let place = Rect {
                x,
                y: top - self.grid_scroll + y0,
                w,
                h,
            };
            let visible = place.y + place.h > top && place.y < height;

            let (remove, resize, view_toggle) = if self.editing {
                let sz = HANDLE.min(place.w.min(place.h) * 0.6).max(20.0);
                let remove = Rect {
                    x: (place.right() - sz - 4.0).max(place.x + 2.0),
                    y: place.y + 4.0,
                    w: sz,
                    h: sz,
                };
                let resize = Rect {
                    x: (place.right() - sz - 2.0).max(place.x + 2.0),
                    y: (place.y + place.h - sz - 2.0).max(place.y + 2.0),
                    w: sz,
                    h: sz,
                };
                let view_toggle = match widget.kind {
                    WidgetKind::Apps { .. } if place.w >= 110.0 && place.h >= 54.0 => {
                        let tw = 64.0_f64.min((place.w - sz - 18.0).max(40.0));
                        Some(Rect {
                            x: (remove.x - tw - 4.0).max(place.x + 6.0),
                            y: place.y + 6.0,
                            w: tw,
                            h: BADGE_H.min(place.h - 12.0),
                        })
                    }
                    _ => None,
                };
                (Some(remove), Some(resize), view_toggle)
            } else {
                (None, None, None)
            };

            places.widgets.push(PlacedWidget {
                id: widget.id,
                place,
                remove,
                resize,
                view_toggle,
            });

            if visible {
                if self.editing {
                    if let Some(r) = remove {
                        places
                            .widget_things
                            .push((Thing::WidgetRemove(widget.id), r));
                    }
                    if let Some(r) = resize {
                        places
                            .widget_things
                            .push((Thing::WidgetResize(widget.id), r));
                    }
                    if let Some(r) = view_toggle {
                        places.widget_things.push((Thing::WidgetView(widget.id), r));
                    }
                    places.widget_things.push((Thing::Widget(widget.id), place));
                } else {
                    match &widget.kind {
                        WidgetKind::Clock => {
                            places.widget_things.push((Thing::Clock, place));
                        }
                        WidgetKind::Weather => {
                            places.widget_things.push((Thing::Weather, place));
                        }
                        WidgetKind::Search => {
                            places.widget_things.push((Thing::Search, place));
                        }
                        WidgetKind::Fan => {
                            places.widget_things.push((Thing::Pad, place));
                        }
                        WidgetKind::Button { .. } => {
                            places.widget_things.push((Thing::Button(widget.id), place));
                        }
                        WidgetKind::Apps { source, view } => {
                            let ll = self.build_list(widget.id, *source, *view, place, sizes);
                            let scroll = self.scroll_of(widget.id);
                            if let Some((cat, rect)) = ll.header_button {
                                if rect.y + rect.h > top && rect.y < height {
                                    places.list_things.push((
                                        widget.id,
                                        Thing::PinCategory(cat),
                                        rect,
                                    ));
                                }
                            }
                            let list_rect = ll.list;
                            let shows = |r: &Rect| {
                                r.y + r.h > list_rect.y.max(top)
                                    && r.y < (list_rect.y + list_rect.h).min(height)
                            };
                            for row in &ll.rows {
                                let screen_r = Rect {
                                    x: list_rect.x + row.place.x,
                                    y: list_rect.y - scroll + row.place.y,
                                    ..row.place
                                };
                                if !shows(&screen_r) {
                                    continue;
                                }
                                match row.what {
                                    What::Thing(thing) => {
                                        places.list_things.push((widget.id, thing, screen_r));
                                    }
                                    What::Title(title) => {
                                        places.list_titles.push((widget.id, title, screen_r));
                                    }
                                }
                            }
                            places.lists.push(ll);
                        }
                    }
                }
            }
        }

        self.place_popup(&mut places, sizes, (width, height));
        places
    }

    fn build_list(
        &self,
        widget: u32,
        source: AppsSource,
        view: ViewMode,
        card: Rect,
        sizes: Sizes,
    ) -> ListLayout {
        let header_h = if card.h < 150.0 { 26.0 } else { 36.0 };
        let header = Rect {
            h: header_h,
            ..card
        };
        let header_button = match source {
            AppsSource::Category(cat) if card.w >= 170.0 => {
                let bw = 112.0_f64.min(card.w * 0.45);
                Some((
                    cat,
                    Rect {
                        x: card.right() - bw - 8.0,
                        y: card.y + 3.0,
                        w: bw,
                        h: (header_h - 6.0).max(18.0),
                    },
                ))
            }
            _ => None,
        };
        let pad_x = if card.w < 120.0 { 4.0 } else { 8.0 };
        let pad_b = if card.h < 150.0 { 4.0 } else { 8.0 };
        let list = Rect {
            x: (card.x + pad_x).round(),
            y: (card.y + header_h).round(),
            w: (card.w - 2.0 * pad_x).floor().max(1.0),
            h: (card.h - header_h - pad_b).floor().max(0.0),
        };

        let mut rows = Vec::new();
        let mut push = |what: What, place: Rect| {
            let is_lit = matches!(what, What::Thing(thing) if self.is_lit(thing));
            rows.push(Row {
                what,
                place,
                is_lit,
            });
        };

        let row_h = if sizes.is_low { LOW_ROW } else { ROW };
        let min_cell_w = if sizes.is_low { 80.0 } else { 112.0 };
        let columns = ((list.w + BETWEEN) / (min_cell_w + BETWEEN))
            .floor()
            .clamp(1.0, 8.0) as usize;
        let cell_h = if sizes.is_low {
            sizes.cell
        } else if columns <= 3 {
            92.0
        } else {
            sizes.cell
        };

        let mut y = 2.0;
        let full_row = |y: f64, h: f64| Rect {
            x: 2.0,
            y,
            w: (list.w - 4.0).max(1.0),
            h,
        };
        let new_grid = |top: f64| IconGrid {
            left: 2.0,
            top,
            width: (list.w - 4.0).max(1.0),
            columns,
            cell: cell_h,
            next: 0,
        };

        match source {
            AppsSource::Pinned => {
                let shown: Vec<(usize, &Pin)> = self
                    .pins
                    .iter()
                    .enumerate()
                    .filter(|(_, pin)| self.shows(pin))
                    .collect();
                if shown.is_empty() {
                    push(What::Title(Title::Hint), full_row(y, HINT));
                    y += HINT;
                } else if view == ViewMode::List {
                    for (index, _) in shown {
                        push(What::Thing(Thing::Pin(index)), full_row(y, row_h));
                        y += row_h + 2.0;
                    }
                } else {
                    let mut grid = new_grid(y);
                    for (index, pin) in shown {
                        let span = 1 + usize::from(matches!(pin, Pin::Pair(_)));
                        push(What::Thing(Thing::Pin(index)), grid.place(span));
                    }
                    y = grid.end();
                }
            }
            AppsSource::All => {
                let items = self.all_items();
                if items.is_empty() {
                    push(What::Title(Title::Empty), full_row(y, HINT));
                    y += HINT;
                } else if view == ViewMode::List {
                    for item in items {
                        push(What::Thing(item), full_row(y, row_h));
                        y += row_h + 2.0;
                    }
                } else {
                    let mut grid = new_grid(y);
                    for item in items {
                        push(What::Thing(item), grid.place(1));
                    }
                    y = grid.end();
                }
            }
            AppsSource::Categories => {
                if self.kinds.is_empty() {
                    push(What::Title(Title::Empty), full_row(y, HINT));
                    y += HINT;
                } else {
                    for (cat, apps) in &self.kinds {
                        let title_r = full_row(y, SECTION);
                        push(What::Title(Title::Category(*cat)), title_r);
                        if list.w >= 180.0 {
                            let bw = 112.0_f64.min(title_r.w * 0.45);
                            let btn = Rect {
                                x: title_r.right() - bw,
                                w: bw,
                                ..title_r
                            };
                            push(What::Thing(Thing::PinCategory(*cat)), btn);
                        }
                        y += SECTION;
                        if view == ViewMode::List {
                            for app in apps {
                                push(What::Thing(Thing::App(*app)), full_row(y, row_h));
                                y += row_h + 2.0;
                            }
                            y += 4.0;
                        } else {
                            let mut grid = new_grid(y);
                            for app in apps {
                                push(What::Thing(Thing::App(*app)), grid.place(1));
                            }
                            y = grid.end() + 4.0;
                        }
                    }
                }
            }
            AppsSource::Category(cat) => {
                let apps = self.category_apps(cat);
                if apps.is_empty() {
                    push(What::Title(Title::Empty), full_row(y, HINT));
                    y += HINT;
                } else if view == ViewMode::List {
                    for app in apps {
                        push(What::Thing(Thing::App(app)), full_row(y, row_h));
                        y += row_h + 2.0;
                    }
                } else {
                    let mut grid = new_grid(y);
                    for app in apps {
                        push(What::Thing(Thing::App(app)), grid.place(1));
                    }
                    y = grid.end();
                }
            }
            AppsSource::Recents => {
                if view == ViewMode::List {
                    for index in 0..self.recents.len() {
                        push(What::Thing(Thing::Recent(index)), full_row(y, row_h));
                        y += row_h + 2.0;
                    }
                } else {
                    let mut grid = new_grid(y);
                    for index in 0..self.recents.len() {
                        push(What::Thing(Thing::Recent(index)), grid.place(1));
                    }
                    y = grid.end();
                }
            }
        }

        ListLayout {
            widget,
            source,
            view,
            card,
            header,
            header_button,
            list,
            rows,
            height: y + PAD,
        }
    }

    fn place_popup(&self, places: &mut Places, sizes: Sizes, (width, height): (f64, f64)) {
        let Some((popup, by)) = &self.popup else {
            return;
        };
        let (w, h, columns) = match popup {
            Popup::Menu(choices) => (MENU, choices.len() as f64 * BUTTON + 16.0, 0),
            Popup::Group { kind, .. } => {
                let w = GROUP.min(width - 2.0 * EDGE);
                let count = self.members(*kind).len();
                let columns = GROUP_COLUMNS.min((w / 90.0) as usize).max(1);
                let rows = count.div_ceil(columns).max(1) as f64;
                let h = GROUP_HEAD + rows * (sizes.cell + BETWEEN) + 2.0 * PAD;
                (w, h, columns)
            }
            Popup::AddWidget(kinds) => {
                let w = ADD_W.min(width - 2.0 * EDGE);
                let cols = if w >= 300.0 { 2 } else { 1 };
                let rows = kinds.len().div_ceil(cols).max(1);
                let h = (rows as f64 * BUTTON + 48.0).min(height - 2.0 * EDGE);
                (w, h, cols)
            }
            Popup::WidgetOptions { items, .. } => {
                let w = OPTIONS_W.min(width - 2.0 * EDGE);
                let h = (items.len() as f64 * BUTTON + 44.0).min(height - 2.0 * EDGE);
                (w, h, 1)
            }
        };
        let above = by.y - h - BETWEEN;
        let below = by.y + by.h + BETWEEN;
        let y = if above >= EDGE || below + h > height {
            above
        } else {
            below
        };
        let place = Rect {
            x: (by.x + (by.w - w) / 2.0).clamp(EDGE, (width - w - EDGE).max(EDGE)),
            y: y.clamp(EDGE.min((height - h).max(0.0)), (height - h).max(0.0)),
            w,
            h,
        };
        places.popup = Some(place);
        let things = &mut places.popup_things;
        match popup {
            Popup::Menu(choices) => {
                for index in 0..choices.len() {
                    let row = Rect {
                        x: place.x + 8.0,
                        y: place.y + 8.0 + index as f64 * BUTTON,
                        w: place.w - 16.0,
                        h: BUTTON,
                    };
                    things.push((Thing::Choice(index), row));
                }
            }
            Popup::Group { kind, .. } => {
                let head = Rect {
                    x: place.x + PAD,
                    y: place.y + PAD,
                    w: place.w - 2.0 * PAD,
                    h: GROUP_HEAD - BETWEEN,
                };
                things.push((Thing::GroupName, head));
                let mut grid = IconGrid {
                    left: head.x,
                    top: place.y + PAD + GROUP_HEAD,
                    width: head.w,
                    columns,
                    cell: sizes.cell,
                    next: 0,
                };
                let count = self.members(*kind).len();
                for index in 0..count {
                    things.push((Thing::Member(index), grid.place(1)));
                }
            }
            Popup::AddWidget(kinds) => {
                let cols = columns.max(1);
                let cell_w = (place.w - 16.0 - (cols - 1) as f64 * 6.0) / cols as f64;
                let inner_h = place.h - 40.0;
                let rows = kinds.len().div_ceil(cols).max(1);
                let row_h = BUTTON.min(inner_h / rows as f64).max(30.0);
                for index in 0..kinds.len() {
                    let (c, r) = (index % cols, index / cols);
                    let rect = Rect {
                        x: place.x + 8.0 + c as f64 * (cell_w + 6.0),
                        y: place.y + 34.0 + r as f64 * row_h,
                        w: cell_w,
                        h: row_h - 2.0,
                    };
                    things.push((Thing::AddOption(index), rect));
                }
            }
            Popup::WidgetOptions { items, .. } => {
                let inner_h = place.h - 36.0;
                let row_h = BUTTON.min(inner_h / items.len().max(1) as f64).max(28.0);
                for index in 0..items.len() {
                    let rect = Rect {
                        x: place.x + 8.0,
                        y: place.y + 30.0 + index as f64 * row_h,
                        w: place.w - 16.0,
                        h: row_h - 2.0,
                    };
                    things.push((Thing::OptionItem(index), rect));
                }
            }
        }
    }
}

/// Allocate compact row heights on very short screens (`height < LEAST_HEIGHT`) while hiding
/// `Clock`/`Weather` header rows and ensuring `Search`, `Buttons`, `Apps`, and `Fan` all fit.
fn compact_rows(
    widgets: &[super::layout::Widget],
    total_rows: usize,
    avail_h: f64,
    gap: f64,
) -> (Vec<f64>, Vec<f64>, f64) {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Empty,
        Compact,
        Fan,
        Flex,
    }
    let mut kinds = vec![Kind::Empty; total_rows];
    for w in widgets {
        if w.kind.is_header_info() {
            continue;
        }
        let kind = match w.kind {
            WidgetKind::Fan => Kind::Fan,
            WidgetKind::Search | WidgetKind::Button { .. } => Kind::Compact,
            WidgetKind::Apps { .. } => Kind::Flex,
            WidgetKind::Clock | WidgetKind::Weather => Kind::Empty,
        };
        let end = (w.row + w.row_span).min(total_rows);
        for slot in kinds.iter_mut().take(end).skip(w.row) {
            *slot = match (*slot, kind) {
                (Kind::Flex, _) | (_, Kind::Flex) => Kind::Flex,
                (Kind::Fan, _) | (_, Kind::Fan) => Kind::Fan,
                (Kind::Compact, _) | (_, Kind::Compact) => Kind::Compact,
                _ => Kind::Empty,
            };
        }
    }

    let active_count = kinds.iter().filter(|k| **k != Kind::Empty).count();
    let total_gaps = active_count.saturating_sub(1) as f64 * gap;
    let fixed: f64 = kinds
        .iter()
        .map(|k| match k {
            Kind::Compact => 40.0,
            Kind::Fan => 48.0,
            _ => 0.0,
        })
        .sum();
    let flex_count = kinds.iter().filter(|k| **k == Kind::Flex).count();
    let flex_h = if flex_count > 0 {
        ((avail_h - total_gaps - fixed) / flex_count as f64).max(16.0)
    } else {
        0.0
    };

    let mut ys = Vec::with_capacity(total_rows);
    let mut hs = Vec::with_capacity(total_rows);
    let mut y = 0.0;
    let mut seen_any = false;
    for kind in kinds {
        let h = match kind {
            Kind::Empty => 0.0,
            Kind::Compact => 40.0,
            Kind::Fan => 48.0,
            Kind::Flex => flex_h,
        };
        if h > 0.0 && seen_any {
            y += gap;
        }
        ys.push(y);
        hs.push(h);
        if h > 0.0 {
            y += h;
            seen_any = true;
        }
    }
    (ys, hs, y)
}
