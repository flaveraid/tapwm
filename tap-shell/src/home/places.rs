//! Where everything goes on Home. All lengths are in logical pixels.

use super::{category::Category, pins::Pin, Home, Popup, Thing};
use crate::{bands::Row, map::Rect};

/// It is no wider than this, although fingers can use more for the fan.
const WIDEST: f64 = 1080.0;
const MOST_WIDTH: f64 = 1680.0;
const GAP: f64 = 10.0;
/// Between two apps, and around all of them.
const BETWEEN: f64 = 6.0;
const PAD: f64 = 12.0;
const BUTTON: f64 = 48.0;
const TITLE: f64 = 30.0;
const SECTION: f64 = 52.0;
const HINT: f64 = 58.0;
/// Between what is pinned and all apps.
const BREAK: f64 = 10.0;
const ROW: f64 = 54.0;
/// Below this height there is no clock.
const LEAST_HEIGHT: f64 = 560.0;
/// The menu of an app, and an open group.
const MENU: f64 = 240.0;
const GROUP: f64 = 440.0;
const GROUP_HEAD: f64 = 56.0;
/// So many are next to each other in an open group.
const GROUP_COLUMNS: usize = 4;
/// Least distance to the edges.
const EDGE: f64 = 10.0;

/// What depends on the room there is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    pub columns: usize,
    /// The height for an app.
    pub cell: f64,
    pub icon: f64,
    pub recents: f64,
    pub pad: f64,
    pub clock: f64,
    side: f64,
}

/// Text above a part of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Title {
    Pinned,
    /// Nothing is pinned yet.
    Hint,
    AllApps,
    Category(Category),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Places {
    pub clock: Option<Rect>,
    pub all_apps: Rect,
    pub categories: Rect,
    pub search: Rect,
    /// What shows of the pins and all apps, and of Recents.
    pub main: Rect,
    pub recents: Rect,
    /// What scrolls in there.
    pub recents_list: Rect,
    pub pad: Rect,
    pub titles: Vec<(Title, Rect)>,
    /// Everything to tap in both of them that shows at least in part.
    pub things: Vec<(Thing, Rect)>,
    /// The end of what is pinned.
    pub pinned_end: f64,
    /// The height of all that scrolls.
    pub main_height: f64,
    pub recents_height: f64,
    /// Where all apps begin.
    pub apps_top: f64,
    pub popup: Option<Rect>,
    /// The same for what is on the popup.
    pub popup_things: Vec<(Thing, Rect)>,
}

/// What is in one of the lists.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum What {
    Title(Title),
    Thing(Thing),
}

/// All of the pins and apps, from where they begin.
#[derive(Default)]
struct Main {
    titles: Vec<(Title, Rect)>,
    things: Vec<(Thing, Rect)>,
    pinned_end: f64,
    apps_top: f64,
    height: f64,
}

/// Puts things in rows from the left to the right, where some are twice as wide.
struct Grid {
    left: f64,
    top: f64,
    width: f64,
    columns: usize,
    cell: f64,
    next: usize,
}

impl Grid {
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
            w: w * span as f64 + BETWEEN * (span as f64 - 1.0),
            h: self.cell,
        }
    }

    fn end(&self) -> f64 {
        self.top + self.next.div_ceil(self.columns) as f64 * (self.cell + BETWEEN)
    }
}

impl Home {
    /// The size of the surface.
    pub fn size(&self) -> (f64, f64) {
        let (width, height) = self.room;
        (width.clamp(200.0, MOST_WIDTH), height.max(120.0))
    }

    pub fn sizes(&self) -> Sizes {
        let (width, height) = self.size();
        let is_low = height < LEAST_HEIGHT;
        let (columns, recents, side) = match width {
            ..=560.0 => (3, 72.0, 12.0),
            ..=820.0 => (4, 210.0, 12.0),
            _ => (6, 290.0, 20.0),
        };
        let (cell, icon) = match (is_low, columns) {
            (true, _) => (84.0, 40.0),
            (false, 3) => (92.0, 44.0),
            _ => (104.0, 48.0),
        };
        Sizes {
            columns,
            cell,
            icon,
            recents,
            pad: if is_low { 60.0 } else { 76.0 },
            clock: if is_low {
                0.0
            } else {
                (height * 0.09).round().clamp(40.0, 84.0) + 34.0
            },
            side,
        }
    }

    pub fn places(&self) -> Places {
        let sizes = self.sizes();
        let (width, height) = self.size();
        let whole = (width - 2.0 * sizes.side).min(WIDEST);
        // Lists begin at whole pixels, because they are surfaces of their own.
        let left = ((width - whole) / 2.0).round();
        let wide = whole - sizes.recents - GAP;
        let right = left + wide + GAP;
        let clock = (sizes.clock > 0.0).then_some(Rect {
            x: left,
            y: 0.0,
            w: whole,
            h: sizes.clock,
        });
        let buttons = clock.map_or(GAP, |clock| clock.h + GAP);
        let half = ((wide - 3.0) / 2.0).min(132.0);
        let button = |x: f64, w: f64| Rect {
            x,
            y: buttons,
            w,
            h: BUTTON,
        };
        let pad = Rect {
            x: left,
            y: height - sizes.pad,
            w: whole,
            h: sizes.pad,
        };
        let top = buttons + BUTTON + GAP;
        let main = Rect {
            x: left,
            y: top,
            w: wide,
            h: (pad.y - GAP - top).max(1.0),
        };
        let recents = Rect {
            x: right,
            w: sizes.recents,
            ..main
        };
        let mut places = Places {
            clock,
            all_apps: button(left, half),
            categories: button(left + half + 3.0, half),
            search: button(right, sizes.recents),
            main,
            recents,
            recents_list: Rect {
                y: recents.y + TITLE + 2.0 * PAD,
                h: (recents.h - TITLE - 2.0 * PAD).max(0.0),
                ..recents
            },
            pad,
            ..Places::default()
        };
        self.place_main(&mut places, sizes);
        self.place_recents(&mut places);
        self.place_popup(&mut places, sizes, (width, height));
        places
    }

    /// The pins and apps, for a list of this width.
    fn main_list(&self, width: f64, sizes: Sizes) -> Main {
        let mut main = Main::default();
        let title = |y: f64, h: f64| Rect {
            x: PAD,
            y,
            w: width - 2.0 * PAD,
            h,
        };
        let mut things = Vec::new();
        let grid = |top: f64| Grid {
            left: PAD,
            top,
            width: width - 2.0 * PAD,
            columns: sizes.columns,
            cell: sizes.cell,
            next: 0,
        };
        main.titles.push((Title::Pinned, title(PAD, TITLE)));
        let mut pins = grid(PAD + TITLE);
        for (index, pin) in self.pins.iter().enumerate() {
            // Apps that are not installed at the moment keep their place.
            if self.shows(pin) {
                let span = 1 + usize::from(matches!(pin, Pin::Pair(_)));
                things.push((Thing::Pin(index), pins.place(span)));
            }
        }
        if things.is_empty() {
            main.titles.push((Title::Hint, title(pins.top, HINT)));
            pins.top += HINT;
        }
        main.pinned_end = pins.end();
        let mut y = main.pinned_end + BREAK;
        main.apps_top = y;
        let mut section = |what: Title, apps: &[usize]| {
            main.titles.push((what, title(y, SECTION)));
            if let Title::Category(category) = what {
                let row = title(y, SECTION);
                let button = Rect {
                    x: row.right() - 132.0,
                    w: 132.0,
                    ..row
                };
                things.push((Thing::PinCategory(category), button));
            }
            let mut grid = grid(y + SECTION);
            for app in apps {
                things.push((Thing::App(*app), grid.place(1)));
            }
            y = grid.end() + BREAK;
        };
        if self.by_category {
            for (category, apps) in &self.kinds {
                section(Title::Category(*category), apps);
            }
        } else {
            let all: Vec<usize> = (0..self.apps.len()).collect();
            section(Title::AllApps, &all);
        }
        main.height = y + PAD - BREAK;
        main.things = things;
        main
    }

    fn place_main(&self, places: &mut Places, sizes: Sizes) {
        let main = places.main;
        let start = main.y - self.scroll;
        let list = self.main_list(main.w, sizes);
        places.pinned_end = start + list.pinned_end;
        places.apps_top = list.apps_top;
        places.main_height = list.height;
        let placed = |place: Rect| Rect {
            x: main.x + place.x,
            y: start + place.y,
            ..place
        };
        let shows = |place: &Rect| place.y + place.h > main.y && place.y < main.y + main.h;
        let titles = list
            .titles
            .into_iter()
            .map(|(it, place)| (it, placed(place)));
        places.titles = titles.filter(|(_, place)| shows(place)).collect();
        let things = list
            .things
            .into_iter()
            .map(|(it, place)| (it, placed(place)));
        places.things = things.filter(|(_, place)| shows(place)).collect();
    }

    /// Everything on the large list, and on Recents.
    pub fn rows(&self, places: &Places) -> [Vec<Row<What>>; 2] {
        let row = |(what, place)| Row {
            what,
            place,
            is_lit: matches!(what, What::Thing(thing) if self.is_lit(thing)),
        };
        let main = self.main_list(places.main.w, self.sizes());
        let titles = main
            .titles
            .into_iter()
            .map(|(it, at)| (What::Title(it), at));
        let things = main
            .things
            .into_iter()
            .map(|(it, at)| (What::Thing(it), at));
        let width = places.recents_list.w;
        let recents = (0..self.recents.len()).map(|index| {
            let what = What::Thing(Thing::Recent(index));
            (what, recents_row(width, index))
        });
        [
            titles.chain(things).map(row).collect(),
            recents.map(row).collect(),
        ]
    }

    fn place_recents(&self, places: &mut Places) {
        let list = places.recents_list;
        let row = |index: usize| {
            let row = recents_row(list.w, index);
            Rect {
                x: list.x + row.x,
                y: list.y - self.recents_scroll + row.y,
                ..row
            }
        };
        let rows = (0..self.recents.len()).map(|index| (Thing::Recent(index), row(index)));
        let shows = |place: &Rect| place.y + place.h > list.y && place.y < list.y + list.h;
        places.things.extend(rows.filter(|(_, place)| shows(place)));
        places.recents_height = self.recents.len() as f64 * ROW + PAD;
    }

    fn place_popup(&self, places: &mut Places, sizes: Sizes, (width, height): (f64, f64)) {
        let Some((popup, by)) = &self.popup else {
            return;
        };
        let (w, h, columns) = match popup {
            Popup::Menu(choices) => (MENU, choices.len() as f64 * BUTTON + 2.0 * 8.0, 0),
            Popup::Group { pin, .. } => {
                let w = GROUP.min(width - 2.0 * EDGE);
                let count = self.members(*pin).len();
                let columns = GROUP_COLUMNS.min((w / 90.0) as usize).max(1);
                let rows = count.div_ceil(columns) as f64;
                let h = GROUP_HEAD + rows * (sizes.cell + BETWEEN) + 2.0 * PAD;
                (w, h, columns)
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
            y: y.clamp(EDGE.min(height - h), (height - h).max(0.0)),
            w,
            h,
        };
        places.popup = Some(place);
        let things = &mut places.popup_things;
        match popup {
            Popup::Menu(choices) => things.extend((0..choices.len()).map(|index| {
                let row = Rect {
                    x: place.x + 8.0,
                    y: place.y + 8.0 + index as f64 * BUTTON,
                    w: place.w - 16.0,
                    h: BUTTON,
                };
                (Thing::Choice(index), row)
            })),
            Popup::Group { pin, .. } => {
                let head = Rect {
                    x: place.x + PAD,
                    y: place.y + PAD,
                    w: place.w - 2.0 * PAD,
                    h: GROUP_HEAD - BETWEEN,
                };
                things.push((Thing::GroupName, head));
                let mut grid = Grid {
                    left: head.x,
                    top: place.y + PAD + GROUP_HEAD,
                    width: head.w,
                    columns,
                    cell: sizes.cell,
                    next: 0,
                };
                let count = self.members(*pin).len();
                things.extend((0..count).map(|index| (Thing::Member(index), grid.place(1))));
            }
        }
    }
}

/// A row of Recents, from where the list begins.
fn recents_row(width: f64, index: usize) -> Rect {
    let side = if width < 100.0 { 6.0 } else { PAD };
    Rect {
        x: side,
        y: index as f64 * ROW,
        w: width - 2.0 * side,
        h: ROW,
    }
}
