//! Where everything goes, and what fingers, the mouse and keys do there.
//!
//! This is plain arithmetic, so it can be tested on its own. All lengths are in logical pixels.

mod input;
mod layout;
mod scroll;
mod sheet;
#[cfg(test)]
mod tests;

pub use layout::settings_of;
pub use scroll::Scroll;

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
pub(super) const BOTH: f64 = 760.0;
pub(super) const LIST: f64 = 290.0;
pub(super) const LIST_SIDE: f64 = 12.0;
pub(super) const LIST_ROW: f64 = 46.0;
pub(super) const LIST_HEADING: f64 = 36.0;
/// Over a heading in the list.
pub(super) const LIST_GAP: f64 = 10.0;
/// Left and right of the text of something that was found.
pub const FOUND_PAD: (f64, f64) = (52.0, 12.0);
pub const FOUND_LINE: f64 = 20.0;
pub(super) const SEARCH: f64 = 48.0;
/// What stays at the top.
pub const HEADER: f64 = 72.0;
/// The same for the list, where the field for the search is below that.
pub const LIST_TOP: f64 = HEADER + SEARCH + 10.0;
/// A page is no wider than this.
pub(super) const WIDEST: f64 = 760.0;
pub(super) const SIDE: f64 = 20.0;
/// Between rows that belong together.
pub(super) const GAP: f64 = 3.0;
/// Inside of a row, at its sides and above and below.
pub const PAD: (f64, f64) = (20.0, 14.0);
pub(super) const ROW: f64 = 64.0;
pub const TITLE_LINE: f64 = 22.0;
pub const NOTE_LINE: f64 = 18.0;
pub(super) const SWITCH: (f64, f64) = (52.0, 32.0);
pub(super) const CHOICE: f64 = 44.0;
pub(super) const SLIDER: f64 = 44.0;
pub(super) const BUTTON: f64 = 44.0;
/// The picture of the screen that a region is on is no larger than this.
pub(super) const SCREEN: (f64, f64) = (440.0, 300.0);
/// So far from a side of a region, a finger still holds that.
pub(super) const REACH: f64 = 20.0;
/// A picture is about this wide.
pub(super) const PICTURE: f64 = 200.0;
pub(super) const PICTURE_GAP: f64 = 10.0;

pub(super) const SHEET: f64 = 520.0;
pub const SHEET_TITLE: f64 = 68.0;
pub(super) const SHEET_ROW: f64 = 54.0;
pub const SHEET_END: f64 = 72.0;
pub(super) const FIELD: f64 = 54.0;
/// The line with the keys that are chosen, and what is beside the pad.
pub const CHOSEN: f64 = 44.0;
pub(super) const PAD_SIDE: f64 = 8.0;
/// Around the arrow that sets something back, and the cross that closes the window.
pub(super) const REVERT: f64 = 40.0;
/// Before the reason why something does nothing.
pub const OFF_SIGN: f64 = 20.0;
pub const CLOSE: f64 = 44.0;
/// What moves a row in its list, at its left.
pub(super) const HANDLE: f64 = 44.0;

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
pub(super) enum Pane {
    List,
    Page,
    Sheet,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Grab {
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
pub(super) struct Finger {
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

pub(super) fn moved(place: Rect, down: f64) -> Rect {
    Rect {
        y: place.y + down,
        ..place
    }
}

/// The list while nothing is searched for.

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
    pub(super) fn down_by(&self, index: usize) -> f64 {
        HEADER - self.scroll.at + self.makes_room(index).unwrap_or(0.0)
    }

    /// How far a row is from its place because a finger moves one of its list.
    pub(super) fn makes_room(&self, index: usize) -> Option<f64> {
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
    pub(super) fn area_part(&self, index: usize, at: (f64, f64)) -> Option<regions::Part> {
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
}
