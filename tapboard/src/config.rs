//! The settings file.

use std::{
    error::Error,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde::Deserialize;
use toml_edit::{DocumentMut, Item};

use crate::layout::{Action, Layout, Layouts};

/// The built-in settings, which double as the documentation for the file.
pub const DEFAULT: &str = include_str!("../assets/config.toml");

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
    pub theme: Theme,
    /// The dark ones.
    pub colors: Colors,
    pub light_colors: Colors,
    pub layouts: Layouts,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct File {
    height: Option<u32>,
    side_margin: Option<u32>,
    split: Option<bool>,
    split_width: Option<u32>,
    split_over_windows: Option<bool>,
    theme: Option<Theme>,
    #[serde(default)]
    colors: RawColors,
    #[serde(default)]
    light_colors: RawColors,
    #[serde(default)]
    layout: RawLayout,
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
        let mut all = |defaults: RawColors, user: RawColors| {
            let mut colors = Colors::default();
            colors.apply(defaults, &mut problems);
            colors.apply(user, &mut problems);
            colors
        };
        let colors = all(defaults.colors, file.colors);
        let light_colors = all(defaults.light_colors, file.light_colors);
        type Rows = Option<Vec<String>>;
        type Parse = fn(&[String]) -> Result<Layout, String>;
        let mut layout = |parse: Parse, default: Rows, user: Rows| {
            user.and_then(|rows| parse(&rows).map_err(|err| problems.push(err)).ok())
                .unwrap_or_else(|| {
                    parse(&default.unwrap_or_default()).expect("the built-in layouts are valid")
                })
        };
        let (default, user) = (defaults.layout, file.layout);
        let layouts = Layouts {
            letters: layout(Layout::parse, default.letters, user.letters),
            symbols: layout(Layout::parse, default.symbols, user.symbols),
            split_letters: layout(
                Layout::parse_split,
                default.split_letters,
                user.split_letters,
            ),
            split_symbols: layout(
                Layout::parse_split,
                default.split_symbols,
                user.split_symbols,
            ),
        };
        let switches = |layout: &Layout| layout.keys.iter().any(|k| k.action == Action::Symbols);
        for (letters, symbols) in [
            (&layouts.letters, &layouts.symbols),
            (&layouts.split_letters, &layouts.split_symbols),
        ] {
            if switches(letters) && !switches(symbols) {
                problems.push("there is no \"symbols\" key to get back from the symbols".into());
            }
        }
        let config = Self {
            height: height.unwrap_or(300),
            side_margin: side_margin.unwrap_or(0),
            split: file.split.or(defaults.split).unwrap_or_default(),
            split_width: split_width.unwrap_or(470),
            split_over_windows: file
                .split_over_windows
                .or(defaults.split_over_windows)
                .unwrap_or_default(),
            theme: file.theme.or(defaults.theme).unwrap_or_default(),
            colors,
            light_colors,
            layouts,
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
        let (mut config, new) = Self::parse(&settings);
        add(path, new);
        add(&color_path, config.apply_colors(&colors));
        (config, problems)
    }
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

/// Remember in the settings file whether the keyboard is split. The rest of the file stays as it
/// is, and one with mistakes is left alone.
pub fn save_split(path: &Path, split: bool) -> Result<(), Box<dyn Error>> {
    let text = match fs::read_to_string(path) {
        Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
        text => text?,
    };
    let mut doc: DocumentMut = text.parse()?;
    let mut value = toml_edit::Value::from(split);
    if let Some(old) = doc.get("split").and_then(Item::as_value) {
        // With the comment behind it.
        *value.decor_mut() = old.decor().clone();
    }
    doc["split"] = Item::Value(value);

    // It can be a link to somewhere else. The file is replaced as a whole, so that nobody reads
    // half of it.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = path.parent().ok_or("the settings file has no folder")?;
    fs::create_dir_all(dir)?;
    let new = dir.join(format!(".tapboard-{}", std::process::id()));
    let written = fs::write(&new, doc.to_string()).and_then(|()| {
        if let Ok(about) = fs::metadata(&path) {
            fs::set_permissions(&new, about.permissions())?;
        }
        fs::rename(&new, &path)
    });
    if written.is_err() {
        let _ = fs::remove_file(&new);
    }
    Ok(written?)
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
        let all = &config.layouts;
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
        assert_eq!(Config::parse("layout.symbols = ['a']").1.len(), 1);
    }

    #[test]
    fn splitting_is_remembered_and_the_file_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tapboard/config.toml");
        save_split(&path, true).unwrap();
        assert!(Config::load(Some(&path)).0.split);

        fs::write(
            &path,
            "# Mine\nsplit = true # thumbs\n[colors]\nkey = '#010203'",
        )
        .unwrap();
        save_split(&path, false).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let wanted = "# Mine\nsplit = false # thumbs\n[colors]\nkey = '#010203'";
        assert_eq!(text.trim_end(), wanted);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);

        fs::write(&path, "split =").unwrap();
        assert!(save_split(&path, true).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "split =");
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
