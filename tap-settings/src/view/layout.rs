//! List and page layout calculations.

use super::*;

/// The list while nothing is searched for.
pub(super) fn all_pages() -> Vec<Entry> {
    let sections = SECTIONS.iter().flat_map(|section| {
        let heading = (!section.title.is_empty()).then_some(Entry::Section(section));
        let pages = section.pages.iter().map(|page| Entry::Page(*page));
        heading.into_iter().chain(pages)
    });
    sections.collect()
}

/// The list with what was found.
pub(super) fn entries(results: Results) -> Vec<Entry> {
    let Results { found, elsewhere } = results;
    let count = match found.len() {
        0 if elsewhere.is_empty() => "No settings found".into(),
        0 => "Not in this app".into(),
        1 => "1 result".into(),
        count => format!("{count} results"),
    };
    let found = found.into_iter().map(Entry::Found);
    let elsewhere = elsewhere.into_iter().map(Entry::Elsewhere);
    let count = std::iter::once(Entry::Count(count));
    count.chain(found).chain(elsewhere).collect()
}

/// Break a text into lines.
pub(super) fn wrap(text: &str, room: f64, measure: &mut dyn FnMut(&str) -> f64) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        if let Some(line) = lines.last_mut() {
            let longer = format!("{line} {word}");
            if measure(&longer) <= room {
                *line = longer;
                continue;
            }
        }
        lines.push(word.into());
    }
    lines
}

/// How wide a text is.
pub type Measure<'a> = &'a mut dyn FnMut(&str, Style) -> f64;

impl View {
    /// Work out the page again, after a change of the files or the size.
    pub fn update(&mut self, size: (f64, f64), files: &Files, about: &About, measure: Measure) {
        self.size = size;
        self.missing.clone_from(&about.missing);
        let items = pages::items(self.page, files, about);
        let room = self.page_place();
        let width = (room.w - 2.0 * SIDE).min(WIDEST);
        let x = room.x + (room.w - width) / 2.0;
        let part = self.page.section().part;
        let said = part.map(|part| Off::Missing(part).reason());
        let off = |target: &Target| {
            let why = pages::off(target, files, about)?.reason();
            Some(if said.as_ref() == Some(&why) {
                String::new()
            } else {
                why
            })
        };
        let (cells, height) = lay_out(items, (x, width), &off, measure);
        self.cells = cells;
        self.slide = self.slide.filter(|(index, _)| *index < self.cells.len());
        let mut held = self.held_area;
        self.held_area = held.take_if(|(index, _)| *index < self.cells.len());
        let mut held = self.held_row;
        self.held_row = held.take_if(|(index, _)| *index < self.cells.len());
        self.scroll.set_most(height + HEADER + SIDE - size.1);
        if let Some(wanted) = self.wanted.take() {
            self.marked = self.find(&wanted);
            if let Some(index) = self.marked {
                let place = self.cells[index].place;
                let room = size.1 - HEADER;
                self.scroll.go(place.y - ((room - place.h) / 3.0).max(0.0));
            }
        }
        self.marked = self.marked.filter(|index| *index < self.cells.len());
        self.lay_out_list(files, about, measure);
        let places = self.sheet_places();
        if let Some(sheet) = &mut self.sheet {
            let rows = match &sheet.body {
                Body::List { options, .. } => options.len() as f64 * SHEET_ROW,
                Body::Field { .. } => 0.0,
                Body::Keys(pad) => pad.places(places.list.w - 2.0 * PAD_SIDE).1,
            };
            sheet.scroll.set_most(rows - places.list.h);
        }
    }

    pub(super) fn lay_out_list(&mut self, files: &Files, about: &About, measure: Measure) {
        let entries = if self.query.is_empty() {
            all_pages()
        } else {
            entries(search::search(&self.query.text(), files, about))
        };
        let width = self.list_place().w - 2.0 * LIST_SIDE;
        let room = width - FOUND_PAD.0 - FOUND_PAD.1;
        let mut y = 0.0;
        self.lines.clear();
        for entry in entries {
            let (mut title, mut path) = (Vec::new(), Vec::new());
            let h = match &entry {
                Entry::Section(_) => {
                    y += LIST_GAP;
                    LIST_HEADING
                }
                Entry::Page(_) => LIST_ROW,
                Entry::Count(_) => LIST_HEADING,
                Entry::Found(Found {
                    title: name,
                    path: place,
                    ..
                })
                | Entry::Elsewhere(Elsewhere {
                    title: name,
                    path: place,
                }) => {
                    title = wrap(name, room, &mut |text| measure(text, LABEL));
                    path = wrap(place, room, &mut |text| measure(text, NOTE));
                    let lines = title.len() as f64 * FOUND_LINE + path.len() as f64 * NOTE_LINE;
                    lines + 20.0
                }
            };
            let place = Rect {
                x: LIST_SIDE,
                y,
                w: width,
                h,
            };
            y += h + GAP * f64::from(!title.is_empty());
            self.lines.push(Line {
                entry,
                place,
                title,
                path,
            });
        }
        self.list.set_most(y + LIST_TOP + 12.0 - self.size.1);
        if std::mem::take(&mut self.is_sought) {
            let mut lines = self.lines.iter();
            let here = lines.find(|line| matches!(line.entry, Entry::Page(p) if p == self.page));
            if let Some(place) = here.map(|line| line.place) {
                let room = self.size.1 - LIST_TOP;
                let least = place.y + place.h + 12.0 - room;
                self.list
                    .go(self.list.at.clamp(least.min(place.y), place.y));
            }
        }
    }

    /// The row at this spot of the page.
    pub(super) fn find(&self, spot: &Spot) -> Option<usize> {
        let (group, title) = spot.row.as_ref()?;
        let mut here = "";
        self.cells.iter().position(|cell| match &cell.item {
            Item::Heading(heading) => {
                here = heading;
                false
            }
            Item::Row { title: known, .. } => here == group && known == title,
            _ => false,
        })
    }
}

/// The settings that are on a page.
pub fn settings_of(page: Page) -> impl Iterator<Item = &'static Setting> {
    let settings = pages::SETTINGS.iter();
    settings.filter(move |setting| setting.page == page)
}

/// Returns the height as well.
///
/// `off` says why something cannot be used.
fn lay_out(
    items: Vec<Item>,
    (x, width): (f64, f64),
    off: &dyn Fn(&Target) -> Option<String>,
    measure: Measure,
) -> (Vec<Cell>, f64) {
    let is_row = |item: Option<&Item>| matches!(item, Some(Item::Row { .. }));
    let columns = (width / PICTURE).round().max(2.0);
    let picture = (width - (columns - 1.0) * PICTURE_GAP) / columns;
    let mut column = 0.0;
    let mut y = 0.0;
    let mut cells: Vec<Cell> = Vec::with_capacity(items.len());
    let nexts: Vec<bool> = (1..=items.len()).map(|at| is_row(items.get(at))).collect();
    let mut was_row = false;
    for (mut item, is_next) in items.into_iter().zip(nexts) {
        if column > 0.0 && !matches!(item, Item::Picture { .. }) {
            column = 0.0;
            y += picture * 0.625 + PICTURE_GAP;
        }
        let mut place = Rect {
            x,
            y,
            w: width,
            h: 0.0,
        };
        let mut control = Rect::default();
        let mut revert = Rect::default();
        let mut handle = Rect::default();
        let mut title_room = width;
        let mut lines = Vec::new();
        let ends = (!was_row, !is_next);
        was_row = false;
        let mut why = None;
        if let Item::Row { target, back, .. } = &mut item {
            why = off(target);
            if why.is_some() {
                *back = None;
            }
        }
        match &item {
            Item::Heading(title) => {
                place.h = if title.is_empty() { 20.0 } else { 48.0 };
                y += place.h;
            }
            Item::Text(text) => {
                let mut wide = |text: &str| measure(text, NOTE);
                lines = wrap(text, width - 8.0, &mut wide);
                place.h = lines.len() as f64 * NOTE_LINE + 12.0;
                y += place.h;
            }
            Item::Picture { .. } => {
                place.x += column * (picture + PICTURE_GAP);
                (place.w, place.h) = (picture, picture * 0.625);
                column += 1.0;
                if column == columns {
                    column = 0.0;
                    y += place.h + PICTURE_GAP;
                }
            }
            Item::Missing(_) => {
                let inside = width - 2.0 * PAD.0;
                let mut wide = |text: &str| measure(text, NOTE);
                lines = wrap(
                    "These settings have no effect without it.",
                    inside,
                    &mut wide,
                );
                let text = TITLE_LINE + lines.len() as f64 * NOTE_LINE;
                // The link has room around it for a finger.
                control = Rect {
                    x: x + PAD.0,
                    y: y + PAD.1 + text,
                    w: measure(GUIDE, LABEL),
                    h: BUTTON,
                };
                place.h = PAD.1 + text + BUTTON;
                y += place.h;
            }
            Item::Row {
                title,
                note,
                control: kind,
                back,
                target,
            } => {
                was_row = true;
                if matches!(target, Target::Shortcut(_)) {
                    handle.w = HANDLE;
                }
                let inside = width - 2.0 * PAD.0 - handle.w;
                let (size, below) = match kind {
                    Control::Switch(_) => (SWITCH, false),
                    Control::Remove => ((BUTTON, BUTTON), false),
                    Control::Button | Control::Nothing => ((0.0, 0.0), false),
                    Control::Slider { .. } => ((inside, SLIDER), true),
                    // It has no more than half of the row, and may be cut.
                    Control::Open(_) => ((inside * 0.55, TITLE_LINE), false),
                    Control::Area { shape, .. } => {
                        let w = SCREEN.0.min(inside).min(SCREEN.1 / shape);
                        ((w, w * shape), true)
                    }
                    Control::Choice { labels, .. } => {
                        let widest = labels.iter().map(|label| measure(label, LABEL));
                        let widest = widest.fold(0.0, f64::max) + 28.0;
                        let whole = widest * labels.len() as f64;
                        if whole <= inside * 0.62 {
                            ((whole, CHOICE), false)
                        } else {
                            ((inside, CHOICE), true)
                        }
                    }
                };
                let taken = if below || size.0 == 0.0 {
                    0.0
                } else {
                    size.0 + 16.0
                };
                let mut wide = |text: &str| measure(text, NOTE);
                lines = match why.as_ref().filter(|why| !why.is_empty()) {
                    Some(why) => wrap(why, inside - taken - OFF_SIGN, &mut wide),
                    None => wrap(note, inside - taken, &mut wide),
                };
                let text = TITLE_LINE + lines.len() as f64 * NOTE_LINE;
                let mut h = (text + 2.0 * PAD.1).max(ROW);
                control = Rect {
                    x: x + width - PAD.0 - size.0,
                    y: y + (h - size.1) / 2.0,
                    w: size.0,
                    h: size.1,
                };
                if below {
                    let between = if matches!(kind, Control::Slider { .. }) {
                        4.0
                    } else {
                        10.0
                    };
                    // Only the picture of a screen can be narrower than the row.
                    control.x = x + (width - size.0) / 2.0;
                    control.y = y + PAD.1 + text + between;
                    h = PAD.1 + text + between + size.1 + PAD.1;
                }
                title_room = inside
                    - match kind {
                        // The title gets what the value leaves.
                        Control::Open(value) => measure(value, LABEL).min(size.0) + 40.0,
                        Control::Slider { .. } => 90.0,
                        Control::Area { area, .. } => measure(&area.label(), LABEL) + 16.0,
                        _ => taken,
                    };
                if back.is_some() {
                    title_room -= REVERT;
                    let end = measure(title, TITLE).min(title_room);
                    let top = if below { PAD.1 } else { (h - text) / 2.0 };
                    revert = Rect {
                        x: x + handle.w + PAD.0 + end,
                        y: y + top + (TITLE_LINE - REVERT) / 2.0,
                        w: REVERT,
                        h: REVERT,
                    };
                }
                if handle.w > 0.0 {
                    handle = Rect { x, y, h, ..handle };
                }
                place.h = h;
                y += h + GAP;
            }
        }
        cells.push(Cell {
            item,
            place,
            control,
            title_room,
            revert,
            handle,
            lines,
            ends,
            off: why,
        });
    }
    if column > 0.0 {
        y += picture * 0.625;
    }
    (cells, y)
}
