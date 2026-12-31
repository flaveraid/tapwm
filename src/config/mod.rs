//! Settings file: programs, gestures and custom regions.

mod gestures;
mod keys;
#[cfg(test)]
mod tests;

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Deserialize;
use smithay::input::keyboard::Keysym;
use tapdraw::Keys;

use crate::{
    animation::{Animations, RawAnimations},
    colors::{Colors, RawColors, Theme},
    labels::Style,
    monitors::Settings,
    shortcuts::{RawShortcut, Shortcut},
};
use gestures::{RawGesture, Region};
use keys::RawKey;

/// The built-in settings, which double as the documentation for the file.
pub const DEFAULT: &str = include_str!("../../assets/config.toml");

/// A day, in minutes.
const LONGEST_WAIT: u64 = 24 * 60;

pub use gestures::Gestures;
pub use keys::{KeyBinding, KeyBindings};
pub use tap_gesture::{ActionKind, Direction, Edge, Pinch, Place, Trigger};

impl Command {
    /// Built-in action kind, or `None` for custom shortcuts and shell commands.
    pub const fn action_kind(&self) -> Option<ActionKind> {
        match self {
            Self::Action(kind) => Some(*kind),
            Self::Shortcut(_) | Self::Run(_) => None,
        }
    }

    pub const fn from_action(action: ActionKind) -> Self {
        Self::Action(action)
    }

    /// What the settings file calls it.
    pub fn name(&self) -> &str {
        match self {
            Self::Action(kind) => kind.config_name(),
            Self::Shortcut(what) | Self::Run(what) => what,
        }
    }
}

/// What a gesture does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// A built-in compositor action.
    Action(ActionKind),
    /// The name of a shortcut from the settings, or its keys.
    Shortcut(String),
    Run(String),
}

/// How to right-click on a touchpad that is one big button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RightClick {
    Corner,
    TwoFingers,
}

/// When the on-screen keyboard comes up by itself while the physical one is detached. The
/// gesture for it always works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawShowKeys")]
pub enum ShowKeys {
    /// When a text field is tapped, until it is left.
    Tap,
    /// Whenever there is a text field to type in, also if the app chose it by itself.
    Focus,
    /// All the time.
    Auto,
    Never,
}

impl ShowKeys {
    /// Whether text fields matter.
    pub fn is_for_text(self) -> bool {
        matches!(self, Self::Tap | Self::Focus)
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawShowKeys {
    Switch(bool),
    Text(String),
}

impl TryFrom<RawShowKeys> for ShowKeys {
    type Error = String;

    fn try_from(raw: RawShowKeys) -> Result<Self, String> {
        match raw {
            // Files from before there were names for these.
            RawShowKeys::Switch(true) => Ok(Self::Auto),
            RawShowKeys::Switch(false) => Ok(Self::Never),
            RawShowKeys::Text(text) => match text.as_str() {
                "tap" | "text-fields" => Ok(Self::Tap),
                "focus" => Ok(Self::Focus),
                "auto" => Ok(Self::Auto),
                "never" => Ok(Self::Never),
                _ => Err(format!(
                    "on-screen-keyboard-auto must be \"tap\", \"focus\", \"auto\" or \"never\", \
                     not {text:?}"
                )),
            },
        }
    }
}

/// What a short press of the power button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PowerButton {
    Sleep,
    /// The page of tap-shell with what there is to choose.
    PowerMenu,
    Lock,
    ScreenOff,
    PowerOff,
    Nothing,
}

impl PowerButton {
    pub fn command(self) -> Option<Command> {
        match self {
            Self::Sleep => Some(Command::Action(ActionKind::Sleep)),
            Self::PowerMenu => Some(Command::Action(ActionKind::PowerMenu)),
            Self::Lock => Some(Command::Action(ActionKind::Lock)),
            Self::ScreenOff => Some(Command::Action(ActionKind::ScreenOff)),
            Self::PowerOff => Some(Command::Action(ActionKind::PowerOff)),
            Self::Nothing => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Touchpad {
    pub tap_to_click: bool,
    pub tap_and_drag: bool,
    /// The page follows the fingers.
    pub natural_scrolling: bool,
    pub disable_while_typing: bool,
    pub right_click: RightClick,
    /// From -1 for the slowest to 1 for the fastest.
    pub pointer_speed: f64,
    /// These two multiply the distance.
    pub scroll_speed: f64,
    pub swipe_speed: f64,
}

/// The same as in the built-in settings file, for a table that leaves some out.
impl Default for Touchpad {
    fn default() -> Self {
        Self {
            tap_to_click: true,
            tap_and_drag: true,
            natural_scrolling: true,
            disable_while_typing: true,
            right_click: RightClick::Corner,
            pointer_speed: 0.0,
            scroll_speed: 1.0,
            swipe_speed: 1.0,
        }
    }
}

impl Touchpad {
    /// Put numbers that are out of range back to their defaults.
    fn check(&mut self, problems: &mut Vec<String>) {
        let default = Self::default();
        let numbers = [
            (
                "pointer-speed",
                &mut self.pointer_speed,
                default.pointer_speed,
                -1.0,
                1.0,
            ),
            (
                "scroll-speed",
                &mut self.scroll_speed,
                default.scroll_speed,
                0.1,
                10.0,
            ),
            (
                "swipe-speed",
                &mut self.swipe_speed,
                default.swipe_speed,
                0.1,
                10.0,
            ),
        ];
        for (name, value, default, low, high) in numbers {
            if !(low..=high).contains(value) {
                problems.push(format!("{name} must be from {low} to {high}, not {value}"));
                *value = default;
            }
        }
    }
}

/// What happens after nobody has used the tablet for a while. `None` is for never.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WhenUnused {
    pub lock: Option<Duration>,
    pub screen_off: Option<Duration>,
    pub sleep: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub terminal: String,
    pub launcher: String,
    /// Program that locks the screen. May be empty.
    pub lock_command: String,
    /// Lock before the tablet sleeps and when its cover closes.
    pub lock_on_sleep: bool,
    pub power_button: PowerButton,
    pub when_unused: WhenUnused,
    /// Turn the screen along with the tablet.
    pub auto_rotate: bool,
    /// Programs to start along with tapwm.
    pub startup: Vec<String>,
    /// The picture behind the windows. May be empty.
    pub wallpaper: String,
    /// What shows it: "bar", or a command that takes the file.
    pub wallpaper_program: String,
    /// Command to run with the file when that changes. May be empty.
    pub wallpaper_after: String,
    /// Program that shows a keyboard for as long as it runs. May be empty.
    pub on_screen_keyboard: String,
    pub on_screen_keyboard_auto: ShowKeys,
    /// Names of devices that look like a keyboard but are not one.
    pub ignore_keyboards: Vec<String>,
    /// Command to run for everything that happens, for testing. May be empty.
    pub event_command: String,
    /// Program that lets X11 apps run. May be empty.
    pub x11_command: String,
    /// Commands to run when the physical keyboard comes and goes. May be empty.
    pub keyboard_attached: String,
    pub keyboard_detached: String,
    pub scale: Option<i32>,
    /// Width of the line between two windows. May be 0.
    pub separator_width: i32,
    /// Two windows that share a portrait screen are one above the other.
    pub vertical_split_in_portrait: bool,
    /// Height of the line on top of the active one of two windows, in logical pixels.
    pub active_line_width: i32,
    /// Draw a dot below every finger, for demos and recordings.
    pub show_touches: bool,
    pub touchpad: Touchpad,
    pub animations: Animations,
    pub theme: Theme,
    pub colors: Colors,
    pub light_colors: Colors,
    pub gestures: Gestures,
    pub keys: KeyBindings,
    /// Shortcuts to send, each with a name of its own.
    pub shortcuts: Vec<Shortcut>,
    /// Terminals have keys of their own for them.
    pub terminal_shortcuts: bool,
    /// Names of apps whose windows always float.
    pub floating_apps: Vec<String>,
    /// How the overview looks.
    pub overview: Style,
    pub monitors: Settings,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct File {
    terminal: Option<String>,
    launcher: Option<String>,
    lock_command: Option<String>,
    lock_on_sleep: Option<bool>,
    power_button: Option<PowerButton>,
    lock_after: Option<u64>,
    screen_off_after: Option<u64>,
    sleep_after: Option<u64>,
    auto_rotate: Option<bool>,
    startup: Option<Vec<String>>,
    on_screen_keyboard: Option<String>,
    on_screen_keyboard_auto: Option<ShowKeys>,
    ignore_keyboards: Option<Vec<String>>,
    event_command: Option<String>,
    x11_command: Option<String>,
    keyboard_attached: Option<String>,
    keyboard_detached: Option<String>,
    wallpaper: Option<String>,
    wallpaper_program: Option<String>,
    wallpaper_after: Option<String>,
    scale: Option<i32>,
    floating_apps: Option<Vec<String>>,
    separator_width: Option<i32>,
    vertical_split_in_portrait: Option<bool>,
    active_line_width: Option<i32>,
    show_touches: Option<bool>,
    edge_size: Option<f64>,
    terminal_shortcuts: Option<bool>,
    touchpad: Option<Touchpad>,
    animations: Option<RawAnimations>,
    theme: Option<Theme>,
    colors: Option<RawColors>,
    light_colors: Option<RawColors>,
    overview: Option<Style>,
    monitors: Option<Settings>,
    #[serde(default)]
    shortcut: Vec<RawShortcut>,
    #[serde(default)]
    key: Vec<RawKey>,
    #[serde(default)]
    gesture: Vec<RawGesture>,
    #[serde(default)]
    region: Vec<Region>,
}

#[derive(Debug, Clone, Copy)]
enum ActionChoice {
    None,
    Action(ActionKind),
}

impl<'de> Deserialize<'de> for ActionChoice {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        // Files from when monitors could mirror the tablet can still have the second one.
        if ["none", "mirror"].contains(&name.as_str()) {
            return Ok(Self::None);
        }
        ActionKind::from_name(&name)
            .map(Self::Action)
            .ok_or_else(|| {
                serde::de::Error::invalid_value(
                    serde::de::Unexpected::Str(&name),
                    &"a known action name or \"none\"",
                )
            })
    }
}

impl Default for Config {
    fn default() -> Self {
        let mut config = Self {
            terminal: String::new(),
            launcher: String::new(),
            lock_command: String::new(),
            lock_on_sleep: false,
            power_button: PowerButton::Nothing,
            when_unused: WhenUnused::default(),
            auto_rotate: false,
            startup: Vec::new(),
            wallpaper: String::new(),
            wallpaper_program: String::new(),
            wallpaper_after: String::new(),
            on_screen_keyboard: String::new(),
            on_screen_keyboard_auto: ShowKeys::Never,
            ignore_keyboards: Vec::new(),
            event_command: String::new(),
            x11_command: String::new(),
            keyboard_attached: String::new(),
            keyboard_detached: String::new(),
            scale: None,
            separator_width: 0,
            vertical_split_in_portrait: false,
            active_line_width: 0,
            show_touches: false,
            touchpad: Touchpad::default(),
            animations: Animations::default(),
            theme: Theme::Auto,
            colors: Colors::default(),
            light_colors: Colors::default(),
            gestures: Gestures::default(),
            keys: KeyBindings::default(),
            shortcuts: Vec::new(),
            terminal_shortcuts: false,
            floating_apps: Vec::new(),
            overview: Style::default(),
            monitors: Settings::default(),
        };
        let problems = config.apply(DEFAULT);
        debug_assert_eq!(problems, Vec::<String>::new());
        config
    }
}

impl Config {
    /// The defaults with a user's file on top, and anything wrong with the
    /// file. Bad entries are skipped, so a typo never leaves the tablet
    /// without gestures.
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        let mut config = Self::default();
        let problems = config.apply(text);
        (config, problems)
    }

    fn apply(&mut self, text: &str) -> Vec<String> {
        let file: File = match toml::from_str(text) {
            Ok(file) => file,
            Err(err) => return vec![err.to_string().trim_end().to_string()],
        };
        let mut problems = Vec::new();

        let strings = [
            (&mut self.terminal, file.terminal),
            (&mut self.launcher, file.launcher),
            (&mut self.lock_command, file.lock_command),
            (&mut self.wallpaper, file.wallpaper),
            (&mut self.wallpaper_program, file.wallpaper_program),
            (&mut self.wallpaper_after, file.wallpaper_after),
            (&mut self.on_screen_keyboard, file.on_screen_keyboard),
            (&mut self.event_command, file.event_command),
            (&mut self.x11_command, file.x11_command),
            (&mut self.keyboard_attached, file.keyboard_attached),
            (&mut self.keyboard_detached, file.keyboard_detached),
        ];
        for (setting, value) in strings {
            if let Some(value) = value {
                *setting = value;
            }
        }
        if let Some(auto) = file.on_screen_keyboard_auto {
            self.on_screen_keyboard_auto = auto;
        }
        if let Some(rotate) = file.auto_rotate {
            self.auto_rotate = rotate;
        }
        if let Some(lock) = file.lock_on_sleep {
            self.lock_on_sleep = lock;
        }
        if let Some(vertical) = file.vertical_split_in_portrait {
            self.vertical_split_in_portrait = vertical;
        }
        if let Some(action) = file.power_button {
            self.power_button = action;
        }
        if let Some(show) = file.show_touches {
            self.show_touches = show;
        }
        if let Some(differ) = file.terminal_shortcuts {
            self.terminal_shortcuts = differ;
        }
        if let Some(names) = file.ignore_keyboards {
            self.ignore_keyboards = names;
        }
        if let Some(names) = file.floating_apps {
            self.floating_apps = names;
        }
        if let Some(startup) = file.startup {
            self.startup = startup;
        }
        match file.scale {
            Some(scale) if !(1..=8).contains(&scale) => {
                problems.push(format!("scale must be from 1 to 8, not {scale}"));
            }
            scale => self.scale = scale,
        }
        let widths = [
            (
                "separator-width",
                &mut self.separator_width,
                file.separator_width,
            ),
            (
                "active-line-width",
                &mut self.active_line_width,
                file.active_line_width,
            ),
        ];
        for (name, setting, width) in widths {
            match width {
                Some(width) if !(0..=100).contains(&width) => {
                    problems.push(format!("{name} must be from 0 to 100, not {width}"));
                }
                Some(width) => *setting = width,
                None => {}
            }
        }
        let times = [
            ("lock-after", &mut self.when_unused.lock, file.lock_after),
            (
                "screen-off-after",
                &mut self.when_unused.screen_off,
                file.screen_off_after,
            ),
            ("sleep-after", &mut self.when_unused.sleep, file.sleep_after),
        ];
        for (name, setting, minutes) in times {
            match minutes {
                Some(minutes) if minutes > LONGEST_WAIT => {
                    problems.push(format!(
                        "{name} must be from 0 to {LONGEST_WAIT}, not {minutes}"
                    ));
                }
                Some(0) => *setting = None,
                Some(minutes) => *setting = Some(Duration::from_secs(60 * minutes)),
                None => {}
            }
        }
        match file.edge_size {
            Some(size) if !(1.0..=200.0).contains(&size) => {
                problems.push(format!("edge-size must be from 1 to 200, not {size}"));
            }
            Some(size) => self.gestures.edge_size = size,
            None => {}
        }

        if let Some(mut touchpad) = file.touchpad {
            touchpad.check(&mut problems);
            self.touchpad = touchpad;
        }
        if let Some(mut overview) = file.overview {
            overview.check(&mut problems);
            self.overview = overview;
        }
        if let Some(mut monitors) = file.monitors {
            monitors.check(&mut problems);
            self.monitors = monitors;
        }
        if let Some(animations) = file.animations {
            self.animations.apply(animations, &mut problems);
        }
        if let Some(theme) = file.theme {
            self.theme = theme;
        }
        if let Some(colors) = file.colors {
            self.colors.apply(colors, &mut problems);
        }
        if let Some(light_colors) = file.light_colors {
            self.light_colors.apply(light_colors, &mut problems);
        }

        self.gestures.add_regions(file.region, &mut problems);

        let mut names = HashSet::new();
        for (index, raw) in file.shortcut.into_iter().enumerate() {
            match raw.check() {
                Ok(shortcut) if !names.insert(shortcut.name.clone()) => {
                    problems.push(format!(
                        "there are two shortcuts called {:?}",
                        shortcut.name
                    ));
                }
                // One from before keeps its place in the list.
                Ok(shortcut) => match self.shortcuts.iter_mut().find(|s| s.name == shortcut.name) {
                    Some(known) => *known = shortcut,
                    None => self.shortcuts.push(shortcut),
                },
                Err(problem) => problems.push(format!("shortcut {}: {problem}", index + 1)),
            }
        }

        for (index, raw) in file.key.into_iter().enumerate() {
            match raw.check(&self.shortcuts) {
                Ok((keys, Some(command), when_locked)) => {
                    self.keys.set(KeyBinding {
                        keys,
                        command,
                        when_locked,
                    });
                }
                Ok((keys, None, _)) => {
                    self.keys.remove(keys);
                    if keys == Keys::new(Keysym::XF86_PowerOff) {
                        self.power_button = PowerButton::Nothing;
                    }
                }
                Err(problem) => problems.push(format!("key {}: {problem}", index + 1)),
            }
        }

        self.gestures
            .add(file.gesture, &self.shortcuts, &mut problems);
        problems
    }

    /// One that has a name.
    pub fn shortcut(&self, name: &str) -> Option<&Shortcut> {
        self.shortcuts.iter().find(|shortcut| shortcut.name == name)
    }
}

fn check_command(
    action: Option<ActionChoice>,
    shortcut: Option<String>,
    run: Option<String>,
    shortcuts: &[Shortcut],
    trigger: Option<Trigger>,
) -> Result<Option<Command>, String> {
    match (action, shortcut, run) {
        (None, None, Some(run)) => Ok(Some(Command::Run(run))),
        (None, Some(shortcut), None) => {
            if !shortcuts.iter().any(|known| known.name == shortcut) {
                shortcut.parse::<Keys>()?;
            }
            Ok(Some(Command::Shortcut(shortcut)))
        }
        (Some(ActionChoice::None), None, None) => Ok(None),
        (Some(ActionChoice::Action(action)), None, None) => {
            tap_gesture::validate_action(action, trigger)?;
            Ok(Some(Command::from_action(action)))
        }
        _ => Err("needs one of an action, a shortcut or a command to run".into()),
    }
}

/// `~/.config/tapwm/config.toml`, or its equivalent.
pub fn default_path() -> Option<PathBuf> {
    Some(tapdraw::config_dir()?.join("tapwm/config.toml"))
}

/// Watches a settings file for changes.
#[derive(Debug)]
pub struct ConfigFile {
    path: PathBuf,
    /// When it was written, and its size.
    version: tapdraw::FileVersion,
}

impl ConfigFile {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            version: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The file's text if it changed since the last call. A missing file counts
    /// as empty.
    pub fn poll(&mut self) -> Option<Result<String, std::io::Error>> {
        let version = tapdraw::file_version(&self.path);
        if version == self.version {
            return None;
        }
        self.version = version;
        Some(match version {
            Some(_) => std::fs::read_to_string(&self.path),
            None => Ok(String::new()),
        })
    }
}
