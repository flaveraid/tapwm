//! The settings file, and the color file next to it.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use tapui::config::{Color, Colors, Hours};

/// The built-in settings, which double as the documentation for the file.
pub const DEFAULT: &str = include_str!("../assets/lock.toml");

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub hours: Hours,
    pub colors: Colors,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
struct File {
    hours: Option<Hours>,
    colors: RawColors,
}

/// What a program such as matugen writes.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ColorFile {
    colors: RawColors,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
struct RawColors {
    piece: Option<String>,
    text: Option<String>,
    active: Option<String>,
    active_text: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        let black = [0; 3];
        let mut config = Self {
            hours: Hours::Auto,
            colors: Colors {
                piece: black,
                text: black,
                active: black,
                active_text: black,
                outline: black,
            },
        };
        let file = toml::from_str(DEFAULT).expect("the built-in settings are valid");
        config.apply(file, &mut Vec::new());
        config
    }
}

/// Read a file. Returns an empty one and adds to `problems` if something is wrong with it.
fn parse<T: for<'a> Deserialize<'a> + Default>(text: &str, problems: &mut Vec<String>) -> T {
    toml::from_str(text).unwrap_or_else(|err| {
        problems.push(err.to_string().trim_end().to_string());
        T::default()
    })
}

impl Config {
    fn apply(&mut self, file: File, problems: &mut Vec<String>) {
        self.hours = file.hours.unwrap_or(self.hours);
        apply_colors(&mut self.colors, file.colors, problems);
    }

    /// The defaults with the settings and then the color file on top, and what is wrong with
    /// them.
    pub fn parse(settings: &str, colors: &str) -> (Self, Vec<String>) {
        let mut problems = Vec::new();
        let mut config = Self::default();
        config.apply(parse(settings, &mut problems), &mut problems);
        let file: ColorFile = parse(colors, &mut problems);
        apply_colors(&mut config.colors, file.colors, &mut problems);
        (config, problems)
    }

    /// Read the settings file and the color file next to it. Missing ones are fine.
    pub fn load(path: Option<&Path>) -> (Self, Vec<String>) {
        let mut unreadable = Vec::new();
        let mut read = |path: PathBuf| {
            std::fs::read_to_string(&path).unwrap_or_else(|err| {
                if err.kind() != std::io::ErrorKind::NotFound {
                    unreadable.push(format!("{}: {err}", path.display()));
                }
                String::new()
            })
        };
        let (settings, colors) = match path {
            Some(path) => (
                read(path.to_path_buf()),
                read(path.with_file_name("colors.toml")),
            ),
            None => Default::default(),
        };
        let (config, problems) = Self::parse(&settings, &colors);
        unreadable.extend(problems);
        (config, unreadable)
    }
}

fn apply_colors(colors: &mut Colors, raw: RawColors, problems: &mut Vec<String>) {
    let all = [
        (&mut colors.piece, raw.piece),
        (&mut colors.text, raw.text),
        (&mut colors.active, raw.active),
        (&mut colors.active_text, raw.active_text),
    ];
    for (color, text) in all {
        let Some(text) = text else { continue };
        match parse_color(&text) {
            Some(new) => *color = new,
            None => problems.push(format!("{text:?} is not a color like \"#1a2b3c\"")),
        }
    }
}

fn parse_color(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#').filter(|d| d.len() == 6)?;
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

fn default_path_in(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    let base = xdg
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(Path::new(home?).join(".config")))?;
    Some(base.join("tap-lock/config.toml"))
}

/// `~/.config/tap-lock/config.toml`, or its equivalent.
pub fn default_path() -> Option<PathBuf> {
    let xdg = std::env::var_os("XDG_CONFIG_HOME");
    let home = std::env::var_os("HOME");
    default_path_in(xdg.as_deref(), home.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        let (config, problems) = Config::parse(DEFAULT, "");
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(config.hours, Hours::Auto);
        assert_ne!(config.colors.piece, [0; 3]);
        assert_ne!(config.colors.text, [0; 3]);
        assert_ne!(config.colors.active, [0; 3]);
        assert_ne!(config.colors.active_text, [0; 3]);
    }

    #[test]
    fn files_go_on_top_of_the_defaults() {
        let settings = "hours = '24'\n[colors]\ntext = '#010203'";
        let (config, problems) = Config::parse(settings, "[colors]\npiece = '#0a0b0c'");
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(config.hours, Hours::TwentyFour);
        assert_eq!(
            (config.colors.text, config.colors.piece),
            ([1, 2, 3], [10, 11, 12])
        );
        assert_eq!(config.colors.active, Config::default().colors.active);
    }

    #[test]
    fn mistakes_are_explained_and_the_rest_still_works() {
        let (config, problems) =
            Config::parse("[colors]\ntext = 'red'\npiece = '#010203'", "[colors");
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert_eq!(config.colors.piece, [1, 2, 3]);
        assert_eq!(config.colors.text, Config::default().colors.text);
        assert_eq!(Config::parse("hour = '12'", "").1.len(), 1);
    }

    #[test]
    fn default_path_uses_xdg_or_home() {
        assert_eq!(
            default_path_in(Some(OsStr::new("/tmp/xdg")), Some(OsStr::new("/home/a"))),
            Some(PathBuf::from("/tmp/xdg/tap-lock/config.toml"))
        );
        assert_eq!(
            default_path_in(Some(OsStr::new("")), Some(OsStr::new("/home/a"))),
            Some(PathBuf::from("/home/a/.config/tap-lock/config.toml"))
        );
        assert_eq!(
            default_path_in(None, Some(OsStr::new("/home/a"))),
            Some(PathBuf::from("/home/a/.config/tap-lock/config.toml"))
        );
        assert_eq!(default_path_in(None, None), None);
    }

    #[test]
    fn load_missing_file_uses_defaults() {
        let missing = Path::new("/nonexistent/tap-lock/config.toml");
        let (config, problems) = Config::load(Some(missing));
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(config, Config::default());
        assert_eq!(Config::load(None), (Config::default(), Vec::new()));
    }
}
