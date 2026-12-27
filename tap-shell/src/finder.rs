//! Finds apps and windows: what is in the list, where it goes, and what fingers and keys do
//! with it. Home shows this for a search, and so does the search over the windows.
//!
//! This is plain arithmetic, so it can be tested on its own. All lengths are in logical
//! pixels.

use std::{rc::Rc, time::Duration};

use tapdraw::App;

use crate::{bands::Row, clock::Now, home::Pin, map::Rect};

/// The list is no wider than this.
const WIDEST: f64 = 960.0;
/// Space at the sides of the screen, and below.
const SIDE: f64 = 24.0;
/// Around everything, on the card that it is on.
const PAD: f64 = 14.0;
const GAP: f64 = 8.0;
/// A name needs about this much.
const LEAST_CELL: f64 = 164.0;
/// So many rows show if there is room for them.
const MOST_ROWS: f64 = 5.0;
/// At the right end of the field, to start over.
const CLEAR: f64 = 60.0;
/// Before a finger does something else than a tap.
const SLOP: f64 = 10.0;
/// The speed at the end is measured over this many milliseconds.
const TRAIL: f64 = 80.0;
/// How soon the list comes to rest: the part of its speed that it loses in a second.
const FRICTION: f64 = 3.0;
const SLOW: f64 = 12.0;

/// Heights for fingers, or for the mouse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    pub cell: f64,
    pub field: f64,
    pub clock: f64,
    pub icon: f64,
}

const TOUCH: Sizes = Sizes {
    cell: 64.0,
    field: 60.0,
    clock: 108.0,
    icon: 34.0,
};
const MOUSE: Sizes = Sizes {
    cell: 52.0,
    field: 52.0,
    clock: 96.0,
    icon: 28.0,
};

/// A window to go to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Open {
    pub id: u32,
    pub app_id: String,
    pub title: String,
}

/// Something in the list, by its place in `Finder::apps` or `Finder::windows`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    App(usize),
    Window(usize),
}

/// Something to touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    Found(Found),
    Field,
    Clear,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Redraw,
    Start(usize),
    Window(u32),
    /// Two apps, side by side.
    Pair([usize; 2]),
    /// Something else is pinned now.
    Pins(Vec<Pin>),
    /// Look for an app by its name.
    Search,
    /// The field was touched, so there has to be something to type with.
    Type,
    StopTyping,
    /// The windows go along with a finger, by this much.
    Grab,
    Drag(f64),
    /// Let go, at this speed in pixels per second.
    Fling(f64),
    Close,
}

/// What a key does here.
#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Text(String),
    Back,
    /// The whole word before.
    BackWord,
    Enter,
    Escape,
    Left,
    Right,
    Up,
    Down,
}

/// Where everything goes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Places {
    /// Everything that can be seen of it.
    pub card: Rect,
    pub clock: Option<Rect>,
    /// What shows of the list. The rest is cut off.
    pub list: Rect,
    /// Those that show at least in part.
    pub found: Vec<(Found, Rect)>,
    pub field: Rect,
    pub clear: Rect,
    /// The height of the whole list.
    whole: f64,
    columns: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    Tap(Option<Thing>),
    /// The list goes along, from where it was.
    Scroll(f64),
    /// The windows do.
    Strip,
}

#[derive(Debug, Clone)]
struct Finger {
    id: i32,
    start: (f64, f64),
    grab: Grab,
    /// Recent places with their times.
    trail: Vec<(f64, (f64, f64))>,
}

#[derive(Debug, Default)]
pub struct Finder {
    pub apps: Rc<Vec<App>>,
    /// What was started before, the last one first.
    recent: Vec<String>,
    windows: Vec<Open>,
    /// Changes along with these.
    version: u64,
    pub now: Option<Now>,
    /// It is over the windows, instead of on Home.
    pub is_over: bool,
    /// Sizes for the mouse.
    pub is_dense: bool,
    /// How much room there is.
    room: (f64, f64),
    pub text: String,
    /// What an input method has not decided on yet.
    pub draft: String,
    found: Vec<Found>,
    /// What Enter opens.
    pub chosen: Option<usize>,
    scroll: f64,
    speed: f64,
    finger: Option<Finger>,
    pub pointed: Option<Thing>,
    /// Keys go here.
    pub has_focus: bool,
    /// There is a real keyboard.
    pub has_keyboard: bool,
    /// The field was touched, or something was typed.
    is_used: bool,
}

/// Lower case, and without the accents that people leave out when they search.
pub fn plain(text: &str) -> String {
    let bare = |letter: char| match letter {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        letter => letter,
    };
    text.to_lowercase().chars().map(bare).collect()
}

/// How well `text` fits what was typed, where less is better.
fn misfit(text: &str, typed: &str) -> Option<usize> {
    let starts_word = || {
        let mut words = text.split(|letter: char| !letter.is_alphanumeric());
        words.any(|word| word.starts_with(typed))
    };
    if text.starts_with(typed) {
        Some(0)
    } else if starts_word() {
        Some(1)
    } else {
        text.contains(typed).then_some(2)
    }
}

/// The same for something with a name and other words. All that was typed has to fit.
fn misfits(name: &str, others: &str, typed: &str) -> Option<usize> {
    let (name, others) = (plain(name), plain(others));
    // The whole name is best, even with spaces in it.
    if let Some(whole) = misfit(&name, typed) {
        return Some(whole);
    }
    typed.split_whitespace().try_fold(0, |sum, word| {
        let fits = misfit(&name, word).map(|misfit| misfit + 1);
        // In the middle of a keyword it is not what anyone looks for.
        let other = || misfit(&others, word).filter(|misfit| *misfit < 2);
        Some(sum + fits.or_else(|| other().map(|misfit| misfit + 5))?)
    })
}

impl Finder {
    pub fn new(apps: Rc<Vec<App>>, recent: Vec<String>, is_over: bool) -> Self {
        let mut finder = Self {
            apps,
            recent,
            is_over,
            ..Self::default()
        };
        finder.find();
        finder
    }

    /// Something was started, so forget what was typed.
    pub fn start_over(&mut self, recent: Vec<String>) {
        self.recent = recent;
        self.text.clear();
        self.draft.clear();
        self.is_used = false;
        self.find();
    }

    /// Say where keys go. Returns whether that changes anything.
    pub fn set_focus(&mut self, has_focus: bool, has_keyboard: bool) -> bool {
        let is_new = (self.has_focus, self.has_keyboard) != (has_focus, has_keyboard);
        (self.has_focus, self.has_keyboard) = (has_focus, has_keyboard);
        self.is_used &= has_focus;
        is_new
    }

    /// Whether the field shows where the next letter goes. Without a keyboard, that is only
    /// after a touch, which brings one.
    pub fn has_caret(&self) -> bool {
        self.is_active() || (self.has_focus && self.has_keyboard) || !self.text.is_empty()
    }

    /// Whether the field stands out.
    pub fn is_active(&self) -> bool {
        self.has_focus && (self.is_used || self.is_over)
    }

    /// Whether there is a cross. On Home it also leads back from the search.
    pub fn can_clear(&self) -> bool {
        !self.text.is_empty() || !self.is_over
    }

    /// Whether the field is under the mouse or a finger.
    pub fn is_field_lit(&self) -> bool {
        let field = Some(Thing::Field);
        let touched = self.finger.as_ref().map(|finger| finger.grab);
        self.pointed == field || touched == Some(Grab::Tap(field))
    }

    /// Returns whether that changes anything.
    pub fn set_windows(&mut self, windows: Vec<Open>) -> bool {
        let is_new = windows != self.windows;
        if is_new {
            self.windows = windows;
            self.version += 1;
            self.find();
        }
        is_new
    }

    pub fn windows(&self) -> &[Open] {
        &self.windows
    }

    pub fn set_room(&mut self, room: (f64, f64)) -> bool {
        let is_new = room != self.room;
        let columns = self.columns();
        self.room = room;
        if columns != self.columns() && self.text.is_empty() {
            // There is another number of them in the first row.
            self.find();
        }
        is_new
    }

    /// Look for what was typed.
    fn find(&mut self) {
        let typed = plain(self.text.trim());
        let apps = self.apps.iter().enumerate();
        self.scroll = 0.0;
        self.speed = 0.0;
        if typed.is_empty() {
            // What was started last, and then everything.
            let known = |id: &String| self.apps.iter().position(|app| app.id == *id);
            let recent = self.recent.iter().filter_map(known);
            let recent: Vec<usize> = recent.take(self.columns()).collect();
            let rest = apps.map(|(index, _)| index);
            let rest = rest.filter(|index| !recent.contains(index));
            self.found = recent.iter().copied().chain(rest).map(Found::App).collect();
            self.chosen = None;
            return;
        }
        let age = |app: &App| {
            let place = self.recent.iter().position(|id| *id == app.id);
            place.unwrap_or(usize::MAX)
        };
        // A window comes before an app that fits as well.
        let mut found: Vec<_> = apps
            .filter_map(|(index, app)| {
                let fit = misfits(&app.name, &app.words, &typed)?;
                Some((fit, 1, age(app), Found::App(index)))
            })
            .collect();
        let windows = self.windows.iter().enumerate();
        found.extend(windows.filter_map(|(index, window)| {
            let app = self.apps.iter().find(|app| app.id == window.app_id);
            let app = app.map_or(&window.app_id, |app| &app.name);
            let fit = misfits(app, "", &typed).or_else(|| misfits(&window.title, "", &typed));
            Some((fit?, 0, 0, Found::Window(index)))
        }));
        found.sort_by_key(|(fit, kind, age, _)| (*fit, *kind, *age));
        self.found = found.into_iter().map(|(.., found)| found).collect();
        self.chosen = (!self.found.is_empty()).then_some(0);
    }

    // ---- Where everything goes ----

    pub fn sizes(&self) -> Sizes {
        if self.is_dense {
            MOUSE
        } else {
            TOUCH
        }
    }

    pub fn width(&self) -> f64 {
        (self.room.0 - 2.0 * SIDE).clamp(200.0, WIDEST)
    }

    fn columns(&self) -> usize {
        let count = (self.width() - 2.0 * PAD + GAP) / (LEAST_CELL + GAP);
        (count.floor() as usize).clamp(1, 5)
    }

    fn has_clock(&self) -> bool {
        let sizes = self.sizes();
        let least = sizes.clock + sizes.field + 2.0 * (sizes.cell + GAP) + 2.0 * PAD + SIDE;
        !self.is_over && self.room.1 >= least
    }

    /// The height of what shows of the list, at most.
    fn list_room(&self) -> f64 {
        let sizes = self.sizes();
        let clock = if self.has_clock() { sizes.clock } else { 0.0 };
        let room = self.room.1 - clock - sizes.field - 2.0 * PAD - SIDE - 2.0 * GAP;
        // In whole pixels, because it is a surface of its own.
        room.min(MOST_ROWS * (sizes.cell + GAP)).max(0.0).floor()
    }

    /// It stays the same whatever is found.
    pub fn height(&self) -> f64 {
        let sizes = self.sizes();
        let clock = if self.has_clock() { sizes.clock } else { 0.0 };
        (clock + self.list_room() + sizes.field + 2.0 * PAD).max(1.0)
    }

    pub fn places(&self) -> Places {
        let sizes = self.sizes();
        let (width, height) = (self.width(), self.height());
        let columns = self.columns();
        let step = sizes.cell + GAP;
        let whole = self.found.len().div_ceil(columns) as f64 * step;
        let shown = whole.min(self.list_room());
        let field = Rect {
            x: PAD,
            y: height - PAD - sizes.field,
            w: width - 2.0 * PAD,
            h: sizes.field,
        };
        // Right above the field, where it is not far for a finger.
        let list = Rect {
            y: field.y - shown,
            h: shown,
            ..field
        };
        let scroll = self.scroll.min(whole - shown);
        let place = |index: usize| {
            let cell = self.cell(index, list.w);
            Rect {
                x: list.x + cell.x,
                y: list.y - scroll + cell.y,
                ..cell
            }
        };
        let found = self.found.iter().enumerate();
        let found = found.map(|(index, found)| (*found, place(index)));
        let shows = |place: &Rect| place.y + place.h > list.y && place.y < list.y + list.h;
        let clock = self.has_clock().then_some(Rect {
            y: list.y - sizes.clock,
            h: sizes.clock,
            ..field
        });
        let top = clock.unwrap_or(list).y - PAD;
        Places {
            card: Rect {
                x: 0.0,
                y: top,
                w: width,
                h: height - top,
            },
            clock,
            list,
            found: found.filter(|(_, place)| shows(place)).collect(),
            field,
            clear: Rect {
                x: field.right() - CLEAR,
                w: CLEAR,
                ..field
            },
            whole,
            columns,
        }
    }

    /// Where something goes on a list of this width, from where that begins.
    fn cell(&self, index: usize, width: f64) -> Rect {
        let (columns, height) = (self.columns(), self.sizes().cell);
        let w = (width - (columns as f64 - 1.0) * GAP) / columns as f64;
        Rect {
            x: (index % columns) as f64 * (w + GAP),
            y: (index / columns) as f64 * (height + GAP),
            w,
            h: height,
        }
    }

    /// Everything on the list.
    pub fn rows(&self, places: &Places) -> Vec<Row<Found>> {
        let found = self.found.iter().enumerate();
        let rows = found.map(|(index, found)| Row {
            what: *found,
            place: self.cell(index, places.list.w),
            is_lit: self.is_lit(*found),
        });
        rows.collect()
    }

    pub fn is_touched(&self) -> bool {
        self.finger.is_some()
    }

    /// How far the list has moved.
    pub fn scroll(&self) -> f64 {
        self.scroll.min(self.most())
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// Whether the list moves or is about to.
    pub fn moves(&self) -> bool {
        let grab = self.finger.as_ref().map(|finger| finger.grab);
        self.is_coasting() || matches!(grab, Some(Grab::Scroll(_)))
    }

    fn thing_at(&self, pos: (f64, f64)) -> Option<Thing> {
        let places = self.places();
        if places.clear.contains(pos) && self.can_clear() {
            return Some(Thing::Clear);
        }
        if places.field.contains(pos) {
            return Some(Thing::Field);
        }
        let on_list = places.list.contains(pos);
        let mut found = places.found.iter().filter(|_| on_list);
        let (found, _) = found.find(|(_, place)| place.contains(pos))?;
        Some(Thing::Found(*found))
    }

    /// What stands out.
    pub fn is_lit(&self, found: Found) -> bool {
        let thing = Some(Thing::Found(found));
        let chosen = self.chosen.and_then(|chosen| self.found.get(chosen));
        let touched = self.finger.as_ref().map(|finger| finger.grab);
        chosen == Some(&found) || self.pointed == thing || touched == Some(Grab::Tap(thing))
    }

    // ---- Fingers and the mouse ----

    pub fn down(&mut self, id: i32, pos: (f64, f64), at: f64) -> Vec<Act> {
        if self.finger.is_some() {
            return Vec::new();
        }
        // A finger on a list that still moves only stops it.
        let was_still = std::mem::take(&mut self.speed) == 0.0;
        let thing = self.thing_at(pos).filter(|_| was_still);
        self.finger = Some(Finger {
            id,
            start: pos,
            grab: Grab::Tap(thing),
            trail: vec![(at, pos)],
        });
        vec![Act::Redraw]
    }

    pub fn motion(&mut self, id: i32, pos: (f64, f64), at: f64) -> Vec<Act> {
        let most = self.most();
        let Some(finger) = self.finger.as_mut().filter(|finger| finger.id == id) else {
            return Vec::new();
        };
        finger.trail.retain(|(time, _)| at - time <= TRAIL);
        finger.trail.push((at, pos));
        let (x, y) = (pos.0 - finger.start.0, pos.1 - finger.start.1);
        let mut acts = Vec::new();
        if matches!(finger.grab, Grab::Tap(_)) && x.hypot(y) > SLOP {
            finger.start = pos;
            if x.abs() <= y.abs() {
                finger.grab = Grab::Scroll(self.scroll);
            } else if self.is_over {
                finger.grab = Grab::Tap(None);
            } else {
                finger.grab = Grab::Strip;
                acts.push(Act::Grab);
            }
            acts.push(Act::Redraw);
        }
        match finger.grab {
            Grab::Scroll(from) => {
                self.scroll = (from + finger.start.1 - pos.1).clamp(0.0, most);
                acts.push(Act::Redraw);
            }
            Grab::Strip => acts.push(Act::Drag(pos.0 - finger.start.0)),
            Grab::Tap(_) => {}
        }
        acts
    }

    pub fn up(&mut self, id: i32, at: f64) -> Vec<Act> {
        let Some(mut finger) = self.finger.take_if(|finger| finger.id == id) else {
            return Vec::new();
        };
        finger.trail.retain(|(time, _)| at - time <= TRAIL);
        let speed = match (finger.trail.first(), finger.trail.last()) {
            (Some((then, from)), Some((_, to))) if at > *then => {
                let seconds = (at - then) / 1000.0;
                ((to.0 - from.0) / seconds, (to.1 - from.1) / seconds)
            }
            _ => (0.0, 0.0),
        };
        let mut acts = vec![Act::Redraw];
        match finger.grab {
            Grab::Scroll(_) => self.speed = -speed.1,
            Grab::Strip => acts.push(Act::Fling(speed.0)),
            Grab::Tap(Some(Thing::Found(found))) => acts.push(self.open(found)),
            Grab::Tap(Some(Thing::Field)) => {
                self.is_used = true;
                acts.push(Act::Type);
            }
            Grab::Tap(Some(Thing::Clear)) if self.text.is_empty() => acts.push(Act::Close),
            Grab::Tap(Some(Thing::Clear)) => {
                self.text.clear();
                self.find();
            }
            Grab::Tap(None) => {
                let is_beside = !self.places().card.contains(finger.start);
                acts.extend((self.is_over && is_beside).then_some(Act::Close));
            }
        }
        acts
    }

    pub fn cancel(&mut self) -> Vec<Act> {
        match self.finger.take().map(|finger| finger.grab) {
            Some(Grab::Strip) => vec![Act::Fling(0.0)],
            _ => vec![Act::Redraw],
        }
    }

    pub fn point(&mut self, pos: Option<(f64, f64)>) -> Vec<Act> {
        let pointed = pos.and_then(|pos| self.thing_at(pos));
        let is_new = std::mem::replace(&mut self.pointed, pointed) != pointed;
        is_new.then_some(Act::Redraw).into_iter().collect()
    }

    pub fn wheel(&mut self, way: f64) -> Vec<Act> {
        self.scroll = (self.scroll + 4.0 * way).clamp(0.0, self.most());
        vec![Act::Redraw]
    }

    /// How far the list can go.
    fn most(&self) -> f64 {
        let places = self.places();
        (places.whole - places.list.h).max(0.0)
    }

    /// Whether the list goes on by itself.
    pub fn is_coasting(&self) -> bool {
        self.speed != 0.0
    }

    pub fn coast(&mut self, passed: Duration) {
        let passed = passed.as_secs_f64().min(0.04);
        let wanted = self.scroll + self.speed * passed;
        self.scroll = wanted.clamp(0.0, self.most());
        self.speed *= (-FRICTION * passed).exp();
        if self.scroll != wanted || self.speed.abs() < SLOW {
            self.speed = 0.0;
        }
    }

    fn open(&self, found: Found) -> Act {
        match found {
            Found::App(app) => Act::Start(app),
            Found::Window(window) => Act::Window(self.windows[window].id),
        }
    }

    // ---- Keys ----

    pub fn key(&mut self, key: Key) -> Vec<Act> {
        self.is_used |= matches!(key, Key::Text(_));
        match key {
            Key::Text(text) => self.text.push_str(&text),
            Key::Back => {
                self.text.pop();
            }
            Key::BackWord => {
                let end = self.text.trim_end().rfind(char::is_whitespace);
                self.text.truncate(end.map_or(0, |end| end + 1));
            }
            Key::Escape if self.text.is_empty() => return vec![Act::Close],
            Key::Escape => self.text.clear(),
            Key::Enter => {
                let chosen = self.chosen.and_then(|chosen| self.found.get(chosen));
                return chosen.map(|found| self.open(*found)).into_iter().collect();
            }
            Key::Left => return self.choose(-1),
            Key::Right => return self.choose(1),
            Key::Up => return self.choose(-(self.columns() as isize)),
            Key::Down => return self.choose(self.columns() as isize),
        }
        self.find();
        vec![Act::Redraw]
    }

    fn choose(&mut self, way: isize) -> Vec<Act> {
        let last = self.found.len().wrapping_sub(1);
        let to = match self.chosen {
            _ if self.found.is_empty() => return Vec::new(),
            None => 0,
            Some(chosen) => chosen.checked_add_signed(way).unwrap_or(chosen),
        };
        let to = if to > last {
            self.chosen.unwrap_or(last)
        } else {
            to
        };
        self.chosen = Some(to);
        // Keep it in view.
        let places = self.places();
        let step = self.sizes().cell + GAP;
        let top = (to / places.columns) as f64 * step;
        let least = top + step - places.list.h;
        self.scroll = self.scroll.min(top).max(least).clamp(0.0, self.most());
        vec![Act::Redraw]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finder(names: &[&str]) -> Finder {
        let app = |name: &&str| App {
            id: name.to_lowercase(),
            name: name.to_string(),
            ..App::default()
        };
        let mut finder = Finder::new(Rc::new(names.iter().map(app).collect()), Vec::new(), false);
        finder.set_room((1368.0, 868.0));
        finder
    }

    fn names(finder: &Finder) -> Vec<String> {
        let name = |found: &Found| match *found {
            Found::App(app) => finder.apps[app].name.clone(),
            Found::Window(window) => format!("[{}]", finder.windows[window].title),
        };
        finder.found.iter().map(name).collect()
    }

    fn typed(finder: &mut Finder, text: &str) -> Vec<String> {
        finder.text.clear();
        finder.key(Key::Text(text.into()));
        names(finder)
    }

    #[test]
    fn the_best_match_comes_first() {
        let mut finder = finder(&["Calculator", "Files", "Firefox", "Profile", "Text Editor"]);
        assert_eq!(names(&finder).len(), 5);
        assert_eq!(finder.key(Key::Enter), []);
        assert_eq!(typed(&mut finder, "fi"), ["Files", "Firefox", "Profile"]);
        assert_eq!(finder.key(Key::Enter), [Act::Start(1)]);
        assert_eq!(typed(&mut finder, " edi "), ["Text Editor"]);
        assert_eq!(typed(&mut finder, "tor te"), ["Text Editor"]);
        assert_eq!(typed(&mut finder, "xyz"), Vec::<String>::new());
        assert_eq!(finder.key(Key::Enter), []);
        // What was used last wins among those that fit as well.
        finder.recent = vec!["firefox".into()];
        assert_eq!(typed(&mut finder, "FÍ")[..2], ["Firefox", "Files"]);
        finder.key(Key::Escape);
        assert_eq!(names(&finder)[..2], ["Firefox", "Calculator"]);
        assert_eq!(finder.key(Key::Escape), [Act::Close]);
    }

    #[test]
    fn windows_and_keywords_are_found_as_well() {
        let mut finder = finder(&["Firefox", "Maps"]);
        let mut apps = (*finder.apps).clone();
        apps[1].words = "Navigation;Route;".into();
        finder.apps = Rc::new(apps);
        finder.set_windows(vec![Open {
            id: 7,
            app_id: "firefox".into(),
            title: "Route to work".into(),
        }]);
        assert_eq!(typed(&mut finder, "fire"), ["[Route to work]", "Firefox"]);
        assert_eq!(finder.key(Key::Enter), [Act::Window(7)]);
        assert_eq!(typed(&mut finder, "route"), ["[Route to work]", "Maps"]);
        assert_eq!(typed(&mut finder, "avig"), Vec::<String>::new());
    }

    #[test]
    fn keys_edit_the_text_and_move_through_the_list() {
        let many: Vec<String> = (10..60).map(|number| format!("App {number}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let mut finder = finder(&many);
        finder.key(Key::Text("one two".into()));
        finder.key(Key::Back);
        assert_eq!(finder.text, "one tw");
        finder.key(Key::BackWord);
        assert_eq!(finder.text, "one ");
        finder.key(Key::BackWord);
        assert_eq!(finder.text, "");
        assert_eq!(finder.chosen, None);
        for _ in 0..8 {
            finder.key(Key::Down);
        }
        assert_eq!(finder.chosen, Some(35));
        let shows = |finder: &Finder, app| {
            let places = finder.places();
            let mut found = places.found.iter();
            found.any(|(found, place)| {
                *found == Found::App(app)
                    && place.y >= places.list.y
                    && place.y + place.h <= places.field.y
            })
        };
        assert!(shows(&finder, 35) && !shows(&finder, 0));
        finder.key(Key::Left);
        finder.key(Key::Up);
        assert_eq!(finder.key(Key::Enter), [Act::Start(29)]);
        for _ in 0..8 {
            finder.key(Key::Up);
        }
        assert_eq!(finder.chosen, Some(4));
        assert!(shows(&finder, 0));
    }

    #[test]
    fn fingers_open_scroll_and_move_the_windows() {
        let many: Vec<String> = (10..60).map(|number| format!("App {number}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let mut finder = finder(&many);
        let places = finder.places();
        assert!(places.clock.is_some());
        assert_eq!(places.field.w, WIDEST - 2.0 * PAD);
        let (_, second) = places.found[1];
        let at = (second.x + 5.0, second.y + 5.0);
        finder.down(0, at, 0.0);
        assert!(finder.is_lit(Found::App(1)));
        assert_eq!(finder.up(0, 50.0), [Act::Redraw, Act::Start(1)]);
        let field = (places.field.x + 50.0, places.field.y + 9.0);
        finder.down(0, field, 0.0);
        assert!(finder.is_field_lit());
        assert_eq!(finder.up(0, 50.0), [Act::Redraw, Act::Type]);

        // Up and down for the list, which goes on for a moment.
        finder.down(0, at, 0.0);
        finder.motion(0, (at.0, at.1 - 11.0), 10.0);
        finder.motion(0, (at.0, at.1 - 51.0), 40.0);
        assert_eq!(finder.scroll, 40.0);
        assert_eq!(finder.up(0, 40.0), [Act::Redraw]);
        let mut frames = 0;
        while finder.is_coasting() {
            finder.coast(Duration::from_millis(16));
            frames += 1;
        }
        assert!((20..400).contains(&frames), "{frames}");
        assert!(finder.scroll > 100.0 && finder.scroll <= finder.most());

        // To the side for the windows.
        finder.down(0, at, 0.0);
        let acts = finder.motion(0, (at.0 + 20.0, at.1), 10.0);
        assert_eq!(acts, [Act::Grab, Act::Redraw, Act::Drag(0.0)]);
        assert_eq!(
            finder.motion(0, (at.0 + 50.0, at.1), 20.0),
            [Act::Drag(30.0)]
        );
        let acts = finder.up(0, 20.0);
        assert!(matches!(acts[..], [_, Act::Fling(speed)] if speed > 1000.0));
    }

    #[test]
    fn the_field_shows_that_it_was_clicked() {
        let mut finder = finder(&["One", "Two"]);
        let place = finder.places().field;
        let click = |finder: &mut Finder| {
            finder.down(0, (place.x + 50.0, place.y + 9.0), 0.0);
            finder.up(0, 50.0);
        };
        assert!(!finder.has_caret());
        // Keys go there from the start, but only a real keyboard has any.
        finder.set_focus(true, false);
        assert!(!finder.has_caret() && !finder.is_active());
        finder.set_focus(true, true);
        assert!(finder.has_caret() && !finder.is_active());
        click(&mut finder);
        assert!(finder.has_caret() && finder.is_active());
        finder.set_focus(false, true);
        assert!(!finder.has_caret() && !finder.is_active());
        finder.set_focus(true, false);
        click(&mut finder);
        assert!(finder.has_caret() && finder.is_active());
        finder.start_over(Vec::new());
        assert!(!finder.is_active());
    }

    #[test]
    fn it_gets_smaller_with_the_room() {
        let mut finder = finder(&["One", "Two"]);
        // Beside the on-screen keyboard.
        finder.set_room((1368.0, 330.0));
        assert!(finder.height() <= 330.0 && finder.places().clock.is_none());
        finder.set_room((300.0, 60.0));
        let places = finder.places();
        assert_eq!((places.columns, places.found.len()), (1, 0));
        // Over the windows, it has no clock and closes with a tap beside it.
        finder.is_over = true;
        finder.set_room((1368.0, 868.0));
        assert_eq!(finder.places().clock, None);
        finder.down(0, (400.0, 5.0), 0.0);
        assert_eq!(finder.up(0, 50.0), [Act::Redraw, Act::Close]);
    }
}
