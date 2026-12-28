//! Shortcuts that the bar and gestures send, and choosing keys for them.

use tapdraw::{Keys, Modifier};
use tapui::rect::Rect;
use toml_edit::{value, InlineTable, Item, Table, TableLike};

use crate::{bindings::HARDWARE_KEYS, gestures::Slot};

/// One with a name.
#[derive(Debug, Clone, PartialEq)]
pub struct Shortcut {
    pub name: String,
    pub keys: String,
    /// Empty if terminals have no such shortcut, and `None` if it is the same as elsewhere.
    pub terminal: Option<String>,
    /// The same for single apps, by app ID.
    pub apps: Vec<(String, String)>,
}

/// Which apps some keys are for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum For {
    All,
    Terminals,
    App(String),
}

/// What to use for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Keys(String),
    /// They have no such shortcut.
    Nothing,
    /// The same as for all apps.
    Same,
}

/// As the program writes it, or as it is if it makes no sense.
pub fn tidy(keys: &str) -> String {
    let read = keys.parse::<Keys>();
    read.map_or(keys.into(), |keys| keys.to_string())
}

pub fn is_valid(keys: &str) -> bool {
    keys.parse::<Keys>().is_ok()
}

/// What to call keys that may be missing.
pub fn label(keys: &str) -> String {
    match keys {
        "" => "Not available".into(),
        keys => tidy(keys),
    }
}

impl Shortcut {
    pub fn read(table: &dyn TableLike) -> Option<Self> {
        let text = |name: &str| Some(table.get(name)?.as_str()?.to_string());
        let apps = table.get("apps").and_then(Item::as_table_like);
        let apps = apps.into_iter().flat_map(|apps| apps.iter());
        Some(Self {
            name: text("name")?,
            keys: text("keys")?,
            terminal: text("terminal"),
            apps: apps
                .filter_map(|(app, keys)| Some((app.into(), keys.as_str()?.into())))
                .collect(),
        })
    }

    /// The keys that are set for these apps.
    pub fn get(&self, apps: &For) -> Option<&str> {
        match apps {
            For::All => Some(&self.keys),
            For::Terminals => self.terminal.as_deref(),
            For::App(app_id) => {
                let mut all = self.apps.iter();
                let found = all.find(|(known, _)| known.eq_ignore_ascii_case(app_id));
                found.map(|(_, keys)| keys.as_str())
            }
        }
    }

    pub fn set(&mut self, apps: &For, choice: Choice) {
        let keys = match choice {
            Choice::Keys(keys) => Some(keys),
            Choice::Nothing => Some(String::new()),
            Choice::Same => None,
        };
        match apps {
            For::All => self.keys = keys.unwrap_or_default(),
            For::Terminals => self.terminal = keys,
            For::App(app_id) => {
                let mut all = self.apps.iter();
                let at = all.position(|(known, _)| known.eq_ignore_ascii_case(app_id));
                match (at, keys) {
                    (Some(at), Some(keys)) => self.apps[at].1 = keys,
                    (Some(at), None) => drop(self.apps.remove(at)),
                    (None, Some(keys)) => self.apps.push((app_id.clone(), keys)),
                    (None, None) => {}
                }
            }
        }
    }

    pub fn table(&self) -> Table {
        let mut table = Table::new();
        table["name"] = value(self.name.as_str());
        table["keys"] = value(self.keys.as_str());
        if let Some(terminal) = &self.terminal {
            table["terminal"] = value(terminal.as_str());
        }
        if !self.apps.is_empty() {
            let apps = self.apps.iter();
            let apps: InlineTable = apps.map(|(app, keys)| (app, keys.as_str())).collect();
            table["apps"] = value(apps);
        }
        table
    }
}

/// What chosen keys are for.
#[derive(Debug, Clone, PartialEq)]
pub enum KeysFor {
    /// The shortcut with this name.
    Named(String, For),
    /// A new one on the bar.
    New,
    /// The one at this place on the bar, which is this now.
    Instead(usize, String),
    Gesture(Slot),
    /// A new compositor `[[key]]` binding.
    NewBinding,
    /// Changing the keys of an existing compositor `[[key]]` binding.
    Rebind(String),
}

/// What a button of the pad stands for.
#[derive(Debug, Clone, PartialEq)]
pub enum Button {
    Hold(Modifier),
    /// By its name.
    Key(&'static str),
    /// To write the name of a key that is not here.
    Other,
    /// Instead of keys.
    Choice(Choice),
}

impl Button {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Hold(modifier) => modifier.name(),
            Self::Key(name) => name,
            Self::Other => "Other key…",
            Self::Choice(Choice::Same) => "Same as all apps",
            Self::Choice(_) => "Not available",
        }
    }
}

/// How many buttons are in a line, unless that makes them narrower than the least width.
#[derive(Debug, Clone, Copy)]
struct Line {
    most: usize,
    least: f64,
}

impl Line {
    const fn of(most: usize, least: f64) -> Self {
        Self { most, least }
    }

    fn columns(self, width: f64) -> usize {
        let mut columns = self.most;
        while columns > 1 && (width + GAP) / (columns as f64) - GAP < self.least {
            columns = columns.div_ceil(2);
        }
        columns
    }
}

/// Lines of the pad, where the keys of one are as wide as each other.
const LINES: [(Line, &[&str]); 5] = [
    (
        Line::of(9, 32.0),
        &[
            "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q",
            "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
        ],
    ),
    (
        Line::of(10, 32.0),
        &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
    ),
    (
        Line::of(10, 32.0),
        &["-", "=", "+", "[", "]", ";", "'", ",", ".", "/"],
    ),
    (
        Line::of(6, 40.0),
        &[
            "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
        ],
    ),
    (
        Line::of(4, 94.0),
        &[
            "Esc",
            "Tab",
            "Enter",
            "Space",
            "Left",
            "Right",
            "Up",
            "Down",
            "Home",
            "End",
            "Page Up",
            "Page Down",
            "Backspace",
            "Delete",
            "Insert",
            "Print Screen",
        ],
    ),
];
/// Sizes in logical pixels: a button, and the space between lines that belong together and others.
const HEIGHT: f64 = 44.0;
const GAP: f64 = 6.0;
const APART: f64 = 14.0;

/// Keys to put a shortcut together from.
#[derive(Debug, Clone)]
pub struct Pad {
    pub what: KeysFor,
    pub buttons: Vec<Button>,
    /// Those that belong together, and how many these are.
    groups: Vec<(Line, usize)>,
    held: Vec<Modifier>,
    key: Option<String>,
    /// What is chosen instead of keys.
    instead: Option<Choice>,
}

impl Pad {
    /// `now` are the keys to start with.
    pub fn new(what: KeysFor, now: &str) -> Self {
        let mut buttons = Vec::new();
        let mut groups = Vec::new();
        let mut add = |line: Line, new: Vec<Button>| {
            groups.push((line, new.len()));
            buttons.extend(new);
        };
        let choices = match &what {
            KeysFor::Named(_, For::Terminals | For::App(_)) => {
                vec![Choice::Nothing, Choice::Same]
            }
            _ => Vec::new(),
        };
        if !choices.is_empty() {
            add(
                Line::of(2, 130.0),
                choices.into_iter().map(Button::Choice).collect(),
            );
        }
        add(Line::of(4, 60.0), Modifier::ALL.map(Button::Hold).into());
        for (line, names) in LINES {
            add(line, names.iter().map(|name| Button::Key(name)).collect());
        }
        if matches!(what, KeysFor::NewBinding | KeysFor::Rebind(_)) {
            let hardware = HARDWARE_KEYS.into_iter().map(Button::Key).collect();
            add(Line::of(3, 110.0), hardware);
        }
        add(Line::of(2, 94.0), vec![Button::Other]);
        let mut pad = Self {
            what,
            buttons,
            groups,
            held: Vec::new(),
            key: None,
            instead: None,
        };
        pad.start_with(now);
        pad
    }

    pub fn start_with(&mut self, keys: &str) {
        let Ok(keys) = keys.parse::<Keys>() else {
            return;
        };
        self.instead = None;
        self.held = keys.modifiers().collect();
        let modifier = Modifier::ALL.into_iter().find(|m| m.key() == keys.key);
        self.held.extend(modifier);
        let name = Keys::new(keys.key).to_string();
        self.key = modifier.is_none().then_some(name);
    }

    pub fn is_on(&self, button: &Button) -> bool {
        match button {
            Button::Choice(choice) => self.instead.as_ref() == Some(choice),
            _ if self.instead.is_some() => false,
            Button::Hold(modifier) => self.held.contains(modifier),
            Button::Key(name) => self.key.as_deref() == Some(name),
            // The key in use is not among the others.
            Button::Other => self
                .key
                .as_ref()
                .is_some_and(|key| !self.buttons.iter().any(|b| b.label() == key)),
        }
    }

    pub fn press(&mut self, button: &Button) {
        if let Button::Choice(choice) = button {
            self.instead = Some(choice.clone());
            return;
        }
        self.instead = None;
        match button {
            Button::Hold(modifier) => match self.held.iter().position(|m| m == modifier) {
                Some(at) => drop(self.held.remove(at)),
                None => self.held.push(*modifier),
            },
            Button::Key(name) => self.key = Some((*name).into()),
            _ => {}
        }
    }

    /// Use the key that is called this, if there is one.
    pub fn use_key(&mut self, name: &str) -> bool {
        let known = name.parse::<Keys>().ok();
        let known = known.filter(|keys| keys.modifiers().next().is_none());
        if let Some(keys) = &known {
            self.instead = None;
            self.key = Some(keys.to_string());
        }
        known.is_some()
    }

    /// The keys, where the last modifier is one to press if there is nothing else.
    fn keys(&self) -> String {
        let held = Modifier::ALL.into_iter().filter(|m| self.held.contains(m));
        let mut names: Vec<&str> = held.map(|m| m.name()).collect();
        names.extend(self.key.as_deref());
        names.join("+")
    }

    /// `None` if there is nothing yet.
    pub fn choice(&self) -> Option<Choice> {
        let keys = || Some(self.keys()).filter(|keys| !keys.is_empty());
        self.instead.clone().or_else(|| keys().map(Choice::Keys))
    }

    /// What to show for that.
    pub fn text(&self) -> String {
        match self.choice() {
            Some(Choice::Keys(keys)) => keys,
            Some(choice) => Button::Choice(choice).label().into(),
            None => String::new(),
        }
    }

    /// Where the buttons are on a pad that is this wide, and how high it is.
    pub fn places(&self, width: f64) -> (Vec<Rect>, f64) {
        let mut places = Vec::new();
        let mut y = 0.0;
        for (line, count) in &self.groups {
            let columns = line.columns(width);
            let w = (width + GAP) / columns as f64;
            for index in 0..*count {
                places.push(Rect {
                    x: (index % columns) as f64 * w,
                    y: y + (index / columns) as f64 * (HEIGHT + GAP),
                    w: w - GAP,
                    h: HEIGHT,
                });
            }
            y += count.div_ceil(columns) as f64 * (HEIGHT + GAP) + APART - GAP;
        }
        (places, y - APART + GAP)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_of_the_pad_exists() {
        let mut pad = Pad::new(KeysFor::New, "");
        assert_eq!(pad.choice(), None);
        for button in pad.buttons.clone() {
            if let Button::Key(name) = &button {
                pad.press(&button);
                assert_eq!(pad.keys().parse::<Keys>().unwrap().to_string(), *name);
                assert!(pad.is_on(&button));
            }
        }
    }

    #[test]
    fn keys_are_put_together() {
        let what = KeysFor::Named("Copy".into(), For::Terminals);
        let mut pad = Pad::new(what, "Ctrl+C");
        pad.press(&Button::Hold(Modifier::Shift));
        assert_eq!(pad.text(), "Ctrl+Shift+C");
        pad.press(&Button::Choice(Choice::Nothing));
        assert_eq!(pad.choice(), Some(Choice::Nothing));
        assert!(!pad.is_on(&Button::Hold(Modifier::Ctrl)));
        pad.press(&Button::Key("F5"));
        pad.press(&Button::Hold(Modifier::Ctrl));
        pad.press(&Button::Hold(Modifier::Shift));
        assert_eq!(pad.choice(), Some(Choice::Keys("F5".into())));
        // One that is not on the pad.
        pad.start_with("alt+ß");
        assert_eq!(pad.text(), "Alt+ß");
        assert!(pad.is_on(&Button::Other));
        assert!(pad.use_key("space") && !pad.use_key("nonsense"));
        assert_eq!(pad.text(), "Alt+Space");
        // A modifier can be alone.
        let pad = Pad::new(KeysFor::New, "Super");
        assert_eq!(pad.text(), "Super");
        assert_eq!(pad.text().parse::<Keys>().unwrap().to_string(), "Super");
    }

    #[test]
    fn the_pad_has_a_place_for_each_button() {
        for width in [270.0, 480.0] {
            let pad = Pad::new(KeysFor::New, "");
            let (places, height) = pad.places(width);
            assert_eq!(places.len(), pad.buttons.len());
            for (index, place) in places.iter().enumerate() {
                assert!(place.x >= 0.0 && place.right() <= width + 0.01);
                assert!(place.y + place.h <= height + 0.01 && place.w >= 32.0);
                let middle = (place.x + place.w / 2.0, place.y + place.h / 2.0);
                let mut hit = places.iter().filter(|place| place.contains(middle));
                assert_eq!(hit.next(), Some(&places[index]));
                assert_eq!(hit.next(), None);
            }
        }
    }

    #[test]
    fn hardware_keys_parse_and_fit() {
        let mut pad = Pad::new(KeysFor::NewBinding, "");
        for name in HARDWARE_KEYS {
            let button = Button::Key(name);
            assert!(pad.buttons.contains(&button), "{name}");
            pad.press(&button);
            assert_eq!(pad.keys().parse::<Keys>().unwrap().to_string(), name);
        }
        let (places, height) = pad.places(480.0);
        assert_eq!(places.len(), pad.buttons.len());
        assert!(places
            .iter()
            .all(|place| place.y + place.h <= height + 0.01));
    }
}
