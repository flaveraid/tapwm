//! Finds pages and settings by what is typed.

use tapui::text::plain;

use crate::{
    bindings,
    files::Files,
    pages::{self, About, Control, Item, Kind, Off, Page, Part, Section, Target, SECTIONS},
};

/// Where a row is. Rows can have the same title in different groups.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub page: Page,
    /// The heading above the row, and its title. `None` for the page itself.
    pub row: Option<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct Found {
    pub spot: Spot,
    pub title: String,
    /// Where it is, in words.
    pub path: String,
    /// It does nothing at the moment.
    pub is_off: bool,
}

/// Something that people look for here, and where it is instead.
#[derive(Debug, Clone, PartialEq)]
pub struct Elsewhere {
    pub title: String,
    pub path: String,
}

#[derive(Debug, Default)]
pub struct Results {
    /// The best ones first.
    pub found: Vec<Found>,
    pub elsewhere: Vec<Elsewhere>,
}

/// What is in the control panel of tap-shell, with other words for it.
const IN_PANEL: [(&str, &str); 5] = [
    ("Wi-Fi", "wifi wlan network internet hotspot"),
    ("Bluetooth", "headphones pair"),
    ("Sound", "volume audio microphone speaker"),
    ("Brightness", "backlight dim"),
    ("Mobile data", "sim lte cellular roaming"),
];

/// How much it counts where a word is found.
const TITLE_OF_PAGE: f64 = 10.0;
const TITLE: f64 = 9.0;
const ABOUT_PAGE: f64 = 7.0;
const OTHER_WORDS: f64 = 6.0;
const PLACE: f64 = 4.0;
const VALUES: f64 = 3.0;
const NOTE: f64 = 2.0;

pub fn words(text: &str) -> Vec<String> {
    let text = plain(text);
    let words = text.split(|c: char| !c.is_alphanumeric());
    words
        .filter(|word| !word.is_empty())
        .map(Into::into)
        .collect()
}

/// Returns `None` if something that was asked for is not there. Each word can be the beginning
/// of one.
fn weigh(asked: &[String], texts: &[(f64, &str)]) -> Option<f64> {
    let texts: Vec<_> = texts
        .iter()
        .map(|(much, text)| (much, words(text)))
        .collect();
    let mut sum = 0.0;
    for word in asked {
        let has = |words: &[String]| words.iter().any(|known| known.starts_with(word));
        let fitting = texts.iter().filter(|(_, words)| has(words));
        sum += fitting.map(|(much, _)| **much).reduce(f64::max)?;
    }
    Some(sum / asked.len() as f64)
}

pub fn search(query: &str, files: &Files, about: &About) -> Results {
    let asked = words(query);
    if asked.is_empty() {
        return Results::default();
    }
    let mut found = Vec::new();
    for section in &SECTIONS {
        for page in section.pages {
            look_through(&asked, (section, *page), (files, about), &mut found);
        }
    }
    found.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    let is_there = !about.missing.contains(&Part::Shell);
    let elsewhere = IN_PANEL.iter().filter_map(|(title, others)| {
        weigh(&asked, &[(TITLE, title), (OTHER_WORDS, others)])?;
        let path = if is_there {
            "In the control panel of tap-shell."
        } else {
            "In the control panel of tap-shell, which is not installed."
        };
        Some(Elsewhere {
            title: title.to_string(),
            path: path.into(),
        })
    });
    Results {
        elsewhere: elsewhere.collect(),
        found: found.into_iter().map(|(_, found)| found).collect(),
    }
}

/// Add what fits on a page, and the page itself.
fn look_through(
    asked: &[String],
    (section, page): (&Section, Page),
    (files, about): (&Files, &About),
    found: &mut Vec<(f64, Found)>,
) {
    let place = [page.title(), page.words(), section.title, section.words].join(" ");
    if let Some(much) = weigh(
        asked,
        &[(TITLE_OF_PAGE, page.title()), (ABOUT_PAGE, &place)],
    ) {
        let path = match section.title {
            "" => "All programs",
            title => title,
        };
        let page = Found {
            spot: Spot { page, row: None },
            title: page.title().into(),
            path: path.into(),
            is_off: section.is_missing(&about.missing),
        };
        // It goes before settings that fit as well.
        found.push((much + 0.5, page));
    }
    let mut group = String::new();
    let mut rows: Vec<(f64, String, Found)> = Vec::new();
    for item in pages::items(page, files, about) {
        let (row, note, control, target) = match item {
            Item::Heading(title) => {
                group = title;
                continue;
            }
            Item::Row {
                title,
                note,
                control,
                target,
                ..
            } => (title, note, control, target),
            _ => continue,
        };
        let Some((title, others)) = names(&row, &control, &target) else {
            continue;
        };
        let much = weigh(
            asked,
            &[
                (TITLE, &title),
                (OTHER_WORDS, others),
                (PLACE, &place),
                (PLACE, &group),
                (VALUES, &values(&control, &target)),
                (NOTE, &note),
            ],
        );
        let Some(much) = much else { continue };
        let off = pages::off(&target, files, about);
        let path = match (&off, section.title) {
            (Some(Off::Missing(part)), _) => {
                format!("{} · {} not installed", page.title(), part.program())
            }
            (_, "") => page.title().into(),
            (_, section) => format!("{section} › {}", page.title()),
        };
        let own = Found {
            spot: Spot {
                page,
                row: Some((group.clone(), row)),
            },
            title,
            path,
            is_off: off.is_some(),
        };
        rows.push((much, group.clone(), own));
    }
    // Those with the same title are told apart by their groups.
    let titles: Vec<String> = rows.iter().map(|(_, _, own)| own.title.clone()).collect();
    for (much, group, mut own) in rows {
        if titles.iter().filter(|title| **title == own.title).count() > 1 {
            own.path = format!("{} › {group}", page.title());
        }
        found.push((much, own));
    }
}

/// What to call a row among others of all pages, and other words for it. Returns `None` for what
/// only makes sense on its page.
fn names(row: &str, control: &Control, target: &Target) -> Option<(String, &'static str)> {
    Some(match target {
        Target::Reset(_)
        | Target::GoTo(_)
        | Target::AddGesture(_)
        | Target::RegionName(_)
        | Target::RemoveRegion(_) => return None,
        Target::Setting(setting) => (row.into(), setting.words),
        Target::Gesture(slot) => match control {
            Control::Open(doing) => (format!("{doing}: {}", slot.whole_label()), ""),
            _ => return None,
        },
        Target::KeyBinding(binding) => match control {
            Control::Open(doing) => (format!("{}: {doing}", bindings::label(&binding.keys)), ""),
            _ => return None,
        },
        Target::AddKeyBinding => (
            "Add keyboard shortcut".into(),
            "keybinding hotkey volume media",
        ),
        Target::AddTo(list, _) => (list.add.into(), list.words),
        Target::AddStartup => ("Add startup program".into(), "autostart login boot"),
        Target::AddShortcut(_) => (row.into(), "custom keys hotkey"),
        Target::Colors => (row.into(), "matugen dynamic accent"),
        Target::Style => (row.into(), "mode night"),
        Target::WallpaperFolder => (row.into(), "directory path wallpapers browse"),
        Target::Profile(_) => (row.into(), "battery energy speed"),
        _ => (row.into(), ""),
    })
}

/// What it is set to, and what else there is to choose.
fn values(control: &Control, target: &Target) -> String {
    match (control, target) {
        (Control::Choice { labels, .. }, _) => labels.join(" "),
        (Control::Open(value), Target::Setting(setting)) => {
            let mut all = value.clone();
            if let Kind::Program(programs) = setting.kind {
                for program in programs {
                    all.push(' ');
                    all.push_str(program.title);
                }
            }
            all
        }
        (Control::Open(value), _) => value.clone(),
        (_, Target::AddTo(_, others)) => {
            let titles: Vec<&str> = others.iter().map(|(title, _)| title.as_str()).collect();
            titles.join(" ")
        }
        _ => String::new(),
    }
}

/// Cut a text into pieces, and tell which of them were asked for.
pub fn pieces(text: &str, asked: &[String]) -> Vec<(String, bool)> {
    let mut pieces: Vec<(String, bool)> = Vec::new();
    let mut add = |text: &str, is_asked: bool| match pieces.last_mut() {
        Some((last, known)) if *known == is_asked => last.push_str(text),
        _ if text.is_empty() => {}
        _ => pieces.push((text.into(), is_asked)),
    };
    for part in text.split_inclusive(|c: char| !c.is_alphanumeric()) {
        let word = plain(part);
        let fitting = asked.iter().filter(|asked| word.starts_with(*asked));
        let count = fitting.map(|asked| asked.chars().count()).max();
        let end = part.char_indices().nth(count.unwrap_or(0));
        let (start, rest) = part.split_at(end.map_or(part.len(), |(at, _)| at));
        add(start, true);
        add(rest, false);
    }
    pieces
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn results(query: &str, missing: &[Part]) -> Results {
        let about = About {
            missing: missing.into(),
            ..About::default()
        };
        search(query, &Files::new(Path::new("/nowhere")), &about)
    }

    fn titles(query: &str) -> Vec<String> {
        let found = results(query, &[]).found.into_iter();
        found.map(|found| found.title).collect()
    }

    #[test]
    fn words_that_people_use_find_the_setting() {
        for (query, wanted) in [
            ("osk", "Typing"),
            ("lock", "Locking"),
            ("GERMAN", "Add language"),
            ("deuts", "Add language"),
            ("keyboard height", "Height"),
            ("dark", "Theme"),
            ("autostart", "Add startup program"),
            ("scroll wind", "Scroll windows: 3-finger swipe left"),
        ] {
            let titles = titles(query);
            let at = titles.iter().position(|title| title == wanted);
            assert!(at.is_some_and(|at| at < 4), "{query}: {titles:?}");
        }
        assert_eq!(titles("zzz"), [""; 0]);
        assert_eq!(titles(" - "), [""; 0]);
        // Every word has to fit.
        assert_eq!(titles("keyboard zzz"), [""; 0]);
    }

    #[test]
    fn what_is_in_the_panel_is_not_here() {
        for query in ["wifi", "wi-fi", "Wi"] {
            let elsewhere = results(query, &[]).elsewhere;
            assert_eq!(elsewhere[0].title, "Wi-Fi");
        }
        let elsewhere = results("volume", &[Part::Shell]).elsewhere;
        assert!(elsewhere[0].path.ends_with("not installed."));
    }

    #[test]
    fn what_cannot_be_used_says_what_it_needs() {
        let results = results("suggestions", &[Part::Tapboard]);
        let found = &results.found[0];
        assert!(found.is_off);
        assert_eq!(found.path, "Typing · tapboard not installed");
    }

    #[test]
    fn rows_can_be_told_apart() {
        let mut all: Vec<(String, String)> = Vec::new();
        for query in ["o", "s", "a", "c", "t"] {
            all.clear();
            for found in results(query, &[]).found {
                let own = (found.title, found.path);
                assert!(!all.contains(&own), "{own:?}");
                all.push(own);
            }
        }
    }

    #[test]
    fn what_was_asked_for_stands_out() {
        let asked = words("key ho");
        let pieces = |text: &str| -> Vec<(String, bool)> { super::pieces(text, &asked) };
        let own = |text: &str, is_asked| (text.to_string(), is_asked);
        assert_eq!(
            pieces("Hold keys, monkey"),
            [
                own("Ho", true),
                own("ld ", false),
                own("key", true),
                own("s, monkey", false),
            ]
        );
        assert_eq!(pieces(""), []);
    }
}
