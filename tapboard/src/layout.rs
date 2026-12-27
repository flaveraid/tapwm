//! Which keys there are, what they do, and where they go.

use crate::{
    characters::{capital, Characters},
    languages::ROWS,
    words::Words,
};

/// Key codes from linux/input-event-codes.h with what they type on a US
/// keyboard, without and with Shift.
pub const CHARACTERS: [(u32, char, char); 47] = [
    (2, '1', '!'),
    (3, '2', '@'),
    (4, '3', '#'),
    (5, '4', '$'),
    (6, '5', '%'),
    (7, '6', '^'),
    (8, '7', '&'),
    (9, '8', '*'),
    (10, '9', '('),
    (11, '0', ')'),
    (12, '-', '_'),
    (13, '=', '+'),
    (16, 'q', 'Q'),
    (17, 'w', 'W'),
    (18, 'e', 'E'),
    (19, 'r', 'R'),
    (20, 't', 'T'),
    (21, 'y', 'Y'),
    (22, 'u', 'U'),
    (23, 'i', 'I'),
    (24, 'o', 'O'),
    (25, 'p', 'P'),
    (26, '[', '{'),
    (27, ']', '}'),
    (30, 'a', 'A'),
    (31, 's', 'S'),
    (32, 'd', 'D'),
    (33, 'f', 'F'),
    (34, 'g', 'G'),
    (35, 'h', 'H'),
    (36, 'j', 'J'),
    (37, 'k', 'K'),
    (38, 'l', 'L'),
    (39, ';', ':'),
    (40, '\'', '"'),
    (41, '`', '~'),
    (43, '\\', '|'),
    (44, 'z', 'Z'),
    (45, 'x', 'X'),
    (46, 'c', 'C'),
    (47, 'v', 'V'),
    (48, 'b', 'B'),
    (49, 'n', 'N'),
    (50, 'm', 'M'),
    (51, ',', '<'),
    (52, '.', '>'),
    (53, '/', '?'),
];

/// Other keys that send a key code: name, code and label. Those without a label are blank or have
/// a symbol, which is in `draw.rs`.
const NAMED: [(&str, u32, &str); 27] = [
    ("esc", 1, "Esc"),
    ("backspace", 14, ""),
    ("tab", 15, "Tab"),
    ("enter", 28, ""),
    ("space", 57, ""),
    ("f1", 59, "F1"),
    ("f2", 60, "F2"),
    ("f3", 61, "F3"),
    ("f4", 62, "F4"),
    ("f5", 63, "F5"),
    ("f6", 64, "F6"),
    ("f7", 65, "F7"),
    ("f8", 66, "F8"),
    ("f9", 67, "F9"),
    ("f10", 68, "F10"),
    ("f11", 87, "F11"),
    ("f12", 88, "F12"),
    ("home", 102, "Home"),
    ("up", 103, ""),
    ("pageup", 104, "PgUp"),
    ("left", 105, ""),
    ("right", 106, ""),
    ("end", 107, "End"),
    ("down", 108, ""),
    ("pagedown", 109, "PgDn"),
    ("insert", 110, "Ins"),
    ("delete", 111, "Del"),
];

/// The character that a key of this name types, if it is for one.
pub fn character(name: &str) -> Option<char> {
    let mut characters = name.chars();
    let first = characters.next().filter(|c| !c.is_control());
    first.filter(|_| characters.next().is_none())
}

/// What a character becomes with Shift. Those that already need Shift on a US keyboard stay.
fn with_shift(character: char) -> char {
    let on_us = |(_, plain, shifted): &(u32, char, char)| {
        (character == *plain || character == *shifted).then_some(*shifted)
    };
    let us = CHARACTERS.iter().find_map(on_us);
    us.unwrap_or_else(|| capital(character))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modifier {
    Shift,
    Ctrl,
    Alt,
    Super,
}

impl Modifier {
    pub const ALL: [Self; 4] = [Self::Shift, Self::Ctrl, Self::Alt, Self::Super];

    /// Its bit in the modifier mask of the keymap in `assets/us.xkb`.
    pub const fn mask(self) -> u32 {
        match self {
            Self::Shift => 1 << 0,
            Self::Ctrl => 1 << 2,
            Self::Alt => 1 << 3,
            Self::Super => 1 << 6,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Type a character, or the other one while Shift is on.
    Character {
        plain: char,
        shifted: char,
    },
    /// Press the key with this code.
    Key(u32),
    Modifier(Modifier),
    /// Go to the letters of the next language.
    NextLayout,
    /// Switch between letters and symbols.
    Symbols,
    /// Switch between two halves and the whole keyboard.
    Split,
    Hide,
}

/// Space between the keys and the edges of the keyboard, in logical pixels.
pub const RIM: f64 = 4.0;

/// How far beside the keys a touch still counts for the nearest one, in logical pixels.
/// Further away, hands that hold the tablet can rest on the screen.
const NEAR: f64 = 12.0;
/// The keys get at least this part of the width, also on narrow screens.
const LEAST_KEYS: f64 = 0.5;
/// A half gets at most this part of the width, so that there is always a gap.
const MOST_HALF: f64 = 0.44;
/// Between the halves of a split layout in the settings.
const GAP: &str = "gap";
/// Stand for the rows of letters of a language.
const LETTERS: [&str; ROWS] = ["row1", "row2", "row3"];
const SPACE: &str = "space";
const NEXT_LAYOUT: &str = "next-layout";

/// How many suggestions there is room for on a part of the keyboard.
const ON_WHOLE: usize = 3;
const ON_HALF: usize = 2;

/// The size of the keyboard, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
    /// How much of the height is for suggestions, above the keys.
    pub strip: f64,
    /// Empty space at the left and at the right.
    pub side_margin: f64,
    /// How wide the keys of each half are when it is split.
    pub half: f64,
}

/// Which part of the keyboard a key is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Whole,
    Left,
    Right,
}

impl Size {
    /// The rectangle that is drawn behind the keys of a part.
    pub fn card(&self, part: Part) -> Area {
        let half = self.half + self.margin(part) + 2.0 * RIM;
        let half = half.min(self.width * MOST_HALF).round();
        let (x, width) = match part {
            Part::Whole => (0.0, self.width),
            Part::Left => (0.0, half),
            Part::Right => (self.width - half, half),
        };
        Area {
            x,
            y: 0.0,
            width,
            height: self.height,
        }
    }

    /// The margin as far as there is room for it.
    fn margin(&self, part: Part) -> f64 {
        let most = match part {
            Part::Whole => self.width * (1.0 - LEAST_KEYS) / 2.0,
            _ => self.width * MOST_HALF * (1.0 - LEAST_KEYS),
        };
        self.side_margin.min(most).max(0.0)
    }

    /// The rectangle that the keys of a part fill.
    fn inner(&self, part: Part) -> Area {
        let card = self.card(part);
        let margin = self.margin(part);
        let (left, right) = match part {
            Part::Whole => (margin, margin),
            Part::Left => (margin, 0.0),
            Part::Right => (0.0, margin),
        };
        Area {
            x: card.x + RIM + left,
            y: self.strip + RIM,
            width: card.width - left - right - 2.0 * RIM,
            height: self.height - self.strip - 2.0 * RIM,
        }
    }

    /// Where suggestions go on these parts, from the best one on.
    pub fn suggestions(&self, parts: &[Part]) -> Vec<Area> {
        let on_part = |part: &Part| {
            let count = match part {
                Part::Whole => ON_WHOLE,
                Part::Left | Part::Right => ON_HALF,
            };
            let inner = self.inner(*part);
            let width = inner.width / count as f64;
            (0..count).map(move |index| Area {
                x: inner.x + index as f64 * width,
                y: RIM,
                width,
                height: self.strip,
            })
        };
        parts.iter().flat_map(on_part).collect()
    }
}

/// A rectangle in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Area {
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    /// How the settings file calls it.
    pub name: String,
    pub action: Action,
    label: String,
    shift_label: String,
    /// What else it types if it is held. The first is on the key.
    pub more: Vec<char>,
    /// Position within the row and row number, from 0 to 1.
    share: Area,
    part: Part,
}

impl Key {
    fn parse(text: &str) -> Result<(Self, f64), String> {
        // A lone colon is the key for one, not a width.
        let (name, width) = match text.rsplit_once(':') {
            Some((name, width)) if !name.is_empty() && !width.is_empty() => {
                match width.parse::<f64>() {
                    Ok(width) if width > 0.0 && width <= 100.0 => (name, width),
                    _ => return Err(format!("{text:?} has a width that is not usable")),
                }
            }
            _ => (text, 1.0),
        };
        let character = character(name).map(|c| {
            let (plain, shifted) = (c, with_shift(c));
            let action = Action::Character { plain, shifted };
            (action, plain.to_string(), shifted.to_string())
        });
        let same = |action, label: &str| (action, label.to_string(), label.to_string());
        let named = || {
            NAMED
                .iter()
                .find(|(n, ..)| *n == name)
                .map(|(_, code, label)| same(Action::Key(*code), label))
        };
        let special = || {
            Some(match name {
                "shift" => same(Action::Modifier(Modifier::Shift), ""),
                "ctrl" => same(Action::Modifier(Modifier::Ctrl), "Ctrl"),
                "alt" => same(Action::Modifier(Modifier::Alt), "Alt"),
                "super" => same(Action::Modifier(Modifier::Super), "Super"),
                NEXT_LAYOUT => same(Action::NextLayout, ""),
                "symbols" => same(Action::Symbols, "{&="),
                "split" => same(Action::Split, ""),
                "hide" => same(Action::Hide, ""),
                _ => return None,
            })
        };
        let (action, label, shift_label) = character
            .or_else(named)
            .or_else(special)
            .ok_or_else(|| format!("there is no key called {name:?}"))?;
        let key = Self {
            name: name.to_string(),
            action,
            label,
            shift_label,
            more: Vec::new(),
            share: Area {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            },
            part: Part::Whole,
        };
        Ok((key, width))
    }

    pub fn label(&self, shift: bool) -> &str {
        if shift {
            &self.shift_label
        } else {
            &self.label
        }
    }

    /// Whether it types a character.
    pub fn is_character(&self) -> bool {
        self.is_space() || matches!(self.action, Action::Character { .. })
    }

    pub fn is_space(&self) -> bool {
        self.name == SPACE
    }

    /// Where it goes on a keyboard of this size.
    pub fn area(&self, size: Size) -> Area {
        let inner = size.inner(self.part);
        Area {
            x: inner.x + self.share.x * inner.width,
            y: inner.y + self.share.y * inner.height,
            width: self.share.width * inner.width,
            height: self.share.height * inner.height,
        }
    }
}

/// One set of keys.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub keys: Vec<Key>,
}

/// All that a keyboard can show for a language.
#[derive(Debug, Clone, PartialEq)]
pub struct Layouts {
    /// What the settings call it.
    pub id: String,
    pub letters: Layout,
    pub symbols: Layout,
    pub split_letters: Layout,
    pub split_symbols: Layout,
    /// Whole and split. Shortcuts go by the letters a to z, so if the language has others, these
    /// show for them.
    pub shortcut_letters: Option<[Layout; 2]>,
    pub characters: Characters,
    /// Punctuation marks with a space before them.
    pub space_before: String,
    pub words: Option<Words>,
}

/// What it shows of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Page {
    /// Which of the languages.
    pub language: usize,
    pub symbols: bool,
    pub split: bool,
    /// The next key is part of a shortcut.
    pub shortcut: bool,
}

impl Page {
    /// Whether the keys on it are elsewhere, or have other letters.
    pub fn has_other_keys(&self, other: &Self) -> bool {
        let symbols = other.symbols;
        Self { symbols, ..*self } != *other
    }
}

impl Layouts {
    pub fn all_mut(&mut self) -> [&mut Layout; 4] {
        [
            &mut self.letters,
            &mut self.symbols,
            &mut self.split_letters,
            &mut self.split_symbols,
        ]
    }

    pub fn get(&self, page: Page) -> &Layout {
        if let Some([whole, split]) = &self.shortcut_letters {
            if page.shortcut && !page.symbols {
                return if page.split { split } else { whole };
            }
        }
        match (page.split, page.symbols) {
            (false, false) => &self.letters,
            (false, true) => &self.symbols,
            (true, false) => &self.split_letters,
            (true, true) => &self.split_symbols,
        }
    }
}

/// Whether rows of keys leave the letters to the language.
pub fn have_letters_of_language(rows: &[String]) -> bool {
    let mut keys = rows.iter().flat_map(|row| row.split_whitespace());
    keys.any(|key| LETTERS.contains(&key))
}

/// Put the letters of a language in their place. If there are others to choose from, there has to
/// be a key for that, so it goes next to Space unless it is somewhere already.
pub fn fill_in(
    rows: &[String],
    letters: &[String; ROWS],
    is_split: bool,
    has_others: bool,
) -> Vec<String> {
    let is_next = |key: &str| key.split(':').next() == Some(NEXT_LAYOUT);
    let is_space = |key: &str| key.split(':').next() == Some(SPACE);
    let mut keys = rows.iter().flat_map(|row| row.split_whitespace());
    let mut needs_next = has_others && !keys.any(is_next);
    let mut fill_row = |row: &String| {
        let mut keys = Vec::new();
        for key in row.split_whitespace() {
            if let Some(index) = LETTERS.iter().position(|name| *name == key) {
                let letters = letters[index].split_whitespace();
                keys.extend(letters.filter(|key| is_split || *key != GAP));
            } else if has_others || !is_next(key) {
                if needs_next && is_space(key) {
                    needs_next = false;
                    keys.push(NEXT_LAYOUT);
                }
                keys.push(key);
            }
        }
        keys.join(" ")
    };
    rows.iter().map(&mut fill_row).collect()
}

impl Layout {
    pub fn parse(rows: &[String]) -> Result<Self, String> {
        Self::parse_parts(rows.iter().map(|row| vec![(Part::Whole, row.clone())]))
    }

    /// Two halves, with a gap in each row.
    pub fn parse_split(rows: &[String]) -> Result<Self, String> {
        let halves = |row: &String| {
            let keys: Vec<_> = row.split_whitespace().collect();
            let halves: Vec<_> = keys.split(|key| *key == GAP).collect();
            match halves[..] {
                [left, right] if !left.is_empty() && !right.is_empty() => Ok(vec![
                    (Part::Left, left.join(" ")),
                    (Part::Right, right.join(" ")),
                ]),
                _ => Err(format!("{row:?} needs one {GAP:?} with keys on both sides")),
            }
        };
        let rows: Vec<_> = rows.iter().map(halves).collect::<Result<_, _>>()?;
        Self::parse_parts(rows.into_iter())
    }

    fn parse_parts(
        rows: impl ExactSizeIterator<Item = Vec<(Part, String)>>,
    ) -> Result<Self, String> {
        let mut keys = Vec::new();
        let height = 1.0 / rows.len() as f64;
        let rows = rows.enumerate();
        for (row, part, text) in rows
            .flat_map(|(row, parts)| parts.into_iter().map(move |(part, text)| (row, part, text)))
        {
            let parsed = text
                .split_whitespace()
                .map(Key::parse)
                .collect::<Result<Vec<_>, _>>()?;
            let total: f64 = parsed.iter().map(|(_, width)| width).sum();
            let mut x = 0.0;
            for (mut key, width) in parsed {
                key.share = Area {
                    x: x / total,
                    y: row as f64 * height,
                    width: width / total,
                    height,
                };
                key.part = part;
                x += width;
                keys.push(key);
            }
        }
        if keys.is_empty() {
            return Err("a layout needs at least one key".into());
        }
        Ok(Self { keys })
    }

    /// The key at a point. There are no gaps between keys, only between the boxes that are
    /// drawn, so that near misses count. Those next to the outer keys do, too.
    pub fn at(&self, (x, y): (f64, f64), size: Size) -> Option<usize> {
        let near = |part: &Part| {
            let inner = size.inner(*part);
            (inner.x - NEAR..inner.x + inner.width + NEAR).contains(&x)
        };
        let part = self.parts().iter().copied().find(near)?;
        if y < size.strip {
            return None;
        }
        let inner = size.inner(part);
        let x = x.clamp(inner.x, (inner.x + inner.width - 0.01).max(inner.x));
        let y = y.clamp(inner.y, (inner.y + inner.height - 0.01).max(inner.y));
        self.keys
            .iter()
            .position(|key| key.area(size).contains(x, y))
    }

    pub fn parts(&self) -> &'static [Part] {
        match self.keys[0].part {
            Part::Whole => &[Part::Whole],
            Part::Left | Part::Right => &[Part::Left, Part::Right],
        }
    }

    /// Write on Space, which is otherwise blank.
    pub fn label_space(&mut self, label: &str) {
        for key in self.keys.iter_mut().filter(|key| key.is_space()) {
            key.label = label.into();
            key.shift_label = label.into();
        }
    }

    pub fn find(&self, name: &str) -> Option<&Key> {
        self.keys.iter().find(|key| key.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(rows: &[&str]) -> Result<Layout, String> {
        Layout::parse(&rows.iter().map(|r| r.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn rows_fill_the_width() {
        let l = layout(&["a space:2 b", "enter"]).unwrap();
        let size = Size {
            width: 400.0 + 2.0 * RIM,
            height: 100.0 + 2.0 * RIM,
            strip: 0.0,
            side_margin: 0.0,
            half: 0.0,
        };
        assert_eq!(
            l.find("space").unwrap().area(size),
            Area {
                x: RIM + 100.0,
                y: RIM,
                width: 200.0,
                height: 50.0
            }
        );
        let name = |x, y| l.at((x, y), size).map(|i| l.keys[i].name.as_str());
        assert_eq!(name(RIM + 99.9, 10.0), Some("a"));
        assert_eq!(name(RIM + 100.0, 10.0), Some("space"));
        assert_eq!(name(399.0, 99.0), Some("enter"));
        // Fingers can slide off the edge.
        assert_eq!(name(-5.0, 10.0), Some("a"));
        assert_eq!(name(size.width, size.height), Some("enter"));
    }

    #[test]
    fn hands_can_rest_beside_the_keys() {
        let l = layout(&["a b"]).unwrap();
        let mut size = Size {
            width: 1000.0,
            height: 100.0,
            strip: 0.0,
            side_margin: 100.0,
            half: 0.0,
        };
        let a = l.keys[0].area(size);
        let b = l.keys[1].area(size);
        assert_eq!((a.x, b.x + b.width), (RIM + 100.0, 900.0 - RIM));
        assert_eq!(l.at((50.0, 50.0), size), None);
        assert_eq!(l.at((950.0, 50.0), size), None);
        // Just missed.
        assert_eq!(l.at((a.x - 10.0, 50.0), size), Some(0));
        assert_eq!(l.at((b.x + b.width + 10.0, 50.0), size), Some(1));

        // There are always keys, however narrow the screen is.
        size.width = 150.0;
        assert_eq!(l.keys[0].area(size).x, RIM + 37.5);
        assert!(l.keys[0].area(size).width > 30.0);
    }

    #[test]
    fn halves_leave_a_gap() {
        let rows = |rows: &[&str]| -> Vec<_> { rows.iter().map(|r| r.to_string()).collect() };
        let l = Layout::parse_split(&rows(&["a b gap c", "d gap e:3 f"])).unwrap();
        let mut size = Size {
            width: 1000.0,
            height: 100.0,
            strip: 0.0,
            side_margin: 30.0,
            half: 200.0,
        };
        let area = |name: &str, size| l.find(name).unwrap().area(size);
        assert_eq!(
            (area("a", size).x, area("a", size).width),
            (30.0 + RIM, 100.0)
        );
        assert_eq!(
            (area("e", size).x, area("e", size).width),
            (770.0 - RIM, 150.0)
        );
        let at = |x| l.at((x, 20.0), size).map(|i| l.keys[i].name.as_str());
        assert_eq!(
            (at(10.0), at(150.0), at(900.0)),
            (None, Some("b"), Some("c"))
        );
        // Just missed, and the window between the halves.
        assert_eq!((at(240.0), at(500.0)), (Some("b"), None));

        size.width = 400.0;
        let left = size.card(Part::Left);
        let right = size.card(Part::Right);
        assert!(right.x - left.width > 40.0);
        assert!(area("b", size).width > 50.0);

        for wrong in ["a b", "gap a", "a gap b gap c"] {
            let err = Layout::parse_split(&rows(&[wrong])).unwrap_err();
            assert!(err.contains("gap"), "{err}");
        }
        assert!(Layout::parse_split(&[]).is_err());
    }

    #[test]
    fn characters_know_their_shift() {
        let l = layout(&["a { : ::2 1 ä ж ß"]).unwrap();
        let labels: Vec<_> = l
            .keys
            .iter()
            .map(|k| (k.label(false), k.label(true)))
            .collect();
        assert_eq!(
            labels,
            [
                ("a", "A"),
                ("{", "{"),
                (":", ":"),
                (":", ":"),
                ("1", "!"),
                ("ä", "Ä"),
                ("ж", "Ж"),
                ("ß", "ß")
            ]
        );
        assert!(l.keys[3].share.width > l.keys[2].share.width);
    }

    #[test]
    fn letters_of_a_language_go_in_their_rows() {
        let strings = |rows: &[&str]| -> Vec<_> { rows.iter().map(|r| r.to_string()).collect() };
        let rows = strings(&["tab row1 '", "row2 row3", "ctrl space:3 hide"]);
        assert!(have_letters_of_language(&rows) && !have_letters_of_language(&rows[2..]));
        let letters = ["q gap w", "a gap s", "z gap x"].map(String::from);
        let whole = ["tab q w '", "a s z x", "ctrl space:3 hide"];
        assert_eq!(fill_in(&rows, &letters, false, false), whole);
        let split = fill_in(&rows[..1], &letters, true, false);
        assert_eq!(split, ["tab q gap w '"]);
        // There is one key to change it, wherever people want that.
        let last = |rows: &[String], others| fill_in(rows, &letters, false, others).pop().unwrap();
        assert_eq!(last(&rows, true), "ctrl next-layout space:3 hide");
        let rows = strings(&["next-layout:2 space gap space"]);
        assert_eq!(last(&rows, true), rows[0]);
        assert_eq!(last(&rows, false), "space gap space");
    }

    #[test]
    fn suggestions_are_above_the_keys() {
        let l = layout(&["a b"]).unwrap();
        let size = Size {
            width: 1000.0,
            height: 140.0,
            strip: 40.0,
            side_margin: 46.0,
            half: 200.0,
        };
        assert_eq!(l.keys[0].area(size).y, 40.0 + RIM);
        assert_eq!(l.at((100.0, 39.0), size), None);
        assert_eq!(l.at((100.0, 41.0), size), Some(0));
        let whole = size.suggestions(l.parts());
        let places: Vec<_> = whole.iter().map(|area| (area.x, area.width)).collect();
        assert_eq!(places, [(50.0, 300.0), (350.0, 300.0), (650.0, 300.0)]);
        let halves = size.suggestions(&[Part::Left, Part::Right]);
        assert_eq!(halves.len(), 4);
        assert!(halves[1].x + halves[1].width < 300.0 && halves[2].x > 700.0);
    }

    #[test]
    fn mistakes_are_explained() {
        assert!(layout(&["a entr"]).unwrap_err().contains("entr"));
        assert!(layout(&["a:0"]).unwrap_err().contains("width"));
        assert!(layout(&["a:x"]).unwrap_err().contains("width"));
        assert!(layout(&[]).is_err());
        assert!(layout(&["  "]).is_err());
    }
}
