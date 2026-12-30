//! The settings file, and the color file next to it.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// The built-in settings, which double as the documentation for the file.
pub const DEFAULT: &str = include_str!("../assets/shell.toml");
/// The matugen template for `colors.toml`.
pub const MATUGEN: &str = include_str!("../assets/matugen/tap-shell.toml");

/// Red, green and blue.
pub type Color = [u8; 3];

/// Dark or light palette selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    /// Follow the desktop settings portal (dark when unavailable).
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    pub piece: Color,
    pub text: Color,
    pub active: Color,
    pub active_text: Color,
    pub outline: Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// It depends on whether a keyboard is attached.
    #[default]
    Auto,
    Tablet,
    Desktop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Icons {
    Themed,
    #[default]
    Color,
}

/// How to write the time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub enum Hours {
    /// As people do in the region that the system is set to.
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "12")]
    Twelve,
    #[serde(rename = "24")]
    TwentyFour,
}

/// What the pills of shortcuts say, from the longest to the shortest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShortcutLabels {
    #[default]
    Keys,
    Names,
    Icons,
}

/// Temperature unit for the Home weather widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub enum WeatherUnit {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "c")]
    Celsius,
    #[serde(rename = "f")]
    Fahrenheit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub start_anywhere: bool,
    pub short_slides: bool,
    pub mode: Mode,
    pub icons: Icons,
    pub icon_theme: String,
    pub blur: bool,
    pub clock: bool,
    pub tablet_clock: bool,
    pub keyboard_button: bool,
    /// Names of shortcuts in the settings of tapwm, or keys.
    pub shortcuts: Vec<String>,
    pub shortcut_labels: ShortcutLabels,
    pub desktop_shortcuts: bool,
    pub hours: Hours,
    pub tray: bool,
    pub notifications: bool,
    pub progress: bool,
    pub search: bool,
    pub terminal: String,
    pub weather_location: String,
    pub weather_unit: WeatherUnit,
    /// Picture to show behind windows when the compositor does not hand one off.
    pub wallpaper: String,
    pub theme: Theme,
    pub colors: Colors,
    pub light_colors: Colors,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
struct File {
    start_anywhere: Option<bool>,
    short_slides: Option<bool>,
    mode: Option<Mode>,
    icons: Option<Icons>,
    icon_theme: Option<String>,
    blur: Option<bool>,
    clock: Option<bool>,
    tablet_clock: Option<bool>,
    keyboard_button: Option<bool>,
    shortcuts: Option<Vec<String>>,
    shortcut_labels: Option<ShortcutLabels>,
    desktop_shortcuts: Option<bool>,
    hours: Option<Hours>,
    tray: Option<bool>,
    notifications: Option<bool>,
    progress: Option<bool>,
    search: Option<bool>,
    terminal: Option<String>,
    weather_location: Option<String>,
    weather_unit: Option<WeatherUnit>,
    wallpaper: Option<String>,
    theme: Option<Theme>,
    colors: RawColors,
    light_colors: RawColors,
}

/// What a program such as matugen writes.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
struct ColorFile {
    colors: RawColors,
    light_colors: RawColors,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
struct RawColors {
    piece: Option<String>,
    text: Option<String>,
    active: Option<String>,
    active_text: Option<String>,
    outline: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        let black = [0; 3];
        let empty_colors = Colors {
            piece: black,
            text: black,
            active: black,
            active_text: black,
            outline: black,
        };
        let mut config = Self {
            start_anywhere: true,
            short_slides: true,
            mode: Mode::Auto,
            icons: Icons::Color,
            icon_theme: String::new(),
            blur: false,
            clock: true,
            tablet_clock: false,
            keyboard_button: true,
            shortcuts: Vec::new(),
            shortcut_labels: ShortcutLabels::Keys,
            desktop_shortcuts: true,
            hours: Hours::Auto,
            tray: true,
            notifications: true,
            progress: true,
            search: true,
            terminal: String::new(),
            weather_location: String::new(),
            weather_unit: WeatherUnit::Auto,
            wallpaper: String::new(),
            theme: Theme::Auto,
            colors: empty_colors,
            light_colors: empty_colors,
        };
        let file = toml::from_str(DEFAULT).expect("the built-in settings are valid");
        config.apply(file, &mut Vec::new());
        config
    }
}

/// Read a file. Returns an empty one and adds to `problems` if something is wrong with it.
pub fn parse_toml<T: for<'a> Deserialize<'a> + Default>(
    text: &str,
    problems: &mut Vec<String>,
) -> T {
    toml::from_str(text).unwrap_or_else(|err| {
        problems.push(err.to_string().trim_end().to_string());
        T::default()
    })
}

/// Read a settings file and the `colors.toml` next to it, ignoring missing files.
pub fn load_pair(path: Option<&Path>) -> (String, String, Vec<String>) {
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
    (settings, colors, unreadable)
}

/// Parse optional `#RRGGBB` fields and apply valid values, recording errors in `problems`.
pub fn apply_color_fields<'a>(
    fields: impl IntoIterator<Item = (&'a mut Color, Option<String>)>,
    problems: &mut Vec<String>,
) {
    for (color, text) in fields {
        let Some(text) = text else { continue };
        match tapdraw::parse_hex_color(&text) {
            Some(new) => *color = new,
            None => problems.push(format!("{text:?} is not a color like \"#1a2b3c\"")),
        }
    }
}

impl Config {
    /// Whether the bar has the time and the battery, in desktop mode or in tablet mode.
    pub fn has_clock(&self, is_desktop: bool) -> bool {
        if is_desktop {
            self.clock
        } else {
            self.tablet_clock
        }
    }

    /// Whether the active palette is light given the desktop portal preference.
    pub fn is_light(&self, desktop_is_light: bool) -> bool {
        match self.theme {
            Theme::Auto => desktop_is_light,
            Theme::Dark => false,
            Theme::Light => true,
        }
    }

    /// Return the dark or light palette selected by `theme` and the desktop portal preference.
    pub fn palette(&self, desktop_is_light: bool) -> Colors {
        if self.is_light(desktop_is_light) {
            self.light_colors
        } else {
            self.colors
        }
    }

    fn apply(&mut self, file: File, problems: &mut Vec<String>) {
        self.start_anywhere = file.start_anywhere.unwrap_or(self.start_anywhere);
        self.short_slides = file.short_slides.unwrap_or(self.short_slides);
        self.mode = file.mode.unwrap_or(self.mode);
        self.icons = file.icons.unwrap_or(self.icons);
        self.blur = file.blur.unwrap_or(self.blur);
        self.clock = file.clock.unwrap_or(self.clock);
        self.tablet_clock = file.tablet_clock.unwrap_or(self.tablet_clock);
        self.keyboard_button = file.keyboard_button.unwrap_or(self.keyboard_button);
        self.shortcut_labels = file.shortcut_labels.unwrap_or(self.shortcut_labels);
        self.desktop_shortcuts = file.desktop_shortcuts.unwrap_or(self.desktop_shortcuts);
        self.hours = file.hours.unwrap_or(self.hours);
        self.tray = file.tray.unwrap_or(self.tray);
        self.notifications = file.notifications.unwrap_or(self.notifications);
        self.progress = file.progress.unwrap_or(self.progress);
        self.search = file.search.unwrap_or(self.search);
        self.weather_unit = file.weather_unit.unwrap_or(self.weather_unit);
        self.theme = file.theme.unwrap_or(self.theme);
        if let Some(shortcuts) = file.shortcuts {
            self.shortcuts = shortcuts;
        }
        if let Some(terminal) = file.terminal {
            self.terminal = terminal;
        }
        if let Some(location) = file.weather_location {
            self.weather_location = location;
        }
        if let Some(wallpaper) = file.wallpaper {
            self.wallpaper = wallpaper;
        }
        if let Some(theme) = file.icon_theme {
            self.icon_theme = theme;
        }
        self.colors.apply(file.colors, problems);
        self.light_colors.apply(file.light_colors, problems);
    }

    /// The defaults with the settings and then the color file on top, and what is wrong with
    /// them.
    pub fn parse(settings: &str, colors: &str) -> (Self, Vec<String>) {
        let mut problems = Vec::new();
        let mut config = Self::default();
        config.apply(parse_toml(settings, &mut problems), &mut problems);
        let file: ColorFile = parse_toml(colors, &mut problems);
        config.colors.apply(file.colors, &mut problems);
        config.light_colors.apply(file.light_colors, &mut problems);
        (config, problems)
    }

    /// Read the settings file and the color file next to it. Missing ones are fine.
    pub fn load(path: Option<&Path>) -> (Self, Vec<String>) {
        let (settings, colors, mut unreadable) = load_pair(path);
        let (config, problems) = Self::parse(&settings, &colors);
        unreadable.extend(problems);
        (config, unreadable)
    }
}

impl Colors {
    fn apply(&mut self, raw: RawColors, problems: &mut Vec<String>) {
        apply_color_fields(
            [
                (&mut self.piece, raw.piece),
                (&mut self.text, raw.text),
                (&mut self.active, raw.active),
                (&mut self.active_text, raw.active_text),
                (&mut self.outline, raw.outline),
            ],
            problems,
        );
    }
}

/// `~/.config/tap-shell/config.toml`, or its equivalent.
pub fn default_path() -> Option<PathBuf> {
    Some(tapdraw::config_dir()?.join("tap-shell/config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_go_on_top_of_the_defaults() {
        let settings = "short-slides = false\nmode = 'desktop'\ntheme = 'light'\nweather-location = 'Seattle'\nweather-unit = 'f'\nwallpaper = '/tmp/bg.png'\n[colors]\ntext = '#010203'\n[light-colors]\ntext = '#040506'";
        let (config, problems) = Config::parse(
            settings,
            "[colors]\npiece = '#0a0b0c'\n[light-colors]\npiece = '#0d0e0f'",
        );
        assert_eq!(problems, Vec::<String>::new());
        assert!(config.start_anywhere && !config.short_slides);
        assert_eq!(config.mode, Mode::Desktop);
        assert_eq!(config.theme, Theme::Light);
        assert_eq!(config.weather_location, "Seattle");
        assert_eq!(config.weather_unit, WeatherUnit::Fahrenheit);
        assert_eq!(Config::default().weather_location, "");
        assert_eq!(Config::default().weather_unit, WeatherUnit::Auto);
        assert_eq!(Config::default().theme, Theme::Auto);
        assert_eq!(config.wallpaper, "/tmp/bg.png");
        assert_eq!(Config::default().wallpaper, "");
        assert_eq!(
            (config.colors.text, config.colors.piece),
            ([1, 2, 3], [10, 11, 12])
        );
        assert_eq!(
            (config.light_colors.text, config.light_colors.piece),
            ([4, 5, 6], [13, 14, 15])
        );
        assert_eq!(config.colors.active, Config::default().colors.active);
        assert_ne!(config.colors.active, [0; 3]);
        assert_ne!(Config::default().colors, Config::default().light_colors);
        assert_eq!(config.palette(false), config.light_colors);
        assert_eq!(Config::default().palette(false), Config::default().colors);
        assert_eq!(
            Config::default().palette(true),
            Config::default().light_colors
        );
    }

    #[test]
    fn mistakes_are_explained_and_the_rest_still_works() {
        let (config, problems) =
            Config::parse("[colors]\ntext = 'red'\npiece = '#010203'", "[colors");
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert_eq!(config.colors.piece, [1, 2, 3]);
        assert_eq!(config.colors.text, Config::default().colors.text);
        assert_eq!(Config::parse("shortslides = true", "").1.len(), 1);
    }

    #[test]
    fn the_matugen_template_sets_every_color() {
        let text: String = MATUGEN
            .split("{{")
            .map(|part| {
                part.split_once("}}")
                    .map_or(part.into(), |(_, rest)| format!("#010101{rest}"))
            })
            .collect();
        let (config, problems) = Config::parse("", &text);
        assert_eq!(problems, Vec::<String>::new());
        let one = [1; 3];
        let all = Colors {
            piece: one,
            text: one,
            active: one,
            active_text: one,
            outline: one,
        };
        assert_eq!((config.colors, config.light_colors), (all, all));
    }
}
