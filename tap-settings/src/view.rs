//! Where everything goes, and what fingers, the mouse and keys do there.
//!
//! This is plain arithmetic, so it can be tested on its own. All lengths are in logical pixels.

use std::{path::PathBuf, time::Duration};

use tap_gesture::{Axis, DragGate, Momentum, VelocityTracker};
use tapui::{keys::Key, profiles::Profile, rect::Rect};

use crate::{
    bindings::{self, KeyBinding},
    files::{Files, Val, Which},
    gestures::{Doing, Slot},
    pages::{
        self, About, Choices, Control, Item, Kind, List, Off, OnBar, Page, Part, Section, Setting,
        Target, SECTIONS,
    },
    regions::{self, Area},
    search::{self, Elsewhere, Found, Results, Spot},
    shortcuts::{self, Button, Choice, For, KeysFor, Pad},
    theme::is_installed,
};

/// Size and weight of text.
pub type Style = (u32, u32);
pub const TITLE: Style = (16, 500);
pub const NOTE: Style = (13, 500);
pub const HEADING: Style = (14, 600);
pub const LABEL: Style = (14, 600);

/// A window narrower than this shows the list of pages or one of them, but not both.
const BOTH: f64 = 760.0;
const LIST: f64 = 290.0;
const LIST_SIDE: f64 = 12.0;
const LIST_ROW: f64 = 46.0;
const LIST_HEADING: f64 = 36.0;
/// Over a heading in the list.
const LIST_GAP: f64 = 10.0;
/// Left and right of the text of something that was found.
pub const FOUND_PAD: (f64, f64) = (52.0, 12.0);
pub const FOUND_LINE: f64 = 20.0;
const SEARCH: f64 = 48.0;
/// What stays at the top.
pub const HEADER: f64 = 72.0;
/// The same for the list, where the field for the search is below that.
pub const LIST_TOP: f64 = HEADER + SEARCH + 10.0;
/// A page is no wider than this.
const WIDEST: f64 = 760.0;
const SIDE: f64 = 20.0;
/// Between rows that belong together.
const GAP: f64 = 3.0;
/// Inside of a row, at its sides and above and below.
pub const PAD: (f64, f64) = (20.0, 14.0);
const ROW: f64 = 64.0;
pub const TITLE_LINE: f64 = 22.0;
pub const NOTE_LINE: f64 = 18.0;
const SWITCH: (f64, f64) = (52.0, 32.0);
const CHOICE: f64 = 44.0;
const SLIDER: f64 = 44.0;
const BUTTON: f64 = 44.0;
/// The picture of the screen that a region is on is no larger than this.
const SCREEN: (f64, f64) = (440.0, 300.0);
/// So far from a side of a region, a finger still holds that.
const REACH: f64 = 20.0;
/// A picture is about this wide.
const PICTURE: f64 = 200.0;
const PICTURE_GAP: f64 = 10.0;

const SHEET: f64 = 520.0;
pub const SHEET_TITLE: f64 = 68.0;
const SHEET_ROW: f64 = 54.0;
pub const SHEET_END: f64 = 72.0;
const FIELD: f64 = 54.0;
/// The line with the keys that are chosen, and what is beside the pad.
pub const CHOSEN: f64 = 44.0;
const PAD_SIDE: f64 = 8.0;
/// Around the arrow that sets something back, and the cross that closes the window.
const REVERT: f64 = 40.0;
/// Before the reason why something does nothing.
pub const OFF_SIGN: f64 = 20.0;
pub const CLOSE: f64 = 44.0;
/// What moves a row in its list, at its left.
const HANDLE: f64 = 44.0;

/// The part of its speed that a page loses in a second.
const FRICTION: f64 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scroll {
    pub at: f64,
    momentum: Momentum,
    /// How far it can go.
    most: f64,
}

impl Default for Scroll {
    fn default() -> Self {
        Self {
            at: 0.0,
            momentum: Momentum::new(FRICTION),
            most: 0.0,
        }
    }
}

impl Scroll {
    fn set_most(&mut self, most: f64) {
        self.most = most.max(0.0);
        self.go(self.at);
    }

    fn go(&mut self, to: f64) {
        self.at = to.clamp(0.0, self.most);
        if self.at != to {
            self.momentum.stop();
        }
    }

    fn tick(&mut self, passed: Duration) {
        self.at = self.momentum.step(self.at, self.most, passed);
    }
}

/// An item of the page and its place, as if the page was not scrolled.
#[derive(Debug, Clone)]
pub struct Cell {
    pub item: Item,
    pub place: Rect,
    /// Where its switch or the like is.
    pub control: Rect,
    /// The part for its title.
    pub title_room: f64,
    /// What sets it back, behind the title. Empty if there is nothing to set back.
    pub revert: Rect,
    /// What moves it in its list. Empty if it has no other place.
    pub handle: Rect,
    /// The note in lines, or those of a text.
    pub lines: Vec<String>,
    /// Whether it begins and ends a group of rows.
    pub ends: (bool, bool),
    /// Why it cannot be used, if it cannot. Empty if the page says that for all of its settings.
    pub off: Option<String>,
}

impl Cell {
    /// Whether the lines are about why it cannot be used.
    pub fn says_why(&self) -> bool {
        self.off.as_ref().is_some_and(|why| !why.is_empty())
    }
}

/// Something in the list at the left.
#[derive(Debug, Clone)]
pub enum Entry {
    Section(&'static Section),
    Page(Page),
    /// How much was found.
    Count(String),
    Found(Found),
    Elsewhere(Elsewhere),
}

/// An entry and its place, as if the list was not scrolled.
#[derive(Debug, Clone)]
pub struct Line {
    pub entry: Entry,
    pub place: Rect,
    /// What was found and where it is, in lines.
    pub title: Vec<String>,
    pub path: Vec<String>,
}

/// The field for the search.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub text: Vec<char>,
    pub cursor: usize,
    /// It gets what is typed.
    pub is_open: bool,
}

impl Query {
    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    fn is_empty(&self) -> bool {
        self.text.iter().all(|c| c.is_whitespace())
    }
}

const CUSTOM_KEYS: &str = "Custom keys…";
pub const GUIDE: &str = "Open installation guide";

/// What is chosen in a sheet.
#[derive(Debug, Clone)]
pub enum Pick {
    Set(&'static Setting, String),
    Gesture(Slot, Doing),
    /// Go on to what this new one does.
    NewGesture(Slot),
    KeyBinding(KeyBinding),
    ResetKeyBinding(String),
    /// Go on to the shortcut that a `[[key]]` binding sends.
    SendKey(String),
    /// Add this to a list.
    Add(&'static List, String),
    RemoveRegion(String),
    Reset(Page),
    /// Put a shortcut on the bar.
    AddShortcut(String),
    /// Take this one from the bar.
    RemoveShortcut(usize, String),
    /// Have its default keys.
    ResetShortcut(String),
    /// Go on to the keys for this, which has this title.
    Keys(KeysFor, String),
    /// Go on to the app that gets its own keys for a shortcut.
    KeysInApp(String, Choices),
    /// Go on to the shortcut that a gesture sends.
    Send(Slot),
    /// Write something instead.
    Write(Purpose),
    /// It needs this, which is not there.
    Missing(Part),
}

/// What a text is for.
#[derive(Debug, Clone)]
pub enum Purpose {
    Program(&'static Setting),
    Gesture(Slot),
    KeyCommand(KeyBinding),
    Startup,
    /// Something else for a list, and what that is.
    Add(&'static List, &'static str),
    /// Another name for the region that has this one.
    RegionName(String),
    /// A key for this pad, with the title of that.
    Key(Pad, String),
}

#[derive(Debug, Clone)]
pub enum Body {
    List {
        options: Vec<(String, Pick)>,
        chosen: Option<usize>,
    },
    Field {
        text: Vec<char>,
        cursor: usize,
        purpose: Purpose,
    },
    Keys(Pad),
}

/// Something to choose or write, over the page.
#[derive(Debug, Clone)]
pub struct Sheet {
    pub title: String,
    pub body: Body,
    pub scroll: Scroll,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SheetPlaces {
    pub card: Rect,
    /// The part between the title and the buttons.
    pub list: Rect,
    pub field: Rect,
    pub cancel: Rect,
    pub save: Rect,
}

/// Something to touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    /// Something in the list at the left.
    Entry(usize),
    Search,
    /// What empties the field for the search.
    Clear,
    Back,
    /// The cross in the corner.
    Close,
    /// What sets an item back.
    Revert(usize),
    /// What moves an item in its list.
    Handle(usize),
    /// A whole item.
    Item(usize),
    /// One of the choices in it.
    Choice(usize, usize),
    Slider(usize),
    /// A region on its picture of the screen, or a side of that.
    Area(usize),
    Option(usize),
    /// A button of the pad.
    Key(usize),
    Field,
    Cancel,
    Save,
    Outside,
}

/// Something that has to be done outside of here.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Set(Which, &'static str, Option<Val>),
    /// A program, with what comes before the apps that need a terminal.
    Terminal(String, &'static str),
    Gesture(Slot, Doing),
    SetKeyBinding(KeyBinding),
    /// Move a `[[key]]` binding from the first keys to the second.
    RebindKey(String, String),
    ResetKeyBinding(String),
    AddStartup(String),
    RemoveStartup(usize, String),
    AddTo(&'static List, String),
    RemoveFrom(&'static List, String),
    AddShortcut(String),
    /// From one place in the list to another.
    MoveShortcut(usize, usize),
    /// Where it is, what it is, and what to have there.
    ReplaceShortcut(usize, String, String),
    RemoveShortcut(usize, String),
    SetKeys(String, For, Choice),
    ResetShortcut(String),
    AddRegion,
    MoveRegion(String, Area),
    /// The old name and the new one.
    RenameRegion(String, String),
    RemoveRegion(String),
    Wallpaper(Option<PathBuf>),
    /// Open or navigate the folder picker sheet.
    OpenFolder(Option<PathBuf>),
    /// Set or clear the custom wallpaper pictures folder.
    WallpaperFolder(Option<PathBuf>),
    Colors(bool),
    Light(bool),
    Profile(Profile),
    Reset(Page),
    /// Show in a browser how to install programs.
    OpenGuide,
    /// Close the window.
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pane {
    List,
    Page,
    Sheet,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    Tap,
    /// From where it was.
    Scroll(Pane, f64),
    Slide(usize),
    /// What it holds of a region, and from where on.
    Area(usize, regions::Part, (f64, f64)),
    /// A row, to move it in its list.
    Move(usize),
    /// It moved in a way that means nothing.
    Nothing,
}

#[derive(Debug, Clone)]
struct Finger {
    id: i32,
    gate: DragGate,
    thing: Option<Thing>,
    grab: Grab,
    /// Recent places from top to bottom, with their times.
    trail: VelocityTracker,
}

pub struct View {
    size: (f64, f64),
    pub page: Page,
    /// In a narrow window, the page shows and not the list.
    is_open: bool,
    pub query: Query,
    /// What is in the list.
    pub lines: Vec<Line>,
    /// The page has to come in sight there.
    is_sought: bool,
    /// What was opened last of what was found.
    picked: Option<Spot>,
    /// A row to go to, and then the one that stands out until the next touch.
    wanted: Option<Spot>,
    pub marked: Option<usize>,
    /// What is not installed.
    pub missing: Vec<Part>,
    pub cells: Vec<Cell>,
    pub list: Scroll,
    pub scroll: Scroll,
    pub sheet: Option<Sheet>,
    /// What went wrong last.
    pub problem: Option<String>,
    finger: Option<Finger>,
    /// A slider that is held, and its value.
    slide: Option<(usize, f64)>,
    /// A region that is held, and where it is now.
    held_area: Option<(usize, Area)>,
    /// A row that is held, and how far it is from its place.
    held_row: Option<(usize, f64)>,
}

fn moved(place: Rect, down: f64) -> Rect {
    Rect {
        y: place.y + down,
        ..place
    }
}

/// The list while nothing is searched for.
fn all_pages() -> Vec<Entry> {
    let sections = SECTIONS.iter().flat_map(|section| {
        let heading = (!section.title.is_empty()).then_some(Entry::Section(section));
        let pages = section.pages.iter().map(|page| Entry::Page(*page));
        heading.into_iter().chain(pages)
    });
    sections.collect()
}

/// The list with what was found.
fn entries(results: Results) -> Vec<Entry> {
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
fn wrap(text: &str, room: f64, measure: &mut dyn FnMut(&str) -> f64) -> Vec<String> {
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
    pub fn new(page: Option<Page>) -> Self {
        Self {
            size: (0.0, 0.0),
            page: page.unwrap_or(Page::Wallpaper),
            is_open: page.is_some(),
            query: Query::default(),
            lines: Vec::new(),
            is_sought: true,
            picked: None,
            wanted: None,
            marked: None,
            missing: Vec::new(),
            cells: Vec::new(),
            list: Scroll::default(),
            scroll: Scroll::default(),
            sheet: None,
            problem: None,
            finger: None,
            slide: None,
            held_area: None,
            held_row: None,
        }
    }

    pub fn is_narrow(&self) -> bool {
        self.size.0 < BOTH
    }

    pub fn shows_list(&self) -> bool {
        !self.is_narrow() || !self.is_open
    }

    pub fn shows_page(&self) -> bool {
        !self.is_narrow() || self.is_open
    }

    /// Where the list of pages is.
    pub fn list_place(&self) -> Rect {
        let w = if self.is_narrow() { self.size.0 } else { LIST };
        Rect {
            w,
            h: self.size.1,
            ..Rect::default()
        }
    }

    /// Where the page is, with its header.
    pub fn page_place(&self) -> Rect {
        let x = if self.is_narrow() { 0.0 } else { LIST };
        Rect {
            x,
            w: self.size.0 - x,
            h: self.size.1,
            ..Rect::default()
        }
    }

    pub fn search_place(&self) -> Rect {
        Rect {
            x: LIST_SIDE,
            y: HEADER,
            w: self.list_place().w - 2.0 * LIST_SIDE,
            h: SEARCH,
        }
    }

    /// What empties it, if there is something in it.
    pub fn clear(&self) -> Option<Rect> {
        let place = self.search_place();
        (!self.query.text.is_empty()).then_some(Rect {
            x: place.right() - SEARCH,
            w: SEARCH,
            ..place
        })
    }

    /// The entries of the list that show, and where.
    pub fn shown_lines(&self) -> impl Iterator<Item = (usize, &Line, Rect)> {
        let bottom = self.size.1;
        let lines = self.lines.iter().enumerate();
        lines
            .map(|(index, line)| (index, line, moved(line.place, LIST_TOP - self.list.at)))
            .filter(move |(_, _, place)| place.y < bottom && place.y + place.h > LIST_TOP)
    }

    /// Whether an entry stands for what the page shows.
    pub fn is_here(&self, entry: &Entry) -> bool {
        !self.is_narrow()
            && match entry {
                Entry::Page(page) => *page == self.page,
                Entry::Found(found) => self.picked.as_ref() == Some(&found.spot),
                _ => false,
            }
    }

    /// The field that gets what is typed.
    pub fn writes(&self) -> Option<Rect> {
        match &self.sheet {
            Some(sheet) => {
                let is_field = matches!(sheet.body, Body::Field { .. });
                is_field.then(|| self.sheet_places().field)
            }
            None => {
                let is_there = self.query.is_open && self.shows_list();
                is_there.then(|| self.search_place())
            }
        }
    }

    pub fn back(&self) -> Option<Rect> {
        (self.is_narrow() && self.is_open).then_some(Rect {
            x: 4.0,
            y: 0.0,
            w: 60.0,
            h: HEADER,
        })
    }

    /// The cross that closes the window.
    pub fn close(&self) -> Rect {
        Rect {
            x: self.size.0 - CLOSE - 12.0,
            y: (HEADER - CLOSE) / 2.0,
            w: CLOSE,
            h: CLOSE,
        }
    }

    /// The items that show, and how far they are from their places.
    pub fn shown(&self) -> impl Iterator<Item = (usize, &Cell, Rect)> {
        let bottom = self.size.1;
        let cells = self.cells.iter().enumerate();
        cells
            .map(|(index, cell)| (index, cell, moved(cell.place, self.down_by(index))))
            .filter(move |(_, _, place)| place.y < bottom && place.y + place.h > 0.0)
    }

    pub fn control(&self, index: usize) -> Rect {
        moved(self.cells[index].control, self.down_by(index))
    }

    pub fn revert(&self, index: usize) -> Rect {
        moved(self.cells[index].revert, self.down_by(index))
    }

    pub fn handle(&self, index: usize) -> Rect {
        moved(self.cells[index].handle, self.down_by(index))
    }

    /// How far an item is from the place in its cell.
    fn down_by(&self, index: usize) -> f64 {
        HEADER - self.scroll.at + self.makes_room(index).unwrap_or(0.0)
    }

    /// How far a row is from its place because a finger moves one of its list.
    fn makes_room(&self, index: usize) -> Option<f64> {
        let (held, by) = self.held_row?;
        if index == held {
            return Some(by);
        }
        // Only the rows of a list have these.
        let is_listed = |index: usize| self.cells.get(index).is_some_and(|c| c.handle.w > 0.0);
        if !is_listed(index) || !is_listed(held) {
            return None;
        }
        let middle = |index: usize| {
            let place = self.cells[index].place;
            place.y + place.h / 2.0
        };
        let is_above = middle(index) < middle(held) + by;
        let step = self.cells[held].place.h + GAP;
        match (index < held, is_above) {
            (true, false) => Some(step),
            (false, true) => Some(-step),
            _ => None,
        }
    }

    /// The row that a finger moves.
    pub fn held_row(&self) -> Option<usize> {
        self.held_row.map(|(index, _)| index)
    }

    /// The value that a slider shows.
    pub fn slider_value(&self, index: usize) -> Option<f64> {
        self.slide
            .filter(|(held, _)| *held == index)
            .map(|(_, value)| value)
    }

    /// The place of a region while a finger holds it.
    pub fn held_area(&self, index: usize) -> Option<Area> {
        self.held_area
            .filter(|(held, _)| *held == index)
            .map(|(_, area)| area)
    }

    /// What a finger at this place holds of a region.
    fn area_part(&self, index: usize, at: (f64, f64)) -> Option<regions::Part> {
        let Item::Row {
            control: Control::Area { area, .. },
            ..
        } = &self.cells.get(index)?.item
        else {
            return None;
        };
        let screen = self.control(index);
        let percent = |length: f64, whole: f64| 100.0 * length / whole;
        area.part_at(
            (
                percent(at.0 - screen.x, screen.w),
                percent(at.1 - screen.y, screen.h),
            ),
            (percent(REACH, screen.w), percent(REACH, screen.h)),
        )
    }

    /// How to write that.
    pub fn slider_text(&self, index: usize, value: f64) -> String {
        match &self.cells[index].item {
            Item::Row {
                target:
                    Target::Setting(Setting {
                        kind: Kind::Slider { unit, .. },
                        ..
                    }),
                ..
            } => unit.write(value),
            _ => String::new(),
        }
    }

    /// What is pressed.
    pub fn lit(&self) -> Option<Thing> {
        let finger = self.finger.as_ref()?;
        finger.thing.filter(|_| finger.grab == Grab::Tap)
    }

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

    fn lay_out_list(&mut self, files: &Files, about: &About, measure: Measure) {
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
    fn find(&self, spot: &Spot) -> Option<usize> {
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

    pub fn sheet_places(&self) -> SheetPlaces {
        let Some(sheet) = &self.sheet else {
            return SheetPlaces::default();
        };
        let w = SHEET.min(self.size.0 - 2.0 * 16.0);
        let top = match &sheet.body {
            Body::Keys(_) => SHEET_TITLE + CHOSEN,
            _ => SHEET_TITLE,
        };
        let most = self.size.1 - 2.0 * 16.0 - top - SHEET_END;
        let inside = match &sheet.body {
            Body::List { options, .. } => options.len() as f64 * SHEET_ROW,
            Body::Field { .. } => FIELD + NOTE_LINE + 12.0,
            Body::Keys(pad) => pad.places(w - 2.0 * (12.0 + PAD_SIDE)).1,
        };
        let inside = inside.min(most.max(SHEET_ROW));
        let h = top + inside + SHEET_END;
        let card = Rect {
            x: (self.size.0 - w) / 2.0,
            y: ((self.size.1 - h) / 2.0).max(0.0),
            w,
            h,
        };
        let list = Rect {
            x: card.x + 12.0,
            y: card.y + top,
            w: card.w - 24.0,
            h: inside,
        };
        let button = |right: f64| Rect {
            x: right - 110.0,
            y: card.y + card.h - SHEET_END + (SHEET_END - BUTTON) / 2.0,
            w: 110.0,
            h: BUTTON,
        };
        let right = card.right() - 16.0;
        let (cancel, save, field) = match &sheet.body {
            Body::List { .. } => (button(right), Rect::default(), Rect::default()),
            Body::Keys(_) => (button(right - 118.0), button(right), Rect::default()),
            Body::Field { .. } => {
                let field = Rect {
                    x: card.x + 20.0,
                    w: card.w - 40.0,
                    h: FIELD,
                    ..list
                };
                (button(right - 118.0), button(right), field)
            }
        };
        SheetPlaces {
            card,
            list,
            field,
            cancel,
            save,
        }
    }

    pub fn option_place(&self, index: usize) -> Rect {
        let list = self.sheet_places().list;
        let at = self.sheet.as_ref().map_or(0.0, |sheet| sheet.scroll.at);
        Rect {
            y: list.y + index as f64 * SHEET_ROW - at,
            h: SHEET_ROW - 4.0,
            ..list
        }
    }

    /// The buttons of a pad.
    pub fn key_places(&self) -> Vec<Rect> {
        let Some(Sheet {
            body: Body::Keys(pad),
            scroll,
            ..
        }) = &self.sheet
        else {
            return Vec::new();
        };
        let list = self.sheet_places().list;
        let (mut places, _) = pad.places(list.w - 2.0 * PAD_SIDE);
        for place in &mut places {
            place.x += list.x + PAD_SIDE;
            place.y += list.y - scroll.at;
        }
        places
    }

    fn thing_at(&self, at: (f64, f64)) -> Option<Thing> {
        if let Some(sheet) = &self.sheet {
            let places = self.sheet_places();
            if places.cancel.contains(at) {
                return Some(Thing::Cancel);
            }
            if places.save.contains(at) {
                return Some(Thing::Save);
            }
            if places.field.contains(at) {
                return Some(Thing::Field);
            }
            if let (Body::List { options, .. }, true) = (&sheet.body, places.list.contains(at)) {
                let mut all = 0..options.len();
                let index = all.find(|index| self.option_place(*index).contains(at))?;
                let is_there = !matches!(options[index].1, Pick::Missing(_));
                return is_there.then_some(Thing::Option(index));
            }
            if places.list.contains(at) {
                let keys = self.key_places();
                return keys.iter().position(|key| key.contains(at)).map(Thing::Key);
            }
            return (!places.card.contains(at)).then_some(Thing::Outside);
        }
        if self.back().is_some_and(|back| back.contains(at)) {
            return Some(Thing::Back);
        }
        if self.close().contains(at) {
            return Some(Thing::Close);
        }
        if at.1 < HEADER {
            return None;
        }
        if self.shows_list() && self.list_place().contains(at) {
            if self.clear().is_some_and(|clear| clear.contains(at)) {
                return Some(Thing::Clear);
            }
            if self.search_place().contains(at) {
                return Some(Thing::Search);
            }
            let mut lines = self.shown_lines().filter(|_| at.1 >= LIST_TOP);
            let (index, line, _) = lines.find(|(_, _, place)| place.contains(at))?;
            let leads = matches!(line.entry, Entry::Page(_) | Entry::Found(_));
            return leads.then_some(Thing::Entry(index));
        }
        let (index, cell, _) = self
            .shown()
            .filter(|_| self.shows_page())
            .find(|(_, _, place)| place.contains(at))?;
        if cell.off.is_some() {
            return None;
        }
        if self.revert(index).contains(at) {
            return Some(Thing::Revert(index));
        }
        if self.handle(index).contains(at) {
            return Some(Thing::Handle(index));
        }
        let control = self.control(index);
        match &cell.item {
            Item::Picture { .. } => Some(Thing::Item(index)),
            Item::Row { control: kind, .. } => match kind {
                Control::Choice { labels, .. } => {
                    let part = (at.0 - control.x) / control.w * labels.len() as f64;
                    let is_on = control.contains(at);
                    is_on.then(|| Thing::Choice(index, (part as usize).min(labels.len() - 1)))
                }
                Control::Slider { .. } => {
                    // A little beside it is fine.
                    let wide = Rect {
                        x: control.x - 10.0,
                        w: control.w + 20.0,
                        ..control
                    };
                    wide.contains(at).then_some(Thing::Slider(index))
                }
                Control::Area { .. } => {
                    let part = self.area_part(index, at);
                    part.map(|_| Thing::Area(index))
                }
                Control::Remove => control.contains(at).then_some(Thing::Item(index)),
                Control::Nothing => None,
                _ => Some(Thing::Item(index)),
            },
            Item::Missing(_) => control.contains(at).then_some(Thing::Item(index)),
            _ => None,
        }
    }

    fn pane_at(&self, at: (f64, f64)) -> Pane {
        if self.sheet.is_some() {
            Pane::Sheet
        } else if self.shows_list() && self.list_place().contains(at) {
            Pane::List
        } else {
            Pane::Page
        }
    }

    fn pane(&mut self, pane: Pane) -> Option<&mut Scroll> {
        match pane {
            Pane::List => Some(&mut self.list),
            Pane::Page => Some(&mut self.scroll),
            Pane::Sheet => self.sheet.as_mut().map(|sheet| &mut sheet.scroll),
        }
    }

    pub fn down(&mut self, id: i32, at: (f64, f64), now: Duration) {
        if self.finger.is_some() {
            return;
        }
        let mut thing = self.thing_at(at);
        let pane = self.pane_at(at);
        if pane == Pane::Page {
            self.marked = None;
        }
        if let Some(scroll) = self.pane(pane) {
            // This only stops it.
            if scroll.momentum.stop() != 0.0 {
                thing = None;
            }
        }
        let mut trail = VelocityTracker::new();
        trail.push(now, at.1);
        self.finger = Some(Finger {
            id,
            gate: DragGate::standard(at),
            thing,
            grab: Grab::Tap,
            trail,
        });
    }

    pub fn is_held(&self, id: i32) -> bool {
        self.finger.as_ref().is_some_and(|finger| finger.id == id)
    }

    pub fn motion(&mut self, id: i32, at: (f64, f64), now: Duration) {
        let Some(mut finger) = self.finger.take_if(|finger| finger.id == id) else {
            return;
        };
        let start = finger.gate.origin();
        let (dx, dy) = finger.gate.delta(at);
        finger.trail.push(now, at.1);
        if finger.grab == Grab::Tap {
            if let Some(axis) = finger.gate.update(at) {
                let pane = self.pane_at(start);
                finger.grab = match finger.thing {
                    Some(Thing::Slider(index)) if axis == Axis::Horizontal => Grab::Slide(index),
                    Some(Thing::Area(index)) => match self.area_part(index, start) {
                        Some(part) => Grab::Area(index, part, at),
                        None => Grab::Nothing,
                    },
                    Some(Thing::Handle(index)) => Grab::Move(index),
                    _ if axis == Axis::Vertical && dy.abs() > dx.abs() => {
                        let from = self.pane(pane).map_or(0.0, |scroll| scroll.at);
                        // It starts where the finger is now, and does not jump there.
                        Grab::Scroll(pane, from + dy)
                    }
                    _ => Grab::Nothing,
                };
            }
        }
        match finger.grab {
            Grab::Scroll(pane, from) => {
                if let Some(scroll) = self.pane(pane) {
                    scroll.go(from - dy);
                }
            }
            Grab::Slide(index) => self.slide_to(index, at.0),
            Grab::Area(index, part, from) => {
                self.drag_area(index, part, (at.0 - from.0, at.1 - from.1));
            }
            Grab::Move(index) => self.held_row = Some((index, dy)),
            _ => {}
        }
        self.finger = Some(finger);
    }

    fn drag_area(&mut self, index: usize, part: regions::Part, (dx, dy): (f64, f64)) {
        let Some(cell) = self.cells.get(index) else {
            return;
        };
        if let Item::Row {
            control: Control::Area { area, .. },
            ..
        } = &cell.item
        {
            let screen = cell.control;
            let by = (100.0 * dx / screen.w, 100.0 * dy / screen.h);
            self.held_area = Some((index, area.dragged(part, by)));
        }
    }

    fn slide_to(&mut self, index: usize, x: f64) {
        let Some(cell) = self.cells.get(index) else {
            return;
        };
        if let Item::Row {
            control: Control::Slider { from, to, step, .. },
            ..
        } = cell.item
        {
            let part = ((x - cell.control.x) / cell.control.w).clamp(0.0, 1.0);
            let steps = (part * (to - from) / step).round();
            // Without this, there would be numbers like 0.30000000000000004.
            let value = ((from + steps * step) * 100.0).round() / 100.0;
            // Nor is there a need for a minus in front of nothing.
            self.slide = Some((index, value + 0.0));
        }
    }

    pub fn up(&mut self, id: i32, now: Duration, files: &Files) -> Option<Act> {
        let finger = self.finger.take_if(|finger| finger.id == id)?;
        match finger.grab {
            Grab::Tap => {
                if let Some(Thing::Slider(index)) = finger.thing {
                    self.slide_to(index, finger.gate.origin().0);
                    return self.let_go();
                }
                self.tap(finger.thing?, files)
            }
            Grab::Slide(_) => self.let_go(),
            Grab::Area(..) => {
                let (index, area) = self.held_area.take()?;
                match &self.cells.get(index)?.item {
                    Item::Row {
                        target: Target::Region(name),
                        ..
                    } => Some(Act::MoveRegion(name.clone(), area)),
                    _ => None,
                }
            }
            Grab::Move(index) => {
                // It goes past those that made room for it.
                let rows = 0..self.cells.len();
                let passed = rows.filter(|row| *row != index && self.makes_room(*row).is_some());
                let passed = passed.count();
                let (_, by) = self.held_row.take()?;
                let target = match &self.cells.get(index)?.item {
                    Item::Row { target, .. } => target,
                    _ => return None,
                };
                let from = match target {
                    Target::Shortcut(on_bar) if passed > 0 => on_bar.index,
                    _ => return None,
                };
                let to = if by > 0.0 {
                    from + passed
                } else {
                    from - passed
                };
                Some(Act::MoveShortcut(from, to))
            }
            Grab::Scroll(pane, _) => {
                let speed = -finger.trail.velocity(now);
                if let Some(scroll) = self.pane(pane).filter(|_| speed != 0.0) {
                    scroll.momentum.speed = speed;
                }
                None
            }
            Grab::Nothing => None,
        }
    }

    pub fn cancel(&mut self) {
        self.finger = None;
        self.slide = None;
        self.held_area = None;
        self.held_row = None;
    }

    /// Set what the slider shows.
    fn let_go(&mut self) -> Option<Act> {
        let (index, value) = self.slide.take()?;
        let cell = self.cells.get_mut(index)?;
        let Item::Row {
            control: Control::Slider { value: shown, .. },
            target: Target::Setting(setting),
            ..
        } = &mut cell.item
        else {
            return None;
        };
        *shown = value;
        Some(Act::Set(
            setting.which,
            setting.key,
            Some(Val::Number(value)),
        ))
    }

    pub fn wheel(&mut self, at: (f64, f64), by: f64) {
        let pane = self.pane_at(at);
        if let Some(scroll) = self.pane(pane) {
            scroll.momentum.stop();
            scroll.go(scroll.at + by);
        }
    }

    /// Move along with what was set in motion. Returns whether anything still moves.
    pub fn tick(&mut self, passed: Duration) -> bool {
        let sheet = self.sheet.as_mut().map(|sheet| &mut sheet.scroll);
        let mut any = false;
        for scroll in [&mut self.list, &mut self.scroll].into_iter().chain(sheet) {
            if scroll.momentum.is_moving() {
                scroll.tick(passed);
                any = true;
            }
        }
        any
    }

    pub fn go_to(&mut self, page: Page) {
        self.page = page;
        self.is_open = true;
        self.scroll = Scroll::default();
        self.sheet = None;
        self.problem = None;
        self.marked = None;
        self.is_sought = true;
    }

    /// Open what was found.
    fn go_to_spot(&mut self, spot: Spot) {
        self.go_to(spot.page);
        self.query.is_open = false;
        self.picked = Some(spot.clone());
        self.wanted = Some(spot);
    }

    /// Search for something else, or for nothing.
    fn ask(&mut self, change: impl FnOnce(&mut Query)) {
        change(&mut self.query);
        self.list = Scroll::default();
        self.picked = None;
        self.is_sought = true;
    }

    fn tap(&mut self, thing: Thing, files: &Files) -> Option<Act> {
        self.problem = None;
        if self.sheet.is_none() {
            self.query.is_open = matches!(thing, Thing::Search | Thing::Clear);
        }
        match thing {
            Thing::Entry(index) => match self.lines.get(index)?.entry.clone() {
                Entry::Page(page) => self.go_to(page),
                Entry::Found(found) => self.go_to_spot(found.spot),
                _ => {}
            },
            Thing::Search => self.query.cursor = self.query.text.len(),
            Thing::Clear => self.ask(|query| {
                query.text.clear();
                query.cursor = 0;
            }),
            Thing::Back => self.is_open = false,
            Thing::Close => return Some(Act::Close),
            Thing::Revert(index) => match &self.cells.get(index)?.item {
                Item::Row {
                    back: Some(back), ..
                } => return Some((**back).clone()),
                _ => return None,
            },
            Thing::Outside | Thing::Cancel => self.sheet = None,
            Thing::Save => return self.save(files),
            Thing::Option(index) => return self.pick(index, files),
            Thing::Key(index) => self.press_key(index),
            Thing::Item(index) => return self.touch_item(index, files),
            Thing::Choice(index, choice) => {
                let Item::Row { target, .. } = &self.cells.get(index)?.item else {
                    return None;
                };
                return match target {
                    Target::Style => Some(Act::Light(choice == 1)),
                    Target::Profile(profiles) => profiles.get(choice).copied().map(Act::Profile),
                    Target::Setting(setting) => {
                        let Kind::Choice(choices) = setting.kind else {
                            return None;
                        };
                        let value = choices[choice].1.val();
                        Some(Act::Set(setting.which, setting.key, value))
                    }
                    _ => None,
                };
            }
            Thing::Slider(_) | Thing::Area(_) | Thing::Handle(_) | Thing::Field => {}
        }
        None
    }

    fn touch_item(&mut self, index: usize, files: &Files) -> Option<Act> {
        let (title, target, control) = match &self.cells.get(index)?.item {
            Item::Picture { path, .. } => return Some(Act::Wallpaper(path.clone())),
            Item::Missing(_) => return Some(Act::OpenGuide),
            Item::Row {
                title,
                target,
                control,
                ..
            } => (title.clone(), target.clone(), control),
            _ => return None,
        };
        if let Control::Switch(on) = control {
            return Some(match target {
                Target::Setting(setting) => {
                    Act::Set(setting.which, setting.key, Some(Val::Bool(!on)))
                }
                _ => Act::Colors(!on),
            });
        }
        match target {
            Target::Setting(setting) => self.choose_program(setting, files),
            Target::Gesture(slot) => self.choose_action(slot, files),
            Target::KeyBinding(binding) => self.open_key_binding(binding, files),
            Target::AddKeyBinding => {
                self.choose_keys(KeysFor::NewBinding, "Add keyboard shortcut".into(), files);
            }
            Target::Startup(at) => return Some(Act::RemoveStartup(at, title)),
            Target::AddStartup => self.write(Purpose::Startup, ""),
            Target::Listed(list, text) => return Some(Act::RemoveFrom(list, text)),
            Target::AddTo(list, others) => {
                let others = others.into_iter();
                let pick = |(name, text)| (name, Pick::Add(list, text));
                let mut options: Vec<_> = others.map(pick).collect();
                if let Some(what) = list.other {
                    let write = Pick::Write(Purpose::Add(list, what));
                    options.push((format!("Custom {what}…"), write));
                }
                self.open_list(list.add.into(), options, None);
            }
            Target::Shortcut(on_bar) => self.open_shortcut(on_bar, files),
            Target::AddShortcut(names) => {
                let names = names.into_iter();
                let options = names.map(|name| (name.clone(), Pick::AddShortcut(name)));
                let mut options: Vec<_> = options.collect();
                let keys = Pick::Keys(KeysFor::New, "Custom keys".into());
                options.push((CUSTOM_KEYS.into(), keys));
                self.open_list("Add shortcut".into(), options, None);
            }
            Target::AddGesture(slots) => {
                let slots = slots.into_iter();
                let options = slots.map(|slot| (slot.moves_label(), Pick::NewGesture(slot)));
                self.open_list("Add gesture".into(), options.collect(), None);
            }
            Target::RegionName(name) => self.write(Purpose::RegionName(name.clone()), &name),
            Target::RemoveRegion(name) => {
                let title = format!("Remove \"{name}\"?");
                let remove = "Remove region and its gestures".into();
                self.open_list(title, vec![(remove, Pick::RemoveRegion(name))], None);
            }
            Target::AddRegion => return Some(Act::AddRegion),
            Target::WallpaperFolder => {
                return Some(Act::OpenFolder(pages::wallpaper_folder(files)));
            }
            Target::GoTo(page) => self.go_to(page),
            Target::Reset(page) => {
                self.open_list(
                    format!("Reset \"{}\"?", page.title()),
                    vec![("Reset page to defaults".into(), Pick::Reset(page))],
                    None,
                );
            }
            _ => {}
        }
        None
    }

    fn open_list(&mut self, title: String, options: Vec<(String, Pick)>, chosen: Option<usize>) {
        self.sheet = Some(Sheet {
            title,
            body: Body::List { options, chosen },
            scroll: Scroll::default(),
        });
        // The chosen one has to be in sight.
        let list = self.sheet_places().list;
        let rows = match &self.sheet {
            Some(Sheet {
                body: Body::List { options, .. },
                ..
            }) => options.len() as f64 * SHEET_ROW,
            _ => 0.0,
        };
        if let Some(sheet) = &mut self.sheet {
            sheet.scroll.set_most(rows - list.h);
            let row = chosen.unwrap_or_default() as f64 * SHEET_ROW;
            sheet.scroll.go(row - (list.h - SHEET_ROW) / 2.0);
        }
    }

    /// One of a list, which can need something that is not installed.
    fn option(&self, title: &str, pick: Pick, part: Option<Part>, files: &Files) -> (String, Pick) {
        match part.filter(|part| self.missing.contains(part)) {
            Some(part) => {
                let title = match part.configured(files) {
                    Some(program) => format!("{title} (requires {program})"),
                    None => format!("{title} (no on-screen keyboard set)"),
                };
                (title, Pick::Missing(part))
            }
            None => (title.into(), pick),
        }
    }

    fn choose_program(&mut self, setting: &'static Setting, files: &Files) {
        let Kind::Program(programs) = setting.kind else {
            return;
        };
        let now = setting.text(files);
        let there = programs
            .iter()
            .filter(|p| p.command == now || p.part.is_some() || is_installed(p.command));
        let mut options: Vec<(String, Pick)> = there
            .map(|p| {
                let set = Pick::Set(setting, p.command.into());
                self.option(p.title, set, p.part, files)
            })
            .collect();
        let is_now = |(_, pick): &(String, Pick)| matches!(pick, Pick::Set(_, c) if *c == now);
        let mut chosen = options.iter().position(is_now);
        if chosen.is_none() && !now.is_empty() {
            chosen = Some(options.len());
            options.push((now.clone(), Pick::Set(setting, now)));
        }
        let other = Pick::Write(Purpose::Program(setting));
        options.push(("Custom command…".into(), other));
        self.open_list(setting.title.into(), options, chosen);
    }

    fn choose_action(&mut self, slot: Slot, files: &Files) {
        let used = files.gestures();
        let now = used.into_iter().find(|(known, _)| *known == slot);
        let now = now.map(|(_, doing)| doing);
        // In a region, there are only those that were added.
        let is_new = slot.region.is_some() && now.is_none();
        let now = now.unwrap_or_else(Doing::nothing);
        let send = ("Send shortcut…".to_string(), Pick::Send(slot.clone()));
        let actions = slot.actions().map(|(name, label)| {
            let doing = Doing::Action(name.into());
            let gesture = Pick::Gesture(slot.clone(), doing);
            self.option(label, gesture, Part::for_action(name, files), files)
        });
        let mut options: Vec<(String, Pick)> = std::iter::once(send).chain(actions).collect();
        let is_now = |(_, pick): &(String, Pick)| matches!(pick, Pick::Gesture(_, d) if *d == now);
        let mut chosen = options.iter().position(is_now);
        if chosen.is_none() && !is_new {
            chosen = Some(options.len());
            options.push((now.label(), Pick::Gesture(slot.clone(), now)));
        }
        let title = slot.whole_label();
        let other = Pick::Write(Purpose::Gesture(slot.clone()));
        options.push(("Custom command…".into(), other));
        if slot.region.is_some() && !is_new {
            let nothing = Pick::Gesture(slot, Doing::nothing());
            options.push(("Remove gesture".into(), nothing));
        }
        self.open_list(title, options, chosen);
    }

    /// What can be done with a shortcut on the bar.
    fn open_shortcut(&mut self, on_bar: OnBar, files: &Files) {
        let OnBar {
            index,
            text,
            own,
            apps,
        } = on_bar;
        let mut options = Vec::new();
        if let Some(shortcut) = files.shortcut(&text) {
            let mut add = |label: String, apps: For| {
                let keys = shortcut.get(&apps);
                let keys = keys.map_or("Same as all apps".into(), shortcuts::label);
                let title = format!("{text}: {label}");
                let pick = Pick::Keys(KeysFor::Named(text.clone(), apps), title);
                options.push((format!("{label}: {keys}"), pick));
            };
            add("All apps".into(), For::All);
            add("Terminals".into(), For::Terminals);
            for (name, app_id) in own {
                add(name, For::App(app_id));
            }
            let add_app = Pick::KeysInApp(text.clone(), apps);
            options.push(("Add app…".into(), add_app));
            let default = files.default_shortcuts().into_iter();
            let mut default = default.filter(|default| default.name == text);
            if default.next().is_some_and(|default| default != shortcut) {
                let reset = Pick::ResetShortcut(text.clone());
                options.push(("Reset keys to defaults".into(), reset));
            }
        } else {
            let keys = KeysFor::Instead(index, text.clone());
            let change = Pick::Keys(keys, "Custom keys".into());
            options.push(("Change keys…".into(), change));
        }
        let title = shortcuts::tidy(&text);
        let remove = Pick::RemoveShortcut(index, text);
        options.push(("Remove from bar".into(), remove));
        self.open_list(title, options, None);
    }

    /// What a gesture can send.
    fn choose_shortcut(&mut self, slot: Slot, files: &Files) {
        let known = files.shortcuts().into_iter();
        let mut options: Vec<_> = known
            .map(|shortcut| {
                let label = format!("{} ({})", shortcut.name, shortcuts::label(&shortcut.keys));
                let doing = Doing::Shortcut(shortcut.name);
                (label, Pick::Gesture(slot.clone(), doing))
            })
            .collect();
        let title = slot.whole_label();
        let keys = Pick::Keys(KeysFor::Gesture(slot), title.clone());
        options.push((CUSTOM_KEYS.into(), keys));
        self.open_list(title, options, None);
    }

    fn open_key_binding(&mut self, binding: KeyBinding, files: &Files) {
        let title = bindings::label(&binding.keys);
        let rebind = Pick::Keys(KeysFor::Rebind(binding.keys.clone()), title.clone());
        let mut options = vec![("Change keys…".to_string(), rebind)];
        if binding.doing != Doing::nothing() {
            let locked = binding.works_when_locked();
            let next = !locked;
            let when_locked = (next
                != bindings::default_when_locked(&binding.keys, &binding.doing))
            .then_some(next);
            let toggled = KeyBinding {
                when_locked,
                ..binding.clone()
            };
            let label = format!(
                "Works on lock screen: {}",
                if locked { "On" } else { "Off" }
            );
            options.push((label, Pick::KeyBinding(toggled)));
        }
        options.push(("Send shortcut…".into(), Pick::SendKey(binding.keys.clone())));
        let actions = bindings::actions().map(|(name, label)| {
            let next = KeyBinding {
                keys: binding.keys.clone(),
                doing: Doing::Action(name.into()),
                when_locked: None,
            };
            let pick = Pick::KeyBinding(next);
            self.option(label, pick, Part::for_action(name, files), files)
        });
        options.extend(actions);
        let is_now = |(_, pick): &(String, Pick)| matches!(pick, Pick::KeyBinding(candidate) if candidate.doing == binding.doing);
        let mut chosen = options.iter().position(is_now);
        if chosen.is_none() {
            chosen = Some(options.len());
            options.push((
                bindings::action_label(&binding.doing),
                Pick::KeyBinding(binding.clone()),
            ));
        }
        let custom = Pick::Write(Purpose::KeyCommand(binding.clone()));
        options.push(("Custom command…".into(), custom));
        let defaults = files.default_key_bindings();
        let default = defaults
            .iter()
            .find(|known| bindings::same_keys(&known.keys, &binding.keys));
        match default {
            None => {
                options.push((
                    "Remove shortcut".into(),
                    Pick::ResetKeyBinding(binding.keys),
                ));
            }
            Some(default) if !binding.matches(default) => {
                options.push((
                    "Reset to default".into(),
                    Pick::ResetKeyBinding(binding.keys),
                ));
            }
            Some(_) => {}
        }
        self.open_list(title, options, chosen);
    }

    fn choose_key_action(&mut self, keys: String, files: &Files) {
        if let Some(existing) = files
            .key_bindings()
            .into_iter()
            .find(|known| bindings::same_keys(&known.keys, &keys))
        {
            self.open_key_binding(existing, files);
            return;
        }
        let title = bindings::label(&keys);
        let mut options = vec![("Send shortcut…".to_string(), Pick::SendKey(keys.clone()))];
        let actions =
            bindings::actions()
                .filter(|(name, _)| *name != "none")
                .map(|(name, label)| {
                    let next = KeyBinding {
                        keys: keys.clone(),
                        doing: Doing::Action(name.into()),
                        when_locked: None,
                    };
                    let pick = Pick::KeyBinding(next);
                    self.option(label, pick, Part::for_action(name, files), files)
                });
        options.extend(actions);
        let empty = KeyBinding {
            keys,
            doing: Doing::nothing(),
            when_locked: None,
        };
        options.push((
            "Custom command…".into(),
            Pick::Write(Purpose::KeyCommand(empty)),
        ));
        self.open_list(title, options, None);
    }

    fn choose_key_shortcut(&mut self, keys: String, files: &Files) {
        let known = files.shortcuts().into_iter();
        let options: Vec<_> = known
            .map(|shortcut| {
                let label = format!("{} ({})", shortcut.name, shortcuts::label(&shortcut.keys));
                let next = KeyBinding {
                    keys: keys.clone(),
                    doing: Doing::Shortcut(shortcut.name),
                    when_locked: None,
                };
                (label, Pick::KeyBinding(next))
            })
            .collect();
        self.open_list(bindings::label(&keys), options, None);
    }

    fn choose_keys(&mut self, what: KeysFor, title: String, files: &Files) {
        let pad = match &what {
            KeysFor::Instead(_, now) => Pad::new(what.clone(), now),
            KeysFor::Rebind(now) => Pad::new(what.clone(), now),
            KeysFor::Named(name, apps) => {
                let Some(shortcut) = files.shortcut(name) else {
                    return;
                };
                let instead = match shortcut.get(apps) {
                    None => Some(Choice::Same),
                    Some("") => Some(Choice::Nothing),
                    Some(_) => None,
                };
                let now = shortcut.get(apps).filter(|keys| !keys.is_empty());
                let mut pad = Pad::new(what.clone(), now.unwrap_or(&shortcut.keys));
                if let Some(instead) = instead {
                    pad.press(&Button::Choice(instead));
                }
                pad
            }
            KeysFor::New | KeysFor::Gesture(_) | KeysFor::NewBinding => Pad::new(what.clone(), ""),
        };
        self.open_pad(pad, title);
    }

    fn open_pad(&mut self, pad: Pad, title: String) {
        self.sheet = Some(Sheet {
            title,
            body: Body::Keys(pad),
            scroll: Scroll::default(),
        });
    }

    fn press_key(&mut self, index: usize) {
        let Some(sheet) = &mut self.sheet else { return };
        let Body::Keys(pad) = &mut sheet.body else {
            return;
        };
        match pad.buttons.get(index).cloned() {
            Some(Button::Other) => {
                let purpose = Purpose::Key(pad.clone(), sheet.title.clone());
                self.write(purpose, "");
            }
            Some(button) => pad.press(&button),
            None => {}
        }
    }

    fn write(&mut self, purpose: Purpose, text: &str) {
        let title = match &purpose {
            Purpose::Program(setting) => setting.title.into(),
            Purpose::Gesture(slot) => slot.whole_label(),
            Purpose::KeyCommand(binding) => bindings::label(&binding.keys),
            Purpose::Startup => "Add startup program".into(),
            Purpose::Add(_, what) => format!("Custom {what}"),
            Purpose::RegionName(_) => "Region name".into(),
            Purpose::Key(..) => "Key name".into(),
        };
        let text: Vec<char> = text.chars().collect();
        self.sheet = Some(Sheet {
            title,
            body: Body::Field {
                cursor: text.len(),
                text,
                purpose,
            },
            scroll: Scroll::default(),
        });
    }

    fn pick(&mut self, index: usize, files: &Files) -> Option<Act> {
        let sheet = self.sheet.take()?;
        let Body::List { options, chosen } = sheet.body else {
            return None;
        };
        let now = chosen.and_then(|chosen| options.get(chosen)).cloned();
        let (_, pick) = options.into_iter().nth(index)?;
        Some(match pick {
            Pick::Missing(_) => return None,
            Pick::Reset(page) => Act::Reset(page),
            Pick::Gesture(slot, doing) => Act::Gesture(slot, doing),
            Pick::KeyBinding(binding) => Act::SetKeyBinding(binding),
            Pick::ResetKeyBinding(keys) => Act::ResetKeyBinding(keys),
            Pick::SendKey(keys) => {
                self.choose_key_shortcut(keys, files);
                return None;
            }
            Pick::Set(setting, command) => setting.set_program(command),
            Pick::Add(list, text) => Act::AddTo(list, text),
            Pick::RemoveRegion(name) => Act::RemoveRegion(name),
            Pick::AddShortcut(name) => Act::AddShortcut(name),
            Pick::RemoveShortcut(index, text) => Act::RemoveShortcut(index, text),
            Pick::ResetShortcut(name) => Act::ResetShortcut(name),
            Pick::Keys(what, title) => {
                self.choose_keys(what, title, files);
                return None;
            }
            Pick::KeysInApp(shortcut, apps) => {
                let options = apps.iter().map(|(name, app_id)| {
                    let what = KeysFor::Named(shortcut.clone(), For::App(app_id.clone()));
                    let title = format!("{shortcut}: {name}");
                    (name.clone(), Pick::Keys(what, title))
                });
                self.open_list(format!("{shortcut}: Add app"), options.collect(), None);
                return None;
            }
            Pick::Send(slot) => {
                self.choose_shortcut(slot, files);
                return None;
            }
            Pick::NewGesture(slot) => {
                self.choose_action(slot, files);
                return None;
            }
            Pick::Write(purpose) => {
                // Changing the old one is often quicker than starting over.
                let old = match now {
                    Some((_, Pick::Set(_, command))) if command != "bar" => command,
                    Some((_, Pick::Gesture(_, Doing::Run(command)))) => command,
                    Some((
                        _,
                        Pick::KeyBinding(KeyBinding {
                            doing: Doing::Run(command),
                            ..
                        }),
                    )) => command,
                    _ => String::new(),
                };
                self.write(purpose, &old);
                return None;
            }
        })
    }

    fn save(&mut self, files: &Files) -> Option<Act> {
        let (text, purpose) = match self.sheet.take()?.body {
            Body::List { .. } => return None,
            Body::Keys(pad) => {
                if pad.what == KeysFor::NewBinding {
                    if let Some(Choice::Keys(keys)) = pad.choice() {
                        self.choose_key_action(keys, files);
                    }
                    return None;
                }
                return save_keys(pad);
            }
            Body::Field { text, purpose, .. } => (text, purpose),
        };
        let text: String = text.into_iter().collect();
        let text = text.trim().to_string();
        match purpose {
            Purpose::Program(setting) => Some(setting.set_program(text)),
            Purpose::Key(mut pad, title) => {
                if !text.is_empty() && !pad.use_key(&text) {
                    self.problem = Some(format!("Unknown key: {text}"));
                }
                self.open_pad(pad, title);
                None
            }
            _ if text.is_empty() => None,
            Purpose::Gesture(slot) => Some(Act::Gesture(slot, Doing::Run(text))),
            Purpose::KeyCommand(binding) => Some(Act::SetKeyBinding(KeyBinding {
                keys: binding.keys,
                doing: Doing::Run(text),
                when_locked: binding.when_locked,
            })),
            Purpose::Startup => Some(Act::AddStartup(text)),
            Purpose::Add(list, _) => Some(Act::AddTo(list, text)),
            Purpose::RegionName(old) => Some(Act::RenameRegion(old, text)),
        }
    }

    /// Returns `None` if this means nothing here.
    pub fn key(&mut self, key: &Key, files: &Files) -> Option<Act> {
        if let Some(sheet) = &mut self.sheet {
            match (&mut sheet.body, key) {
                (_, Key::Escape) => self.sheet = None,
                (Body::Field { .. } | Body::Keys(_), Key::Enter) => return self.save(files),
                (Body::Keys(pad), Key::Text(text)) => {
                    let name = if text == " " { "Space" } else { text };
                    pad.use_key(name);
                }
                (Body::Field { text, cursor, .. }, key) => edit(text, cursor, key),
                (Body::List { .. }, Key::Up) => sheet.scroll.go(sheet.scroll.at - SHEET_ROW),
                (Body::List { .. }, Key::Down) => sheet.scroll.go(sheet.scroll.at + SHEET_ROW),
                _ => {}
            }
            return None;
        }
        // Typing starts a search, or goes on with it.
        let is_search = self.query.is_open && self.shows_list();
        let asks = match key {
            Key::Text(text) => is_search || !text.trim().is_empty(),
            Key::Back | Key::BackWord => is_search || !self.query.text.is_empty(),
            Key::Left | Key::Right => is_search,
            _ => false,
        };
        if asks {
            if self.is_narrow() {
                self.is_open = false;
            }
            self.query.is_open = true;
            let before = self.query.text.clone();
            let mut query = std::mem::take(&mut self.query);
            edit(&mut query.text, &mut query.cursor, key);
            if query.text == before {
                self.query = query;
            } else {
                self.ask(|old| *old = query);
            }
            return None;
        }
        let here = Page::ALL.iter().position(|page| *page == self.page);
        match key {
            Key::Enter if is_search => {
                let mut entries = self.lines.iter().map(|line| &line.entry);
                let first = entries.find_map(|entry| match entry {
                    Entry::Found(found) => Some(found.spot.clone()),
                    _ => None,
                });
                if let Some(first) = first {
                    self.go_to_spot(first);
                }
            }
            Key::Escape if self.is_narrow() && self.is_open => self.is_open = false,
            Key::Escape => self.ask(|query| *query = Query::default()),
            Key::Up => self.scroll.go(self.scroll.at - ROW),
            Key::Down => self.scroll.go(self.scroll.at + ROW),
            // From page to page.
            Key::Right => {
                let next = here.unwrap_or_default() + 1;
                self.go_to(Page::ALL[next % Page::ALL.len()]);
            }
            Key::Left => {
                let before = here.unwrap_or_default() + Page::ALL.len() - 1;
                self.go_to(Page::ALL[before % Page::ALL.len()]);
            }
            _ => {}
        }
        None
    }
}

fn save_keys(pad: Pad) -> Option<Act> {
    let choice = pad.choice()?;
    Some(match (pad.what, choice) {
        (KeysFor::Named(name, apps), choice) => Act::SetKeys(name, apps, choice),
        (KeysFor::New, Choice::Keys(keys)) => Act::AddShortcut(keys),
        (KeysFor::Instead(index, old), Choice::Keys(keys)) => {
            Act::ReplaceShortcut(index, old, keys)
        }
        (KeysFor::Gesture(slot), Choice::Keys(keys)) => Act::Gesture(slot, Doing::Shortcut(keys)),
        (KeysFor::Rebind(old), Choice::Keys(keys)) => Act::RebindKey(old, keys),
        _ => return None,
    })
}

fn edit(text: &mut Vec<char>, cursor: &mut usize, key: &Key) {
    match key {
        Key::Text(new) => {
            let new: Vec<char> = new.chars().filter(|c| !c.is_control()).collect();
            let count = new.len();
            text.splice(*cursor..*cursor, new);
            *cursor += count;
        }
        Key::Back if *cursor > 0 => {
            *cursor -= 1;
            text.remove(*cursor);
        }
        Key::BackWord => {
            let before = &text[..*cursor];
            let end = before.iter().rposition(|c| *c != ' ').unwrap_or(0);
            let start = before[..end].iter().rposition(|c| *c == ' ');
            let start = start.map_or(0, |at| at + 1);
            text.drain(start..*cursor);
            *cursor = start;
        }
        Key::Left => *cursor = cursor.saturating_sub(1),
        Key::Right => *cursor = (*cursor + 1).min(text.len()),
        Key::Up => *cursor = 0,
        Key::Down => *cursor = text.len(),
        _ => {}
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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    const WIDE: (f64, f64) = (1368.0, 912.0);

    fn files() -> Files {
        Files::new(Path::new("/nowhere"))
    }

    fn update_with(view: &mut View, size: (f64, f64), files: &Files) {
        let mut measure =
            |text: &str, (size, _): Style| text.chars().count() as f64 * f64::from(size) * 0.55;
        view.update(size, files, &About::default(), &mut measure);
    }

    fn view(page: Page, size: (f64, f64)) -> View {
        let mut view = View::new(Some(page));
        update(&mut view, size);
        view
    }

    fn update(view: &mut View, size: (f64, f64)) {
        update_with(view, size, &files());
    }

    fn middle(place: Rect) -> (f64, f64) {
        (place.x + place.w / 2.0, place.y + place.h / 2.0)
    }

    fn row(view: &View, wanted: &str) -> usize {
        let is_it = |cell: &Cell| matches!(&cell.item, Item::Row { title, .. } if title == wanted);
        view.cells.iter().position(is_it).expect(wanted)
    }

    fn ms(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    fn tap(view: &mut View, at: (f64, f64)) -> Option<Act> {
        view.down(0, at, ms(0));
        view.up(0, ms(50), &files())
    }

    /// Whether something reaches out of the page or into the next one.
    #[test]
    fn everything_fits_in_any_window() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = Files::new(dir.path());
        files.add_region().unwrap();
        for size in [
            WIDE,
            (912.0, 1368.0),
            (683.0, 912.0),
            (360.0, 640.0),
            (1368.0, 300.0),
        ] {
            for page in Page::ALL {
                let mut view = View::new(Some(page));
                update_with(&mut view, size, &files);
                let room = view.page_place();
                let mut bottom = 0.0;
                for cell in &view.cells {
                    let what = format!("{page:?} at {size:?}: {cell:?}");
                    let place = cell.place;
                    assert!(place.x >= room.x && place.right() <= room.right(), "{what}");
                    assert!(place.w > 0.0 && place.h > 0.0, "{what}");
                    assert!(place.y >= bottom, "{what}");
                    bottom = place.y + place.h;
                    let control = cell.control;
                    if control.w > 0.0 {
                        assert!(control.x >= place.x && control.right() <= place.right());
                        assert!(control.y >= place.y, "{what}");
                        assert!(control.y + control.h <= bottom, "{what}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_tap_switches_and_chooses() {
        let mut view = view(Page::Bar, WIDE);
        let place = view.control(row(&view, "Slide from anywhere on the bottom edge"));
        let off = Some(Val::Bool(false));
        assert_eq!(
            tap(&mut view, middle(place)),
            Some(Act::Set(Which::Shell, "start-anywhere", off))
        );
        let place = view.control(row(&view, "Time format"));
        let last = (place.right() - 5.0, middle(place).1);
        let hours = Some(Val::Text("24".into()));
        assert_eq!(
            tap(&mut view, last),
            Some(Act::Set(Which::Shell, "hours", hours))
        );
    }

    #[test]
    fn one_setting_goes_back_to_its_default() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = Files::new(dir.path());
        let title = "Slide from anywhere on the bottom edge";
        let key = "start-anywhere";
        files
            .set(Which::Shell, key, Some(&Val::Bool(false)))
            .unwrap();
        for size in [WIDE, (400.0, 600.0), (330.0, 600.0)] {
            let mut view = View::new(Some(Page::Bar));
            update_with(&mut view, size, &files);
            let index = row(&view, title);
            let (back, place) = (view.revert(index), view.cells[index].place);
            assert!(back.x > place.x && back.right() <= view.control(index).x);
            let on = Some(Val::Bool(true));
            let act = Act::Set(Which::Shell, key, on);
            assert_eq!(tap(&mut view, middle(back)), Some(act));
            let other = row(&view, "Short slide distance");
            assert_eq!(view.revert(other).w, 0.0);
        }
    }

    #[test]
    fn the_cross_closes_the_window_but_not_through_a_sheet() {
        for size in [WIDE, (400.0, 600.0)] {
            let mut view = view(Page::Gestures, size);
            let cross = middle(view.close());
            assert_eq!(tap(&mut view, cross), Some(Act::Close));
            let at = middle(view.cells[row(&view, "Swipe left")].place).down();
            tap(&mut view, at);
            assert!(view.sheet.is_some());
            assert_eq!(tap(&mut view, cross), None);
        }
    }

    #[test]
    fn sliders_follow_sideways_and_pages_scroll_over_them() {
        let mut view = view(Page::Touchpad, (1368.0, 400.0));
        let index = row(&view, "Pointer speed");
        let down = view.control(index).y - 200.0;
        view.wheel((900.0, 200.0), down);
        let place = view.control(index);
        let (x, y) = middle(place);
        view.down(3, (x, y), ms(0));
        view.motion(3, (x + 30.0, y + 5.0), ms(10));
        view.motion(3, (place.right() + 50.0, y + 90.0), ms(20));
        assert_eq!(view.slider_value(index), Some(1.0));
        view.motion(3, (x + place.w * 0.151, y), ms(30));
        let act = view.up(3, ms(40), &files());
        let value = Some(Val::Number(0.3));
        assert_eq!(
            act,
            Some(Act::Set(Which::Tapwm, "touchpad.pointer-speed", value))
        );

        let before = view.scroll.at;
        view.down(3, (x, y), ms(100));
        view.motion(3, (x + 5.0, y + 30.0), ms(110));
        view.motion(3, (x + 80.0, y + 60.0), ms(120));
        assert_eq!(view.scroll.at, before - 30.0);
        assert_eq!(view.up(3, ms(121), &files()), None);
        assert!(view.tick(ms(16)) && view.scroll.at < before - 30.0);
        // The next touch stops it, and does nothing else.
        let place = view.control(index);
        assert_eq!(tap(&mut view, middle(place)), None);
        assert!(!view.tick(ms(16)));

        // Pausing within TRAIL damps the release speed instead of keeping pre-pause velocity.
        let mut paused_view = self::view(Page::Touchpad, (1368.0, 400.0));
        paused_view.wheel((900.0, 200.0), down);
        view.down(4, (x, y), ms(200));
        view.motion(4, (x + 5.0, y + 30.0), ms(210));
        view.motion(4, (x + 5.0, y + 60.0), ms(220));
        assert_eq!(view.up(4, ms(220), &files()), None);
        let fast = view.scroll.momentum.speed;

        paused_view.down(4, (x, y), ms(200));
        paused_view.motion(4, (x + 5.0, y + 30.0), ms(210));
        paused_view.motion(4, (x + 5.0, y + 60.0), ms(220));
        assert_eq!(paused_view.up(4, ms(280), &files()), None);
        let paused = paused_view.scroll.momentum.speed;
        assert!(fast < 0.0, "expected upward scroll speed, got {fast}");
        assert!(
            (paused - fast / 4.0).abs() < 1.0,
            "pause should damp speed to a quarter: paused={paused}, fast={fast}"
        );
    }

    #[test]
    fn a_gesture_gets_an_action_or_a_command() {
        let mut view = view(Page::Gestures, WIDE);
        let slot = Slot::anywhere(3, "swipe", "left");
        let index = row(&view, "Swipe left");
        let at = middle(view.cells[index].place).down();
        tap(&mut view, at);
        let Some(Sheet {
            body: Body::List { options, chosen },
            ..
        }) = &view.sheet
        else {
            panic!("no list");
        };
        assert_eq!(options[chosen.unwrap()].0, "Scroll windows");
        let last = options.len() - 1;
        update(&mut view, WIDE);
        view.wheel((0.0, 0.0), 5000.0);
        let at = middle(view.option_place(last));
        assert_eq!(tap(&mut view, at), None);
        for key in ["gram", " x"] {
            view.key(&Key::Text(key.into()), &files());
        }
        view.key(&Key::Back, &files());
        (0..4).for_each(|_| drop(view.key(&Key::Left, &files())));
        view.key(&Key::Back, &files());
        view.key(&Key::Text("ri".into()), &files());
        let act = view.key(&Key::Enter, &files());
        assert_eq!(act, Some(Act::Gesture(slot, Doing::Run("riram".into()))));
        assert!(view.sheet.is_none());
    }

    /// Choose what has this label in the sheet.
    fn choose(view: &mut View, files: &Files, wanted: &str) -> Option<Act> {
        let Some(Sheet {
            body: Body::List { options, .. },
            ..
        }) = &view.sheet
        else {
            panic!("no list");
        };
        let is_it = |(label, _): &(String, Pick)| label == wanted;
        let index = options.iter().position(is_it).expect(wanted);
        view.pick(index, files)
    }

    /// Tap a button of the pad with a finger.
    fn press(view: &mut View, wanted: &str) {
        update(view, WIDE);
        let Some(Sheet {
            body: Body::Keys(pad),
            ..
        }) = &view.sheet
        else {
            panic!("no pad");
        };
        let index = pad.buttons.iter().position(|b| b.label() == wanted);
        let index = index.expect(wanted);
        let list = view.sheet_places().list;
        let at = view.key_places()[index];
        view.wheel((0.0, 0.0), at.y + at.h - list.y - list.h);
        let at = middle(view.key_places()[index]);
        assert_eq!(tap(view, at), None);
    }

    #[test]
    fn a_shortcut_gets_other_keys() {
        let mut view = view(Page::Shortcuts, WIDE);
        let files = files();
        let index = row(&view, "Undo");
        view.touch_item(index, &files);
        assert_eq!(choose(&mut view, &files, "Terminals: Not available"), None);
        press(&mut view, "Shift");
        let Some(Body::Keys(pad)) = view.sheet.as_ref().map(|sheet| &sheet.body) else {
            panic!("no pad");
        };
        assert_eq!(pad.text(), "Ctrl+Shift+Z");
        let keys = |keys: &str| Choice::Keys(keys.into());
        let act = |choice| Some(Act::SetKeys("Undo".into(), For::Terminals, choice));
        let save = middle(view.sheet_places().save);
        assert_eq!(tap(&mut view, save), act(keys("Ctrl+Shift+Z")));
        assert!(view.sheet.is_none());

        view.touch_item(index, &files);
        choose(&mut view, &files, "Terminals: Not available");
        press(&mut view, "Same as all apps");
        assert_eq!(view.key(&Key::Enter, &files), act(Choice::Same));

        view.touch_item(index, &files);
        let act = choose(&mut view, &files, "Remove from bar");
        assert_eq!(act, Some(Act::RemoveShortcut(2, "Undo".into())));
    }

    #[test]
    fn single_keys_can_be_added_and_sent_by_gestures() {
        let mut view = view(Page::Shortcuts, WIDE);
        let files = files();
        let add = row(&view, "Add shortcut");
        view.touch_item(add, &files);
        let act = choose(&mut view, &files, "Find");
        assert_eq!(act, Some(Act::AddShortcut("Find".into())));
        view.touch_item(add, &files);
        choose(&mut view, &files, CUSTOM_KEYS);
        // Nothing is chosen yet, and then a key that does not exist.
        press(&mut view, "Other key…");
        view.key(&Key::Text("nonsense".into()), &files);
        assert_eq!(view.key(&Key::Enter, &files), None);
        assert!(view.problem.take().is_some());
        press(&mut view, "F5");
        assert_eq!(
            view.key(&Key::Enter, &files),
            Some(Act::AddShortcut("F5".into()))
        );

        let slot = Slot::anywhere(4, "tap", "");
        view.choose_action(slot.clone(), &files);
        choose(&mut view, &files, "Send shortcut…");
        let act = choose(&mut view, &files, "Paste (Ctrl+V)");
        let doing = Doing::Shortcut("Paste".into());
        assert_eq!(act, Some(Act::Gesture(slot.clone(), doing)));
        view.choose_action(slot.clone(), &files);
        choose(&mut view, &files, "Send shortcut…");
        choose(&mut view, &files, CUSTOM_KEYS);
        // A physical keyboard works as well.
        view.key(&Key::Text("x".into()), &files);
        let doing = Doing::Shortcut("X".into());
        assert_eq!(
            view.key(&Key::Enter, &files),
            Some(Act::Gesture(slot, doing))
        );
    }

    #[test]
    fn a_shortcut_moves_past_others() {
        for size in [WIDE, (360.0, 640.0)] {
            let mut view = view(Page::Shortcuts, size);
            let [copy, paste, undo] = ["Copy", "Paste", "Undo"].map(|name| row(&view, name));
            let place =
                |view: &View, index: usize| moved(view.cells[index].place, view.down_by(index));
            let (before, from) = (place(&view, copy), middle(view.handle(copy)));
            let step = place(&view, paste).y - before.y;
            let mut drag = |down: f64| {
                view.down(0, from, ms(0));
                view.motion(0, (from.0, from.1 + down), ms(10));
                let places = [copy, paste, undo].map(|index| place(&view, index).y);
                (places, view.up(0, ms(20), &files()))
            };
            let y = before.y;
            let (places, act) = drag(step + 5.0);
            assert_eq!(places, [y + step + 5.0, y, y + 2.0 * step]);
            assert_eq!(act, Some(Act::MoveShortcut(0, 1)));
            assert_eq!(drag(500.0).1, Some(Act::MoveShortcut(0, 2)));
            assert_eq!(drag(20.0).1, None);
            assert_eq!(drag(-500.0).1, None);
            // A tap on it does nothing.
            assert_eq!(tap(&mut view, from), None);
            assert!(view.sheet.is_none() && view.held_row().is_none());
        }
    }

    #[test]
    fn a_region_follows_a_finger() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = Files::new(dir.path());
        files.add_region().unwrap();
        for size in [WIDE, (912.0, 1368.0), (330.0, 600.0)] {
            let mut view = View::new(Some(Page::Regions));
            update_with(&mut view, size, &files);
            let index = row(&view, "Area");
            let screen = view.control(index);
            let at = |x: f64, y: f64| (screen.x + screen.w * x, screen.y + screen.h * y);
            let mut drag = |from: (f64, f64), to: (f64, f64)| {
                view.down(0, from, ms(0));
                // A finger that starts to move does not make it jump.
                let start = (from.0 - 11.0, from.1);
                view.motion(0, start, ms(10));
                view.motion(0, (start.0 + to.0 - from.0, to.1), ms(20));
                view.up(0, ms(30), &files)
            };
            let corner = Area::CORNER;
            let act = |area| Some(Act::MoveRegion("Region 1".into(), area));
            let moved = Area {
                x: 30.0,
                y: 40.0,
                ..corner
            };
            assert_eq!(drag(at(0.9, 0.1), at(0.4, 0.5)), act(moved));
            let larger = Area {
                x: 50.0,
                width: 50.0,
                height: 60.0,
                ..corner
            };
            assert_eq!(drag(at(0.8, 0.2), at(0.5, 0.6)), act(larger));
            assert_eq!(drag(at(0.3, 0.8), at(0.5, 0.8)), None);
            assert_eq!(view.held_area(index), None);
        }
    }

    #[test]
    fn a_region_gets_a_gesture_and_loses_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = Files::new(dir.path());
        files.add_region().unwrap();
        let mut view = View::new(Some(Page::Regions));
        update_with(&mut view, WIDE, &files);
        let add = row(&view, "Add gesture");
        view.touch_item(add, &files);
        assert!(choose(&mut view, &files, "2-finger tap").is_none());
        let slot = Slot {
            region: Some("Region 1".into()),
            ..Slot::anywhere(2, "tap", "")
        };
        let lock = Doing::Action("lock".into());
        let act = choose(&mut view, &files, "Lock screen");
        assert_eq!(act, Some(Act::Gesture(slot.clone(), lock.clone())));

        files.set_gesture(&slot, &lock).unwrap();
        update_with(&mut view, WIDE, &files);
        let index = row(&view, "2-finger tap");
        view.touch_item(index, &files);
        let act = choose(&mut view, &files, "Remove gesture");
        assert_eq!(act, Some(Act::Gesture(slot, Doing::nothing())));
    }

    #[test]
    fn a_narrow_window_shows_one_thing_at_a_time() {
        let mut view = View::new(None);
        update(&mut view, (683.0, 912.0));
        assert!(view.shows_list() && !view.shows_page());
        let is_it = |line: &Line| matches!(line.entry, Entry::Page(Page::Windows));
        let mut lines = view.shown_lines();
        let (.., place) = lines.find(|(_, line, _)| is_it(line)).unwrap();
        drop(lines);
        let at = middle(place);
        tap(&mut view, at);
        update(&mut view, (683.0, 912.0));
        assert_eq!(view.page, Page::Windows);
        assert!(view.shows_page() && !view.shows_list());
        let at = middle(view.back().unwrap());
        tap(&mut view, at);
        assert!(view.shows_list());
        update(&mut view, WIDE);
        assert!(view.shows_list() && view.shows_page());
    }

    /// Type something, one letter after the other.
    fn enter(view: &mut View, text: &str) {
        for letter in text.chars() {
            view.key(&Key::Text(letter.into()), &files());
        }
    }

    /// The things that were found, and their places.
    fn found(view: &View) -> Vec<(String, Rect)> {
        let lines = view.shown_lines();
        let found = lines.filter_map(|(_, line, place)| match &line.entry {
            Entry::Found(found) => Some((found.title.clone(), place)),
            _ => None,
        });
        found.collect()
    }

    #[test]
    fn a_search_leads_to_a_setting() {
        for size in [WIDE, (683.0, 500.0)] {
            let mut view = View::new(None);
            update(&mut view, size);
            assert_eq!(view.writes(), None);
            let field = middle(view.search_place());
            tap(&mut view, field);
            assert_eq!(view.writes(), Some(view.search_place()));
            enter(&mut view, "pointer sp");
            update(&mut view, size);
            let first = found(&view).remove(0);
            assert_eq!(first.0, "Pointer speed");
            tap(&mut view, middle(first.1));
            update(&mut view, size);
            assert_eq!((view.page, view.writes()), (Page::Touchpad, None));
            assert!(view.shows_page());
            let index = row(&view, "Pointer speed");
            assert_eq!(view.marked, Some(index));
            let mut shown = view.shown();
            assert!(shown.any(|(at, _, place)| {
                at == index && place.y >= HEADER && place.y + place.h <= size.1
            }));
            drop(shown);
            // It stays marked until the next touch, and what was found stays, too.
            update(&mut view, size);
            assert_eq!(view.marked, Some(index));
            if let Some(back) = view.back() {
                tap(&mut view, middle(back));
            }
            assert_eq!(found(&view)[0].0, "Pointer speed");
            tap(&mut view, (size.0 - 5.0, size.1 - 5.0));
            view.key(&Key::Escape, &files());
            update(&mut view, size);
            assert!(found(&view).is_empty());
            assert!(view.query.text.is_empty());
        }
    }

    #[test]
    fn typing_searches_and_enter_opens_the_first() {
        let mut view = view(Page::Bar, WIDE);
        enter(&mut view, " langx");
        assert_eq!(view.query.text(), "langx");
        view.key(&Key::Back, &files());
        update(&mut view, WIDE);
        view.key(&Key::Enter, &files());
        assert_eq!(view.page, Page::Languages);
        let clear = middle(view.clear().unwrap());
        tap(&mut view, clear);
        assert!(view.query.text.is_empty() && view.writes().is_some());
        // The arrows belong to the field while it is open.
        view.key(&Key::Right, &files());
        assert_eq!(view.page, Page::Languages);
        view.key(&Key::Escape, &files());
        view.key(&Key::Right, &files());
        assert_eq!(view.page, Page::Locking);
    }

    #[test]
    fn what_needs_a_missing_program_cannot_be_touched() {
        let about = About {
            missing: vec![Part::Tapboard, Part::Shell],
            ..About::default()
        };
        let files = files();
        let show = |page| {
            let mut view = View::new(Some(page));
            let mut measure = |text: &str, _: Style| text.chars().count() as f64 * 8.0;
            view.update((1368.0, 2000.0), &files, &about, &mut measure);
            view
        };
        let mut view = show(Page::Typing);
        assert_eq!(view.cells[0].control.w, view.control(0).w);
        let button = middle(view.control(0));
        assert_eq!(tap(&mut view, button), Some(Act::OpenGuide));
        let rows = (0..view.cells.len()).filter(|index| view.cells[*index].off.is_some());
        let rows: Vec<usize> = rows.collect();
        assert!(!rows.is_empty());
        for index in rows {
            // The page says it once.
            assert!(!view.cells[index].says_why());
            let at = middle(view.control(index));
            assert_eq!(tap(&mut view, at), None);
        }

        let mut view = show(Page::Locking);
        let at = middle(view.cells[row(&view, "Lock screen program")].place).down();
        tap(&mut view, at);
        let Some(Sheet {
            body: Body::List { options, .. },
            ..
        }) = &view.sheet
        else {
            panic!("no list");
        };
        let is_it = |(label, _): &(String, Pick)| label == "tap-lock (requires tap-shell)";
        let index = options.iter().position(is_it).unwrap();
        let at = middle(view.option_place(index));
        assert_eq!(tap(&mut view, at), None);
        assert!(view.sheet.is_some());
    }

    #[test]
    fn a_word_can_be_deleted() {
        let mut text: Vec<char> = "one two  ".chars().collect();
        let mut cursor = text.len();
        edit(&mut text, &mut cursor, &Key::BackWord);
        assert_eq!(text.iter().collect::<String>(), "one ");
        edit(&mut text, &mut cursor, &Key::BackWord);
        edit(&mut text, &mut cursor, &Key::BackWord);
        assert!(text.is_empty() && cursor == 0);
    }

    #[test]
    fn pictures_folder_row_opens_picker() {
        let mut view = view(Page::Wallpaper, WIDE);
        let at = middle(view.cells[row(&view, "Pictures folder")].place).down();
        assert_eq!(tap(&mut view, at), Some(Act::OpenFolder(None)));
        assert!(view.sheet.is_none());
    }

    #[test]
    fn key_bindings_can_be_edited_and_added() {
        let files = files();
        let mut view = view(Page::Keys, WIDE);

        // Toggle when-locked on a default binding.
        let index = row(&view, "Super+Q");
        view.touch_item(index, &files);
        let act = choose(&mut view, &files, "Works on lock screen: Off");
        assert_eq!(
            act,
            Some(Act::SetKeyBinding(KeyBinding {
                keys: "Super+Q".into(),
                doing: Doing::Action("close-window".into()),
                when_locked: Some(true),
            }))
        );

        // Rebind an existing key using a hardware key button on the pad.
        view.touch_item(index, &files);
        assert_eq!(choose(&mut view, &files, "Change keys…"), None);
        press(&mut view, "Power");
        assert_eq!(
            view.key(&Key::Enter, &files),
            Some(Act::RebindKey("Super+Q".into(), "Super+Power".into()))
        );

        // Add a brand-new binding: pick keys first, then action.
        let add = row(&view, "Add shortcut");
        view.touch_item(add, &files);
        press(&mut view, "Super");
        press(&mut view, "X");
        assert_eq!(view.key(&Key::Enter, &files), None);
        let act = choose(&mut view, &files, "Sleep");
        assert_eq!(
            act,
            Some(Act::SetKeyBinding(KeyBinding {
                keys: "Super+X".into(),
                doing: Doing::Action("sleep".into()),
                when_locked: None,
            }))
        );
    }

    trait Down {
        fn down(self) -> Self;
    }

    impl Down for (f64, f64) {
        /// From the page to the window.
        fn down(self) -> Self {
            (self.0, self.1 + HEADER)
        }
    }
}
