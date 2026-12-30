//! The colors that tapwm itself draws with. They come from the settings file and, on top
//! of that, from a file that other programs write, such as matugen.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use smithay::backend::renderer::Color32F;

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

impl Theme {
    /// Resolve whether to use the light palette given the desktop portal preference.
    pub fn is_light(self, desktop_is_light: bool) -> bool {
        match self {
            Self::Auto => desktop_is_light,
            Self::Dark => false,
            Self::Light => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    /// Shown where nothing else draws. Wallpaper is up to a separate program.
    pub background: Color32F,
    /// Between two windows, and around floating ones without a shadow.
    pub line: Color32F,
    pub handle: Color32F,
    pub handle_held: Color32F,
    /// Around the current window in the overview, and for the label of a shortcut that was sent.
    pub frame: Color32F,
}

impl Default for Colors {
    /// Only until the built-in settings are read.
    fn default() -> Self {
        Self {
            background: Color32F::BLACK,
            line: Color32F::BLACK,
            handle: Color32F::BLACK,
            handle_held: Color32F::BLACK,
            frame: Color32F::BLACK,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct RawColors {
    background: Option<String>,
    line: Option<String>,
    handle: Option<String>,
    handle_held: Option<String>,
    frame: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct File {
    #[serde(default)]
    colors: RawColors,
    #[serde(default)]
    light_colors: RawColors,
}

impl Colors {
    pub fn apply(&mut self, raw: RawColors, problems: &mut Vec<String>) {
        let colors = [
            (&mut self.background, raw.background),
            (&mut self.line, raw.line),
            (&mut self.handle, raw.handle),
            (&mut self.handle_held, raw.handle_held),
            (&mut self.frame, raw.frame),
        ];
        for (color, text) in colors {
            let Some(text) = text else { continue };
            match parse(&text) {
                Some(new) => *color = new,
                None => problems.push(format!("{text:?} is not a color like \"#1a2b3c\"")),
            }
        }
    }

    /// Overlay `colors.toml` onto dark and light base palettes and return the active one.
    pub fn resolve(
        theme: Theme,
        desktop_is_light: bool,
        mut dark: Self,
        mut light: Self,
        text: &str,
    ) -> (Self, Vec<String>) {
        let mut problems = Vec::new();
        match toml::from_str::<File>(text) {
            Ok(file) => {
                dark.apply(file.colors, &mut problems);
                light.apply(file.light_colors, &mut problems);
            }
            Err(err) => problems.push(err.to_string().trim_end().to_string()),
        }
        let chosen = if theme.is_light(desktop_is_light) {
            light
        } else {
            dark
        };
        (chosen, problems)
    }

    /// These colors with the `[colors]` table from a color file on top, and anything wrong with it.
    #[cfg(test)]
    pub fn with_file(self, text: &str) -> (Self, Vec<String>) {
        Self::resolve(Theme::Dark, false, self, self, text)
    }
}

/// The color file that belongs to a settings file.
pub fn path(settings: &Path) -> PathBuf {
    settings.with_file_name("colors.toml")
}

fn parse(text: &str) -> Option<Color32F> {
    let [r, g, b] = tapdraw::parse_hex_color(text)?;
    let part = |byte| f32::from(byte) / 255.0;
    Some(Color32F::new(part(r), part(g), part(b), 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn a_color_file_goes_on_top_of_the_settings() {
        let (config, problems) =
            Config::parse("[colors]\nline = '#ff0000'\nframe = '#00ff00'\nhandle = 'blue'");
        assert_eq!(problems.len(), 1, "{problems:?}");
        let defaults = Config::default().colors;
        assert_eq!(config.colors.handle, defaults.handle);

        let (colors, problems) = config
            .colors
            .with_file("[colors]\nframe = '#0000ff'\nhandle-held = '#12345'");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(colors.line, Color32F::new(1.0, 0.0, 0.0, 1.0));
        assert_eq!(colors.frame, Color32F::new(0.0, 0.0, 1.0, 1.0));
        assert_eq!(colors.handle_held, defaults.handle_held);

        // Other settings have no place in it.
        let (colors, problems) = config.colors.with_file("terminal = 'foot'");
        assert_eq!((colors, problems.len()), (config.colors, 1));
        assert_eq!(config.colors.with_file(""), (config.colors, Vec::new()));
    }

    #[test]
    fn theme_selects_dark_or_light_palette() {
        let defaults = Config::default();
        assert_eq!(defaults.theme, Theme::Auto);
        assert_ne!(defaults.colors, defaults.light_colors);
        assert_eq!(
            Colors::resolve(
                Theme::Auto,
                false,
                defaults.colors,
                defaults.light_colors,
                ""
            )
            .0,
            defaults.colors
        );
        assert_eq!(
            Colors::resolve(
                Theme::Auto,
                true,
                defaults.colors,
                defaults.light_colors,
                ""
            )
            .0,
            defaults.light_colors
        );
        let (light, problems) = Colors::resolve(
            Theme::Light,
            false,
            defaults.colors,
            defaults.light_colors,
            "[light-colors]\nframe = '#ff0000'",
        );
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(light.frame, Color32F::new(1.0, 0.0, 0.0, 1.0));
        assert_eq!(light.background, defaults.light_colors.background);
    }

    #[test]
    fn the_matugen_template_sets_every_color() {
        let text: String = include_str!("../assets/matugen/tapwm.toml")
            .split("{{")
            .map(|part| {
                part.split_once("}}")
                    .map_or(part.into(), |(_, rest)| format!("#010101{rest}"))
            })
            .collect();
        let defaults = Config::default();
        let one = parse("#010101").unwrap();
        let all = Colors {
            background: one,
            line: one,
            handle: one,
            handle_held: one,
            frame: one,
        };
        let (dark, dark_problems) = Colors::resolve(
            Theme::Dark,
            true,
            defaults.colors,
            defaults.light_colors,
            &text,
        );
        let (light, light_problems) = Colors::resolve(
            Theme::Light,
            false,
            defaults.colors,
            defaults.light_colors,
            &text,
        );
        assert_eq!(dark_problems, Vec::<String>::new());
        assert_eq!(light_problems, Vec::<String>::new());
        assert_eq!((dark, light), (all, all));
    }
}
