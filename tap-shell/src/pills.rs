//! The shortcuts at the left of the bar, each on a pill of its own.

use tapdraw::Keys;

use crate::{
    config::{Config, ShortcutLabels},
    map::{self, Look},
};

/// The narrowest that a pill can be, so that a finger hits it.
const NARROWEST: f64 = 44.0;

/// A shortcut with a name, as tapwm says.
#[derive(Debug, Clone, PartialEq)]
pub struct Shortcut {
    pub name: String,
    /// Empty if the app in use has no such shortcut.
    pub keys: String,
    /// The longest that `keys` can be.
    pub longest: String,
}

/// What a pill shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Face {
    Text(String),
    /// One of the drawings below.
    Symbol(&'static str),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pill {
    /// What to tell tapwm.
    pub shortcut: String,
    pub face: Face,
    pub width: f64,
    /// The app in use has such a shortcut.
    pub works: bool,
}

/// The drawing for a shortcut with this name, if there is one.
fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "Copy" => "M9 9h11v11H9zM5 15H4V4h11v1",
        "Paste" => "M8 5H5v15h14V5h-3M9 3h6v4H9zM9 12h6M9 16h4",
        "Cut" => {
            "M6 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6z\
             M20 4L8.1 15.9M14.5 14.5L20 20M8.1 8.1L12 12"
        }
        "Undo" => "M9 14L4 9l5-5M4 9h10a5.5 5.5 0 0 1 0 11h-3",
        "Redo" => "M15 14l5-5-5-5M20 9H10a5.5 5.5 0 0 0 0 11h3",
        "Select all" => "M4 8V4h4M16 4h4v4M20 16v4h-4M8 20H4v-4M9 9h6v6H9z",
        "Find" => "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM20 20l-4-4",
        "Save" => "M4 4h12l4 4v12H4zM8 4v5h7V4M8 20v-6h8v6",
        "New tab" => "M12 5v14M5 12h14",
        "Close tab" => "M6 6l12 12M18 6L6 18",
        _ => return None,
    })
}

/// The shortcuts of the settings, by name or as keys. One that is neither is there to be seen, but
/// does not work.
fn chosen(config: &Config, known: &[Shortcut]) -> Vec<Shortcut> {
    let find = |name: &String| {
        let own = known.iter().find(|shortcut| shortcut.name == *name);
        own.cloned().unwrap_or_else(|| {
            let keys = name.parse().ok().map(|keys: Keys| keys.to_string());
            let name = keys.as_ref().unwrap_or(name).clone();
            Shortcut {
                longest: name.clone(),
                name,
                keys: keys.unwrap_or_default(),
            }
        })
    };
    config.shortcuts.iter().map(find).collect()
}

fn face(shortcut: &Shortcut, style: ShortcutLabels) -> Face {
    let symbol = symbol(&shortcut.name).filter(|_| style == ShortcutLabels::Icons);
    let text = match style {
        // One that does not work here still says what it is.
        ShortcutLabels::Keys if shortcut.keys.is_empty() => &shortcut.longest,
        ShortcutLabels::Keys => &shortcut.keys,
        _ => &shortcut.name,
    };
    symbol.map_or_else(|| Face::Text(text.clone()), Face::Symbol)
}

/// A pill for each shortcut. Labels get shorter until all of them fit beside the map.
/// `text_width` is what a text needs on a pill.
pub fn pills(
    config: &Config,
    known: &[Shortcut],
    look: &Look,
    mut text_width: impl FnMut(&str) -> f64,
) -> Vec<Pill> {
    if known.is_empty() || (look.desktop && !config.desktop_shortcuts) {
        return Vec::new();
    }
    let chosen = chosen(config, known);
    let mut with = |style: ShortcutLabels| {
        let pill = |shortcut: &Shortcut| {
            let face = face(shortcut, style);
            // As wide as it can get, so that nothing moves when the app changes.
            let width = match &face {
                Face::Symbol(_) => 0.0,
                Face::Text(_) if style == ShortcutLabels::Keys => text_width(&shortcut.longest),
                Face::Text(text) => text_width(text),
            };
            Pill {
                shortcut: shortcut.name.clone(),
                face,
                width: width.max(NARROWEST),
                works: !shortcut.keys.is_empty(),
            }
        };
        chosen.iter().map(pill).collect::<Vec<_>>()
    };
    let (room, most) = map::room_for_pills(look);
    let mut pills = with(config.shortcut_labels);
    let shorter = [ShortcutLabels::Names, ShortcutLabels::Icons];
    for style in shorter {
        if map::pills_width(&pills) > room && style > config.shortcut_labels {
            pills = with(style);
        }
    }
    // Without space for even that, the first ones count.
    while map::pills_width(&pills) > most {
        pills.pop();
    }
    pills
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> Vec<Shortcut> {
        let of = |name: &str, keys: &str, longest: &str| Shortcut {
            name: name.into(),
            keys: keys.into(),
            longest: longest.into(),
        };
        vec![
            of("Copy", "Ctrl+C", "Ctrl+Shift+C"),
            of("Paste", "Ctrl+V", "Ctrl+Shift+V"),
            of("Undo", "", "Ctrl+Z"),
        ]
    }

    /// The faces on a screen that is this wide, with six windows.
    fn faces(settings: &str, width: f64) -> Vec<String> {
        let (config, problems) = Config::parse(settings, "");
        assert_eq!(problems, Vec::<String>::new());
        let look = Look {
            width,
            units: 7.9,
            ..Look::default()
        };
        let pills = pills(&config, &known(), &look, |text| {
            24.0 + 9.0 * text.len() as f64
        });
        assert!(map::pills_width(&pills) <= map::room_for_pills(&look).1);
        let faces = pills.into_iter().map(|pill| match pill.face {
            Face::Text(text) => text,
            Face::Symbol(_) => format!("({})", pill.shortcut),
        });
        faces.collect()
    }

    #[test]
    fn every_shortcut_is_on_a_pill_of_its_own() {
        // A tablet in both ways, and something as narrow as a phone.
        assert_eq!(faces("", 1368.0), ["Ctrl+C", "Ctrl+V", "Ctrl+Z"]);
        assert_eq!(faces("", 912.0), ["Ctrl+C", "Ctrl+V", "Ctrl+Z"]);
        assert_eq!(faces("", 390.0), ["(Copy)", "(Paste)", "(Undo)"]);
        let names = "shortcut-labels = 'names'";
        assert_eq!(faces(names, 1368.0), ["Copy", "Paste", "Undo"]);
        assert_eq!(faces("", 150.0), ["(Copy)"]);
    }

    #[test]
    fn keys_without_a_name_work_as_well() {
        let settings = "shortcuts = ['esc', 'Paste', 'F5', 'ctrl+shift+t']";
        let wanted = ["Esc", "Ctrl+V", "F5", "Ctrl+Shift+T"];
        assert_eq!(faces(settings, 1368.0), wanted);
        let icons = format!("{settings}\nshortcut-labels = 'icons'");
        let wanted = ["Esc", "(Paste)", "F5", "Ctrl+Shift+T"];
        assert_eq!(faces(&icons, 1368.0), wanted);
    }

    #[test]
    fn a_mistake_is_there_to_be_seen() {
        let (config, _) = Config::parse("shortcuts = ['Cpoy', 'Copy']", "");
        let look = Look {
            width: 1368.0,
            ..Look::default()
        };
        let pills = pills(&config, &known(), &look, |_| 50.0);
        assert_eq!(pills[0].face, Face::Text("Cpoy".into()));
        assert!(!pills[0].works && pills[1].works);
    }

    #[test]
    fn pills_stay_where_they_are_when_the_app_changes() {
        let config = Config::default();
        let look = Look {
            width: 1368.0,
            ..Look::default()
        };
        let mut known = known();
        let mut of = |keys: &str| {
            known[0].keys = keys.into();
            pills(&config, &known, &look, |text| {
                24.0 + 9.0 * text.len() as f64
            })
        };
        let (short, long, none) = (of("Ctrl+C"), of("Ctrl+Shift+C"), of(""));
        assert!(short[0].width == long[0].width && long[0].width == none[0].width);
        assert_eq!(long[0].face, Face::Text("Ctrl+Shift+C".into()));
        assert!(long[0].works && !none[0].works);
    }

    #[test]
    fn symbols_can_be_painted() {
        for name in [
            "Copy",
            "Paste",
            "Cut",
            "Undo",
            "Redo",
            "Select all",
            "Find",
            "Save",
            "New tab",
            "Close tab",
        ] {
            let symbol = tapdraw::symbol(symbol(name).unwrap(), 40, [0; 3]);
            let pixels = symbol.unwrap();
            assert!(pixels.data().iter().any(|part| *part > 0), "{name}");
        }
    }
}
