//! The settings file.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use serde::Deserialize;

use crate::{
    characters::{capital, Characters},
    languages::{self, Language, ENGLISH},
    layout::{character, fill_in, have_letters_of_language, Action, Layout, Layouts},
};

/// The built-in settings, which double as the documentation for the file.
pub const DEFAULT: &str = include_str!("../assets/config.toml");

/// The folder next to the settings file with layouts of one's own.
pub const LAYOUTS: &str = "layouts";

/// Blue, green, red and unused, as the screen wants it.
pub type Color = [u8; 4];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Colors {
    pub key: Color,
    pub active: Color,
    pub text: Color,
    /// These are made from the ones above if they are not set.
    pub background: Option<Color>,
    pub special: Option<Color>,
    pub pressed: Option<Color>,
    /// On keys with these colors, if it is not the same.
    pub special_text: Option<Color>,
    pub pressed_text: Option<Color>,
    pub active_text: Option<Color>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    /// Like the desktop.
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub height: u32,
    /// Empty space at the left and at the right of the keys.
    pub side_margin: u32,
    /// Two halves for thumbs.
    pub split: bool,
    /// How wide the keys of each half are.
    pub split_width: u32,
    /// Windows reach behind and between the halves.
    pub split_over_windows: bool,
    /// Holding a key offers other characters.
    pub hold_keys: bool,
    /// For how long to hold it.
    pub hold_delay: Duration,
    /// Sliding on Space moves the cursor.
    pub slide_on_space: bool,
    pub theme: Theme,
    /// The dark ones.
    pub colors: Colors,
    pub light_colors: Colors,
    /// One for each language, and at least one.
    pub layouts: Vec<Layouts>,
    /// Which of them to show.
    pub layout_in_use: usize,
    /// Show words that go with what is typed.
    pub suggestions: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct File {
    height: Option<u32>,
    side_margin: Option<u32>,
    split: Option<bool>,
    split_width: Option<u32>,
    split_over_windows: Option<bool>,
    hold_keys: Option<bool>,
    hold_delay: Option<u32>,
    slide_on_space: Option<bool>,
    theme: Option<Theme>,
    layouts: Option<Vec<String>>,
    layout_in_use: Option<String>,
    suggestions: Option<bool>,
    #[serde(default)]
    colors: RawColors,
    #[serde(default)]
    light_colors: RawColors,
    #[serde(default)]
    layout: RawLayout,
    /// By key, with spaces between the characters.
    #[serde(default)]
    hold: BTreeMap<String, String>,
}

/// What a program such as matugen writes.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct ColorFile {
    #[serde(default)]
    colors: RawColors,
    #[serde(default)]
    light_colors: RawColors,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawColors {
    background: Option<String>,
    key: Option<String>,
    special: Option<String>,
    pressed: Option<String>,
    active: Option<String>,
    text: Option<String>,
    special_text: Option<String>,
    pressed_text: Option<String>,
    active_text: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawLayout {
    letters: Option<Vec<String>>,
    symbols: Option<Vec<String>>,
    split_letters: Option<Vec<String>>,
    split_symbols: Option<Vec<String>>,
}

impl Default for Config {
    fn default() -> Self {
        Self::parse("").0
    }
}

impl Config {
    /// The defaults with a user's file on top, and anything wrong with the
    /// file. Bad entries keep their default, so there is always a keyboard.
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        Self::parse_with(text, None)
    }

    /// The same with the user's folder for layouts.
    fn parse_with(text: &str, folder: Option<&Path>) -> (Self, Vec<String>) {
        let mut problems = Vec::new();
        let defaults: File = toml::from_str(DEFAULT).expect("the built-in settings are valid");
        let file: File = toml::from_str(text).unwrap_or_else(|err| {
            problems.push(err.to_string().trim_end().to_string());
            File::default()
        });

        let height = match file.height {
            Some(height) if !(100..=2000).contains(&height) => {
                problems.push(format!("height must be from 100 to 2000, not {height}"));
                defaults.height
            }
            height => height.or(defaults.height),
        };
        let side_margin = match file.side_margin {
            Some(margin) if margin > 1000 => {
                problems.push(format!("side-margin must be from 0 to 1000, not {margin}"));
                defaults.side_margin
            }
            margin => margin.or(defaults.side_margin),
        };
        let split_width = match file.split_width {
            Some(width) if !(200..=1000).contains(&width) => {
                problems.push(format!("split-width must be from 200 to 1000, not {width}"));
                defaults.split_width
            }
            width => width.or(defaults.split_width),
        };
        let hold_delay = match file.hold_delay {
            Some(delay) if !(150..=2000).contains(&delay) => {
                problems.push(format!("hold-delay must be from 150 to 2000, not {delay}"));
                defaults.hold_delay
            }
            delay => delay.or(defaults.hold_delay),
        };
        let mut all = |defaults: RawColors, user: RawColors| {
            let mut colors = Colors::default();
            colors.apply(defaults, &mut problems);
            colors.apply(user, &mut problems);
            colors
        };
        let colors = all(defaults.colors, file.colors);
        let light_colors = all(defaults.light_colors, file.light_colors);
        let mut languages = Vec::new();
        for id in file.layouts.unwrap_or(defaults.layouts.unwrap_or_default()) {
            match languages::load(&id, folder) {
                Ok(language) => languages.push(language),
                Err(problem) => problems.push(problem),
            }
        }
        if languages.is_empty() {
            let english = languages::load(ENGLISH, None).expect("the built-in layouts are valid");
            languages.push(english);
        }
        let layout_in_use = file.layout_in_use.or(defaults.layout_in_use);
        let layout_in_use = languages
            .iter()
            .position(|language| Some(&language.id) == layout_in_use.as_ref())
            .unwrap_or(0);
        let settings = LayoutSettings {
            defaults: defaults.layout,
            user: file.layout,
            default_hold: parse_hold(defaults.hold, &mut problems),
            user_hold: parse_hold(file.hold, &mut problems),
            has_others: languages.len() > 1,
        };
        let layouts: Vec<_> = languages
            .iter()
            .map(|language| settings.lay_out(language, &mut problems))
            .collect();
        // The languages share some of their mistakes.
        let mut known = HashSet::new();
        problems.retain(|problem| known.insert(problem.clone()));
        let config = Self {
            height: height.unwrap_or(300),
            side_margin: side_margin.unwrap_or(0),
            split: file.split.or(defaults.split).unwrap_or_default(),
            split_width: split_width.unwrap_or(470),
            split_over_windows: file
                .split_over_windows
                .or(defaults.split_over_windows)
                .unwrap_or_default(),
            hold_keys: file.hold_keys.or(defaults.hold_keys).unwrap_or_default(),
            hold_delay: Duration::from_millis(hold_delay.unwrap_or(400).into()),
            slide_on_space: file
                .slide_on_space
                .or(defaults.slide_on_space)
                .unwrap_or_default(),
            theme: file.theme.or(defaults.theme).unwrap_or_default(),
            colors,
            light_colors,
            layouts,
            layout_in_use,
            suggestions: file
                .suggestions
                .or(defaults.suggestions)
                .unwrap_or_default(),
        };
        (config, problems)
    }

    /// Put the colors from a color file on top. Returns anything wrong with it.
    fn apply_colors(&mut self, text: &str) -> Vec<String> {
        let mut problems = Vec::new();
        match toml::from_str::<ColorFile>(text) {
            Ok(file) => {
                self.colors.apply(file.colors, &mut problems);
                self.light_colors.apply(file.light_colors, &mut problems);
            }
            Err(err) => problems.push(err.to_string().trim_end().to_string()),
        }
        problems
    }

    /// Read the settings file and the color file next to it. What is missing keeps the
    /// defaults.
    pub fn load(path: Option<&Path>) -> (Self, Vec<String>) {
        let Some(path) = path else {
            return Self::parse("");
        };
        let mut problems = Vec::new();
        let mut read = |path: &Path| {
            std::fs::read_to_string(path).unwrap_or_else(|err| {
                if err.kind() != std::io::ErrorKind::NotFound {
                    problems.push(format!("{}: {err}", path.display()));
                }
                String::new()
            })
        };
        let color_path = color_path(path);
        let (settings, colors) = (read(path), read(&color_path));
        let mut add = |path: &Path, new: Vec<String>| {
            problems.extend(new.iter().map(|new| format!("{}: {new}", path.display())));
        };
        let (mut config, new) = Self::parse_with(
            &settings,
            path.parent().map(|dir| dir.join(LAYOUTS)).as_deref(),
        );
        add(path, new);
        add(&color_path, config.apply_colors(&colors));
        (config, problems)
    }
}

type More = BTreeMap<String, Vec<char>>;

/// What the settings say about the keys, for every language.
struct LayoutSettings {
    defaults: RawLayout,
    user: RawLayout,
    default_hold: More,
    user_hold: More,
    /// There is more than one language to choose from.
    has_others: bool,
}

impl LayoutSettings {
    fn lay_out(&self, language: &Language, problems: &mut Vec<String>) -> Layouts {
        let (defaults, user) = (&self.defaults, &self.user);
        type Rows = Option<Vec<String>>;
        let mut layout = |default: &Rows, user: &Rows, is_split: bool, has_letters: bool| {
            let parse = |rows: &[String]| {
                let rows = fill_in(rows, &language.rows, is_split, self.has_others);
                if is_split {
                    Layout::parse_split(&rows)
                } else {
                    Layout::parse(&rows)
                }
            };
            // Rows that name every letter are those of one language.
            let fits = |rows: &&Vec<String>| {
                !has_letters || language.id == ENGLISH || have_letters_of_language(rows)
            };
            let mut layout = user
                .as_ref()
                .filter(fits)
                .and_then(|rows| parse(rows).map_err(|err| problems.push(err)).ok())
                .or_else(|| {
                    let parsed = parse(default.as_deref().unwrap_or_default());
                    parsed.map_err(|err| problems.push(err)).ok()
                })
                .unwrap_or_else(|| self.english_letters(is_split));
            if self.has_others {
                layout.label_space(&language.name);
            }
            layout
        };
        let mut layouts = Layouts {
            id: language.id.clone(),
            letters: layout(&defaults.letters, &user.letters, false, true),
            symbols: layout(&defaults.symbols, &user.symbols, false, false),
            split_letters: layout(&defaults.split_letters, &user.split_letters, true, true),
            split_symbols: layout(&defaults.split_symbols, &user.split_symbols, true, false),
            shortcut_letters: None,
            characters: Characters::new([]),
            space_before: language.space_before.clone(),
            words: language.words.clone(),
        };
        let has_key = |c: char| layouts.letters.find(&c.to_string()).is_some();
        if !('a'..='z').all(has_key) {
            layouts.shortcut_letters = Some([false, true].map(|split| self.english_letters(split)));
        }
        self.add_characters(&mut layouts, language, problems);
        let switches = |layout: &Layout| layout.keys.iter().any(|k| k.action == Action::Symbols);
        for (letters, symbols) in [
            (&layouts.letters, &layouts.symbols),
            (&layouts.split_letters, &layouts.split_symbols),
        ] {
            if switches(letters) && !switches(symbols) {
                problems.push("there is no \"symbols\" key to get back from the symbols".into());
            }
        }
        layouts
    }

    fn english_letters(&self, is_split: bool) -> Layout {
        let english = languages::load(ENGLISH, None).expect("the built-in layouts are valid");
        let fill = |rows: &Option<Vec<String>>| {
            let rows = rows.as_deref().unwrap_or_default();
            fill_in(rows, &english.rows, is_split, self.has_others)
        };
        let layout = if is_split {
            Layout::parse_split(&fill(&self.defaults.split_letters))
        } else {
            Layout::parse(&fill(&self.defaults.letters))
        };
        layout.expect("the built-in layouts are valid")
    }

    /// Give the keys what they offer, and all characters a place in the keymap.
    fn add_characters(
        &self,
        layouts: &mut Layouts,
        language: &Language,
        problems: &mut Vec<String>,
    ) {
        let mut more = self.default_hold.clone();
        for (key, mut first) in parse_hold(language.hold.clone(), problems) {
            let others = more.entry(key).or_default();
            others.retain(|c| !first.contains(c));
            first.append(others);
            *others = first;
        }
        more.extend(self.user_hold.clone());

        let mut needed = Vec::new();
        for key in layouts.all_mut().into_iter().flat_map(|l| &mut l.keys) {
            if let Action::Character { plain, shifted } = key.action {
                needed.extend([plain, shifted]);
                key.more = more.get(&key.name).cloned().unwrap_or_default();
            }
        }
        // The keys themselves come first, in case that there is not enough room.
        let offered = layouts
            .all_mut()
            .map(|l| l.keys.iter().flat_map(|k| &k.more));
        let both = |c: &char| [*c, capital(*c)];
        needed.extend(
            offered
                .into_iter()
                .flatten()
                .flat_map(both)
                .collect::<Vec<_>>(),
        );
        let characters = Characters::new(needed);
        let mut left_out = Vec::new();
        for key in layouts.all_mut().into_iter().flat_map(|l| &mut l.keys) {
            key.more.retain(|c| {
                let is_there = both(c).iter().all(|c| characters.stroke(*c).is_some());
                if !is_there && !left_out.contains(c) {
                    left_out.push(*c);
                }
                is_there
            });
        }
        if !left_out.is_empty() {
            let left_out: Vec<_> = left_out.iter().map(char::to_string).collect();
            problems.push(format!(
                "hold: that is too much for one keyboard, so these are left out: {}",
                left_out.join(" ")
            ));
        }
        layouts.characters = characters;
    }
}

/// What holding each key offers, without the entries that are wrong.
fn parse_hold(raw: BTreeMap<String, String>, problems: &mut Vec<String>) -> More {
    let mut more = More::new();
    for (key, text) in raw {
        if character(&key).is_none() {
            problems.push(format!("hold: {key:?} is not a character on a key"));
            continue;
        }
        match text.split_whitespace().map(character).collect() {
            Some(characters) => {
                more.insert(key, characters);
            }
            None => problems.push(format!(
                "hold: {text:?} needs a space between all characters"
            )),
        }
    }
    more
}

/// `part` is how much of `b` there is, from 0 to 1.
pub(crate) fn mix(a: Color, b: Color, part: f64) -> Color {
    std::array::from_fn(|i| {
        let (a, b) = (f64::from(a[i]), f64::from(b[i]));
        (a + (b - a) * part.clamp(0.0, 1.0)).round() as u8
    })
}

/// The colors that are not set are made in the same way as in tap-shell, so that both look alike.
impl Colors {
    /// Further away from the text than the keys are.
    pub fn background(&self) -> Color {
        let sum = |color: Color| color.iter().map(|part| u32::from(*part)).sum::<u32>();
        let (away, part) = if sum(self.text) > sum(self.key) {
            ([0, 0, 0, 255], 0.35)
        } else {
            // Light keys are close to white, so they need more to stand out.
            ([255; 4], 0.7)
        };
        self.background.unwrap_or_else(|| mix(self.key, away, part))
    }

    pub fn special(&self) -> Color {
        self.special
            .unwrap_or_else(|| mix(self.background(), self.key, 0.5))
    }

    pub fn pressed(&self) -> Color {
        self.pressed
            .unwrap_or_else(|| mix(self.key, self.active, 0.32))
    }

    fn apply(&mut self, raw: RawColors, problems: &mut Vec<String>) {
        let mut read = |text: Option<String>| {
            let text = text?;
            let color = parse_color(&text);
            if color.is_none() {
                problems.push(format!("{text:?} is not a color like \"#1a2b3c\""));
            }
            color
        };
        if raw.active.is_some() {
            // The text that goes with the old one may not be readable on this one.
            self.active_text = None;
        }
        let colors = [
            (&mut self.key, raw.key),
            (&mut self.active, raw.active),
            (&mut self.text, raw.text),
        ];
        for (color, text) in colors {
            *color = read(text).unwrap_or(*color);
        }
        let others = [
            (&mut self.background, raw.background),
            (&mut self.special, raw.special),
            (&mut self.pressed, raw.pressed),
            (&mut self.special_text, raw.special_text),
            (&mut self.pressed_text, raw.pressed_text),
            (&mut self.active_text, raw.active_text),
        ];
        for (color, text) in others {
            *color = read(text).or(*color);
        }
    }
}

/// The color file that belongs to a settings file.
fn color_path(settings: &Path) -> PathBuf {
    settings.with_file_name("colors.toml")
}

/// Notices when a settings file or its color file changes.
#[derive(Debug)]
pub struct Watch {
    paths: [PathBuf; 2],
    versions: [Version; 2],
}

/// When a file was written, and its size. Missing files have none.
type Version = Option<(SystemTime, u64)>;

impl Watch {
    /// Start with the files as they are now.
    pub fn new(settings: &Path) -> Self {
        let paths = [settings.to_path_buf(), color_path(settings)];
        let versions = versions(&paths);
        Self { paths, versions }
    }

    /// The settings as they are now.
    pub fn now(&self) -> Config {
        Config::load(Some(&self.paths[0])).0
    }

    /// The files to watch.
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    pub fn settings_file(&self) -> &Path {
        &self.paths[0]
    }

    /// The new settings, if a file changed since the last call.
    pub fn poll(&mut self) -> Option<(Config, Vec<String>)> {
        let versions = versions(&self.paths);
        if versions == self.versions {
            return None;
        }
        self.versions = versions;
        Some(Config::load(Some(&self.paths[0])))
    }
}

fn versions(paths: &[PathBuf; 2]) -> [Version; 2] {
    paths.each_ref().map(|path| {
        let about = std::fs::metadata(path).ok()?;
        Some((about.modified().ok()?, about.len()))
    })
}

fn parse_color(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#').filter(|d| d.len() == 6)?;
    let value = u32::from_str_radix(digits, 16).ok()?;
    Some((value | 0xff00_0000).to_le_bytes())
}

/// `~/.config/tapboard/config.toml`, or its equivalent.
pub fn default_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(Path::new(&std::env::var_os("HOME")?).join(".config")))?;
    Some(base.join("tapboard/config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_have_every_printable_character() {
        let (config, problems) = Config::parse(DEFAULT);
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(config, Config::default());
        let all = &config.layouts[0];
        for layouts in [
            [&all.letters, &all.symbols],
            [&all.split_letters, &all.split_symbols],
        ] {
            let shown = |c: char| {
                let label = c.to_string();
                layouts
                    .iter()
                    .flat_map(|l| &l.keys)
                    .any(|k| k.label(false) == label || k.label(true) == label)
            };
            let missing: Vec<char> = ('!'..='~').filter(|c| !shown(*c)).collect();
            assert_eq!(missing, Vec::<char>::new());
            // Each side has all it takes to get around.
            for name in [
                "shift",
                "split",
                "hide",
                "symbols",
                "enter",
                "backspace",
                "space",
            ] {
                assert!(layouts.iter().all(|l| l.find(name).is_some()), "{name}");
            }
        }
    }

    #[test]
    fn dark_and_light_have_their_own_colors() {
        let (config, problems) = Config::parse("theme = 'light'\n[light-colors]\ntext = '#010203'");
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(config.theme, Theme::Light);
        assert_eq!(config.light_colors.text, [3, 2, 1, 255]);
        let defaults = Config::default();
        assert_eq!(defaults.theme, Theme::Auto);
        assert_eq!(config.colors, defaults.colors);
        assert_eq!(config.light_colors.key, defaults.light_colors.key);
        assert_ne!(defaults.light_colors.key, defaults.colors.key);
    }

    #[test]
    fn colors_that_are_not_set_go_with_the_others() {
        let colors = |text: &str| Config::parse(text).0.colors;
        // As the panel of tap-shell has it.
        assert_eq!(colors("").background(), [0x25, 0x21, 0x25, 255]);
        let light = Config::default().light_colors;
        assert!(light.background()[0] > light.key[0]);
        assert_eq!(
            colors("colors.special = '#010203'").special(),
            [3, 2, 1, 255]
        );
        // Text that was made for another color could be unreadable.
        assert!(colors("").active_text.is_some());
        assert_eq!(colors("colors.active = '#010203'").active_text, None);
    }

    #[test]
    fn mistakes_are_explained_and_the_rest_still_works() {
        let (config, problems) = Config::parse(
            "height = 5\ncolors.key = 'red'\ncolors.text = '#010203'\nlayout.letters = ['a bb']",
        );
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert_eq!(config.colors.text, [3, 2, 1, 255]);
        assert_eq!(config.light_colors, Config::default().light_colors);
        assert_eq!(config.layouts, Config::default().layouts);
        assert_eq!(config.height, 300);
        assert_eq!(config.side_margin, 30);
        assert_eq!(Config::parse("side-margin = 0").0.side_margin, 0);
        let (config, problems) = Config::parse("side-margin = 1001");
        assert_eq!((config.side_margin, problems.len()), (30, 1));
        assert_eq!(Config::parse("heigth = 5").1.len(), 1);
        let (config, problems) = Config::parse("hold-delay = 1");
        assert_eq!((config.hold_delay.as_millis(), problems.len()), (400, 1));
        assert_eq!(Config::parse("layout.symbols = ['a']").1.len(), 1);
    }

    #[test]
    fn every_language_can_be_typed() {
        for (id, name) in languages::all(None) {
            let text = format!("layouts = ['{id}', 'en']");
            let (config, problems) = Config::parse(&text);
            assert_eq!(problems, Vec::<String>::new(), "{id}");
            let mut layouts = config.layouts.into_iter().next().unwrap();
            assert_eq!(layouts.letters.find("space").unwrap().label(false), name);
            let is_latin = layouts.shortcut_letters.is_none();
            assert_eq!(is_latin, !["ru", "uk", "el"].contains(&&*id), "{id}");
            // Both forms have the same letters.
            let letters = |layout: &Layout| {
                let mut letters: Vec<_> = layout.keys.iter().map(|k| k.name.clone()).collect();
                letters.retain(|name| character(name).is_some_and(char::is_alphabetic));
                letters.sort();
                letters
            };
            assert_eq!(
                letters(&layouts.letters),
                letters(&layouts.split_letters),
                "{id}"
            );
            let mut reached = String::new();
            for key in layouts.all_mut().into_iter().flat_map(|l| &l.keys) {
                if let Action::Character { plain, shifted } = key.action {
                    reached.extend([plain, shifted]);
                    reached.extend(&key.more);
                    reached.extend(key.more.iter().map(|c| capital(*c)));
                }
            }
            for c in reached.chars() {
                assert!(layouts.characters.stroke(c).is_some(), "{id}: {c}");
            }
            let words = &layouts.words.as_ref().unwrap().0;
            let missing: Vec<_> = words
                .chars()
                .filter(|c| *c != '\n' && !reached.contains(*c))
                .collect();
            assert_eq!(missing, Vec::<char>::new(), "{id}");
        }
    }

    #[test]
    fn layouts_are_chosen_and_changed() {
        let ids = |config: &Config| -> Vec<_> {
            config
                .layouts
                .iter()
                .map(|layouts| layouts.id.clone())
                .collect()
        };
        let (config, problems) = Config::parse("layouts = ['de', 'ru']\nlayout-in-use = 'ru'");
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(
            (ids(&config), config.layout_in_use),
            (vec!["de".into(), "ru".into()], 1)
        );
        let german = &config.layouts[0].letters;
        assert!(german.find("ü").is_some() && german.find("next-layout").is_some());
        assert_eq!(german.find("a").unwrap().more[..2], ['@', 'á']);
        // One has nothing to change to.
        let french = Config::parse("layouts = ['fr']\nlayout-in-use = 'ru'").0;
        assert_eq!(french.layout_in_use, 0);
        let letters = &french.layouts[0].letters;
        assert!(letters.find("next-layout").is_none());
        assert_eq!(letters.find("space").unwrap().label(false), "");
        assert_eq!(letters.find("a").unwrap().more[..3], ['à', 'â', 'æ']);

        // Letters of one's own from before there were others are for English.
        let own = "layouts = ['en', 'de']\nlayout.letters = ['a b space']";
        let (config, problems) = Config::parse(own);
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(config.layouts[0].letters.keys.len(), 4);
        assert!(config.layouts[1].letters.find("ü").is_some());
        let own = "layouts = ['de']\nlayout.letters = ['row1 row2 row3 space']";
        assert_eq!(Config::parse(own).0.layouts[0].letters.keys.len(), 34);

        for wrong in ["layouts = []", "layouts = ['xx']", "layouts = ['xx', 'en']"] {
            assert_eq!(ids(&Config::parse(wrong).0), ["en"], "{wrong}");
        }
        assert_eq!(Config::parse("layouts = ['xx']").1.len(), 1);
    }

    #[test]
    fn layouts_of_ones_own_are_next_to_the_settings() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        std::fs::create_dir(dir.path().join("layouts")).unwrap();
        write("config.toml", "layouts = ['mine', 'broken']");
        write(
            "layouts/mine.toml",
            "name = 'Mine'\nrows = ['a gap b', 'c gap d', 'e gap f']",
        );
        write(
            "layouts/broken.toml",
            "name = 'Broken'\nrows = ['a bb gap c', 'd gap e', 'f gap g']",
        );
        let (config, problems) = Config::load(Some(&dir.path().join("config.toml")));
        assert!(config.layouts[0].letters.find("f").is_some());
        // There is always something to type with.
        assert!(config.layouts[1].letters.find("z").is_some());
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("bb"), "{problems:?}");
    }

    #[test]
    fn keys_can_offer_other_characters() {
        let more = |config: &Config, name: &str| -> String {
            let key = config.layouts[0].letters.find(name).unwrap();
            key.more.iter().collect()
        };
        let defaults = Config::default();
        assert!(more(&defaults, "e").contains('é'));
        let (config, problems) = Config::parse("[hold]\na = ''\ns = 'ш $'\n'1' = '¹'");
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(["a", "s", "1"].map(|k| more(&config, k)), ["", "ш$", "¹"]);
        assert_eq!(more(&config, "e"), more(&defaults, "e"));
        let characters = &config.layouts[0].characters;
        assert!(['ш', 'Ш'].iter().all(|c| characters.stroke(*c).is_some()));

        let many: Vec<_> = ('一'..='龥').take(200).map(String::from).collect();
        for (wrong, about) in [
            ("a = 'àá'", "space"),
            ("enter = 'x'", "enter"),
            (&format!("a = '{}'", many.join(" ")), "left out"),
        ] {
            let (config, problems) = Config::parse(&format!("[hold]\n{wrong}"));
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(problems[0].contains(about), "{problems:?}");
            // Whatever is offered can be typed.
            let characters = &config.layouts[0].characters;
            let mut offered = config.layouts[0].letters.keys.iter().flat_map(|k| &k.more);
            assert!(offered.all(|c| characters.stroke(*c).is_some()));
        }
    }

    #[test]
    fn a_color_file_goes_on_top_and_changes_are_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        write("config.toml", "[colors]\nkey = '#010203'\ntext = '#040506'");
        let mut watch = Watch::new(&path);
        assert!(watch.poll().is_none());

        write(
            "colors.toml",
            "[colors]\nkey = '#070809'\n[light-colors]\nkey = '#0a0b0c'",
        );
        let (config, problems) = watch.poll().unwrap();
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(config.colors.key, [9, 8, 7, 255]);
        assert_eq!(config.colors.text, [6, 5, 4, 255]);
        assert_eq!(config.light_colors.key, [12, 11, 10, 255]);
        assert!(watch.poll().is_none());

        // Half a file, or one with other settings, changes nothing.
        write("colors.toml", "[colors]\nkey = '#07");
        let (config, problems) = watch.poll().unwrap();
        assert_eq!((config.colors.key, problems.len()), ([3, 2, 1, 255], 1));
        std::fs::remove_file(dir.path().join("colors.toml")).unwrap();
        assert_eq!(watch.poll().unwrap().1, Vec::<String>::new());
    }

    #[test]
    fn the_matugen_template_leaves_no_color_from_elsewhere() {
        let text: String = include_str!("../../assets/matugen/tapboard.toml")
            .split("{{")
            .map(|part| {
                part.split_once("}}")
                    .map_or(part.into(), |(_, rest)| format!("#010101{rest}"))
            })
            .collect();
        let mut config = Config::default();
        assert_eq!(config.apply_colors(&text), Vec::<String>::new());
        let one = [1, 1, 1, 255];
        let all = Colors {
            key: one,
            active: one,
            text: one,
            active_text: Some(one),
            ..Colors::default()
        };
        assert_eq!((&config.colors, &config.light_colors), (&all, &all));
    }
}
