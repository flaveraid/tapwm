//! The settings file.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::layout::{Action, Layout};

/// The built-in settings, which double as the documentation for the file.
pub const DEFAULT: &str = include_str!("../assets/config.toml");

/// Blue, green, red and unused, as the screen wants it.
pub type Color = [u8; 4];

#[derive(Debug, Clone, PartialEq)]
pub struct Colors {
    pub background: Color,
    pub key: Color,
    pub special: Color,
    pub pressed: Color,
    pub active: Color,
    pub text: Color,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub height: u32,
    pub colors: Colors,
    pub letters: Layout,
    pub symbols: Layout,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    height: Option<u32>,
    #[serde(default)]
    colors: RawColors,
    #[serde(default)]
    layout: RawLayout,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawColors {
    background: Option<String>,
    key: Option<String>,
    special: Option<String>,
    pressed: Option<String>,
    active: Option<String>,
    text: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLayout {
    letters: Option<Vec<String>>,
    symbols: Option<Vec<String>>,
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
        let mut color = |default: Option<String>, user: Option<String>| {
            user.and_then(|text| {
                let color = parse_color(&text);
                if color.is_none() {
                    problems.push(format!("{text:?} is not a color like \"#1a2b3c\""));
                }
                color
            })
            .or_else(|| parse_color(&default?))
            .unwrap_or_default()
        };
        let (d, u) = (defaults.colors, file.colors);
        let colors = Colors {
            background: color(d.background, u.background),
            key: color(d.key, u.key),
            special: color(d.special, u.special),
            pressed: color(d.pressed, u.pressed),
            active: color(d.active, u.active),
            text: color(d.text, u.text),
        };
        let mut layout = |default: Option<Vec<String>>, user: Option<Vec<String>>| {
            user.and_then(|rows| Layout::parse(&rows).map_err(|err| problems.push(err)).ok())
                .unwrap_or_else(|| {
                    Layout::parse(&default.unwrap_or_default())
                        .expect("the built-in layouts are valid")
                })
        };
        let letters = layout(defaults.layout.letters, file.layout.letters);
        let symbols = layout(defaults.layout.symbols, file.layout.symbols);
        if letters.keys.iter().any(|k| k.action == Action::Symbols)
            && !symbols.keys.iter().any(|k| k.action == Action::Symbols)
        {
            problems.push("there is no \"symbols\" key to get back from the symbols".into());
        }
        let config = Self {
            height: height.unwrap_or(300),
            colors,
            letters,
            symbols,
        };
        (config, problems)
    }

    /// Read the settings file, or use the defaults if there is none.
    pub fn load(path: Option<&Path>) -> (Self, Vec<String>) {
        let text = match path.map(std::fs::read_to_string) {
            Some(Ok(text)) => text,
            Some(Err(err)) if err.kind() != std::io::ErrorKind::NotFound => {
                return (Self::default(), vec![err.to_string()]);
            }
            _ => String::new(),
        };
        Self::parse(&text)
    }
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
        let shown = |c: char| {
            let label = c.to_string();
            [&config.letters, &config.symbols]
                .iter()
                .flat_map(|l| &l.keys)
                .any(|k| k.label(false) == label || k.label(true) == label)
        };
        let missing: Vec<char> = ('!'..='~').filter(|c| !shown(*c)).collect();
        assert_eq!(missing, []);
    }

    #[test]
    fn mistakes_are_explained_and_the_rest_still_works() {
        let (config, problems) = Config::parse(
            "height = 5\ncolors.key = 'red'\ncolors.text = '#010203'\nlayout.letters = ['a bb']",
        );
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert_eq!(config.colors.text, [3, 2, 1, 255]);
        assert_eq!(config.letters, Config::default().letters);
        assert_eq!(config.height, 300);
        assert_eq!(Config::parse("heigth = 5").1.len(), 1);
        assert_eq!(Config::parse("layout.symbols = ['a']").1.len(), 1);
    }
}
