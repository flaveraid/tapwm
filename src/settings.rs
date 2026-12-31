//! What the command line, the settings file and the color file say.

use std::path::{Path, PathBuf};

use tracing::warn;

use crate::{
    colors::{Colors, Theme},
    config::{Config, ConfigFile},
};

/// Settings from the command line.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Output scale. Chosen from the display's pixel density when not set.
    pub scale: Option<i32>,
    /// Program started by the terminal shortcut and gesture.
    pub terminal: Option<String>,
}

#[derive(Debug)]
pub struct Settings {
    /// These win over the settings file.
    pub options: Options,
    pub config: Config,
    /// The active palette from the settings and color file.
    pub colors: Colors,
    files: Option<Files>,
    /// What the color file says.
    color_text: String,
    /// Whether the desktop portal prefers a light color scheme (dark when unknown).
    desktop_is_light: bool,
    /// The files changed, and are read in a moment.
    pub reload_planned: bool,
}

#[derive(Debug)]
struct Files {
    config: ConfigFile,
    colors: ConfigFile,
}

/// What is new in the files.
#[derive(Debug, Default)]
pub struct Changes {
    /// The text of the settings file, if that changed.
    pub config: Option<String>,
    pub colors: bool,
}

impl Settings {
    /// The default settings, until there are files to read.
    pub fn new(options: Options) -> Self {
        let config = Config::default();
        Self {
            options,
            colors: config.colors,
            config,
            files: None,
            color_text: String::new(),
            desktop_is_light: false,
            reload_planned: false,
        }
    }

    /// Read these files from now on.
    pub fn use_files(&mut self, config: PathBuf, colors: PathBuf) {
        self.files = Some(Files {
            config: ConfigFile::new(config),
            colors: ConfigFile::new(colors),
        });
    }

    /// The settings file.
    pub fn path(&self) -> Option<&Path> {
        self.files.as_ref().map(|files| files.config.path())
    }

    /// Look for changes since the last call.
    pub fn read_changes(&mut self) -> Changes {
        let Some(files) = &mut self.files else {
            return Changes::default();
        };
        let config = changed(&mut files.config);
        let colors = changed(&mut files.colors);
        let changes = Changes {
            config,
            colors: colors.is_some(),
        };
        if let Some(text) = colors {
            self.color_text = text;
        }
        changes
    }

    /// Change a line in the settings file. Returns whether that worked.
    pub fn write(&self, name: &str, value: &str) -> bool {
        let Some(path) = self.path() else {
            warn!("there is no settings file to change {name} in");
            return false;
        };
        tapdraw::settings::set(path, name, value)
            // tapwm shows on the screen what is wrong with the file.
            .inspect_err(|err| warn!(%err, "could not change {name}"))
            .is_ok()
    }

    /// The desktop prefers light or dark colors. Returns whether the palette depends on that and
    /// has to be mixed again.
    pub fn prefer_light(&mut self, light: bool) -> bool {
        let is_new = self.desktop_is_light != light;
        self.desktop_is_light = light;
        is_new && self.config.theme == Theme::Auto
    }

    /// Work out the palette.
    pub fn mix_colors(&mut self) {
        let (colors, problems) = Colors::resolve(
            self.config.theme,
            self.desktop_is_light,
            self.config.colors,
            self.config.light_colors,
            &self.color_text,
        );
        let path = self.files.as_ref().map(|files| files.colors.path());
        for problem in problems {
            warn!(?path, "problem in colors: {problem}");
        }
        self.colors = colors;
    }

    /// How finely the tablet's screen is drawn, if that is set.
    pub fn scale(&self) -> Option<i32> {
        self.options.scale.or(self.config.scale)
    }

    /// The program to start as the terminal.
    pub fn terminal(&self) -> &str {
        let option = self.options.terminal.as_ref();
        option.unwrap_or(&self.config.terminal)
    }
}

/// The text of a file, if it changed since the last call.
fn changed(file: &mut ConfigFile) -> Option<String> {
    match file.poll()? {
        Ok(text) => Some(text),
        Err(err) => {
            warn!(path = ?file.path(), %err, "could not read settings");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_wins_over_the_file() {
        let mut settings = Settings::new(Options::default());
        settings.config.scale = Some(2);
        settings.config.terminal = "foot".into();
        assert_eq!((settings.scale(), settings.terminal()), (Some(2), "foot"));
        settings.options.scale = Some(3);
        settings.options.terminal = Some("kitty".into());
        assert_eq!((settings.scale(), settings.terminal()), (Some(3), "kitty"));
    }

    #[test]
    fn only_what_changed_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let (config, colors) = (dir.path().join("config.toml"), dir.path().join("colors"));
        std::fs::write(&config, "scale = 2").unwrap();
        std::fs::write(&colors, "").unwrap();
        let mut settings = Settings::new(Options::default());
        assert!(!settings.write("scale", "3"));
        settings.use_files(config, colors);

        let changes = settings.read_changes();
        assert_eq!(changes.config.as_deref(), Some("scale = 2"));
        assert!(changes.colors);
        let changes = settings.read_changes();
        assert!(changes.config.is_none() && !changes.colors);

        assert!(settings.write("on-screen-keyboard-auto", "\"never\""));
        let changes = settings.read_changes();
        assert!(changes.config.is_some_and(|text| text.contains("never")));
        assert!(!changes.colors);
    }

    #[test]
    fn the_desktop_only_matters_to_the_automatic_theme() {
        let mut settings = Settings::new(Options::default());
        settings.config.theme = Theme::Auto;
        assert!(settings.prefer_light(true));
        assert!(!settings.prefer_light(true));
        settings.config.theme = Theme::Dark;
        assert!(!settings.prefer_light(false));
    }
}
