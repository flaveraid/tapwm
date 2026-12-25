//! The menu of a tray icon, as the dbusmenu protocol has it.

use std::collections::HashMap;

use zbus::zvariant::{OwnedValue, Structure, Value};

use super::item::{text, Properties};

/// Menus with more than this are cut, in levels and in entries.
const DEEPEST: usize = 8;
const MOST: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mark {
    #[default]
    None,
    /// Any number of these can be on.
    Check(bool),
    /// One of a group is on.
    Choice(bool),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    /// What the app calls it.
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    /// A line between others.
    pub separator: bool,
    pub mark: Mark,
    /// It opens another menu, which can still be empty.
    pub submenu: bool,
    pub entries: Vec<Entry>,
}

/// An entry with those below it, as it comes over D-Bus.
pub(super) type Layout = (i32, Properties, Vec<OwnedValue>);

/// The entries of the whole menu.
pub(super) fn parse((_, _, entries): Layout) -> Vec<Entry> {
    let mut left = MOST;
    let entries: Vec<_> = entries.iter().map(|entry| &**entry).collect();
    parse_all(&entries, 1, &mut left)
}

fn parse_all(entries: &[&Value], level: usize, left: &mut usize) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    for entry in entries {
        let entry = match entry {
            Value::Structure(entry) => entry,
            Value::Value(inner) => match &**inner {
                Value::Structure(entry) => entry,
                _ => continue,
            },
            _ => continue,
        };
        if *left == 0 {
            break;
        }
        *left -= 1;
        // Hidden entries can leave lines at the start, or two in a row.
        let useless = |entry: &Entry| entry.separator && all.last().is_none_or(|e| e.separator);
        if let Some(entry) = parse_one(entry, level, left).filter(|entry| !useless(entry)) {
            all.push(entry);
        }
    }
    if all.last().is_some_and(|entry| entry.separator) {
        all.pop();
    }
    all
}

fn parse_one(entry: &Structure, level: usize, left: &mut usize) -> Option<Entry> {
    let [Value::I32(id), Value::Dict(properties), Value::Array(entries)] = entry.fields() else {
        return None;
    };
    let properties: HashMap<String, OwnedValue> = properties.try_clone().ok()?.try_into().ok()?;
    let is = |name: &str| {
        let value = properties.get(name);
        value.and_then(|value| bool::try_from(&**value).ok())
    };
    if is("visible") == Some(false) {
        return None;
    }
    let is_on = properties
        .get("toggle-state")
        .is_some_and(|state| matches!(&**state, Value::I32(1)));
    let mark = match text(&properties, "toggle-type").as_str() {
        "checkmark" => Mark::Check(is_on),
        "radio" => Mark::Choice(is_on),
        _ => Mark::None,
    };
    let entries = if level < DEEPEST {
        let entries: Vec<_> = entries.iter().collect();
        parse_all(&entries, level + 1, left)
    } else {
        Vec::new()
    };
    Some(Entry {
        id: *id,
        label: without_shortcut(&text(&properties, "label")),
        enabled: is("enabled").unwrap_or(true),
        separator: text(&properties, "type") == "separator",
        mark,
        submenu: text(&properties, "children-display") == "submenu" || !entries.is_empty(),
        entries,
    })
}

/// A line under a letter is for keyboards. An underscore before it stands for that, and two
/// for a real one.
fn without_shortcut(label: &str) -> String {
    let mut plain = String::new();
    let mut letters = label.chars();
    while let Some(letter) = letters.next() {
        if letter == '_' {
            plain.extend(letters.next());
        } else {
            plain.push(letter);
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    type Fields = Vec<(&'static str, Value<'static>)>;

    fn entry(id: i32, fields: Fields, entries: Vec<Value<'static>>) -> Value<'static> {
        let fields: HashMap<&str, Value> = fields.into_iter().collect();
        Value::from((id, fields, entries))
    }

    fn menu(entries: Vec<Value<'static>>) -> Vec<Entry> {
        let own = |value| OwnedValue::try_from(value).unwrap();
        parse((0, HashMap::new(), entries.into_iter().map(own).collect()))
    }

    #[test]
    fn a_menu_is_read_with_its_submenus() {
        let line = |id| entry(id, vec![("type", "separator".into())], vec![]);
        let named = |id, name: &'static str| entry(id, vec![("label", name.into())], vec![]);
        let hidden = entry(9, vec![("visible", false.into())], vec![]);
        let check = vec![
            ("label", "Do _not disturb".into()),
            ("toggle-type", "checkmark".into()),
            ("toggle-state", 1.into()),
            ("enabled", false.into()),
        ];
        let below = vec![
            ("label", "More".into()),
            ("children-display", "submenu".into()),
        ];
        let entries = menu(vec![
            line(1),
            named(2, "Open snake__case"),
            line(3),
            hidden,
            line(4),
            entry(5, check, vec![]),
            entry(6, below, vec![named(7, "Quit")]),
            line(8),
            "nonsense".into(),
        ]);
        let ids: Vec<_> = entries.iter().map(|entry| entry.id).collect();
        assert_eq!(ids, [2, 3, 5, 6]);
        assert_eq!(entries[0].label, "Open snake_case");
        assert!(entries[0].enabled && entries[1].separator && !entries[2].enabled);
        assert_eq!(entries[2].label, "Do not disturb");
        assert_eq!(entries[2].mark, Mark::Check(true));
        assert!(entries[3].submenu);
        assert_eq!(entries[3].entries[0].label, "Quit");
    }

    #[test]
    fn a_menu_without_end_is_cut() {
        let many: Vec<_> = (0..2000).map(|id| entry(id, vec![], vec![])).collect();
        assert_eq!(menu(many).len(), MOST);
        let deep = (0..20).fold(vec![], |below, id| vec![entry(id, vec![], below)]);
        let mut levels = 0;
        let mut entries = menu(deep);
        while let Some(first) = entries.pop() {
            levels += 1;
            entries = first.entries;
        }
        assert_eq!(levels, DEEPEST);
    }
}
