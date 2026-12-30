//! What is on each page, and what it says right now.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use tapdraw::App;
use tapui::profiles::{Profile, Profiles};

use crate::{
    bindings::{self, KeyBinding},
    files::{Files, Val, Which},
    gestures::{self, Doing, Slot},
    pictures::Folder,
    regions::Area,
    shortcuts::{self, For},
    theme::is_installed,
    view::Act,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Wallpaper,
    Gestures,
    Regions,
    Keys,
    Windows,
    Animations,
    Screen,
    Touchpad,
    Power,
    Programs,
    Bar,
    Shortcuts,
    Typing,
    Size,
    Languages,
    Locking,
}

/// Pages about the same part of the system.
#[derive(Debug)]
pub struct Section {
    /// Empty for what is about all of them.
    pub title: &'static str,
    /// What its settings are for, if that is one program.
    pub program: &'static str,
    /// Without this, most of its settings do nothing.
    pub part: Option<Part>,
    /// Other words for it, to find it by.
    pub words: &'static str,
    pub pages: &'static [Page],
}

impl Section {
    /// Whether it is about a program that is not installed.
    pub fn is_missing(&self, missing: &[Part]) -> bool {
        self.part.is_some_and(|part| missing.contains(&part))
    }
}

/// In the order of `Page::ALL`.
pub static SECTIONS: [Section; 5] = [
    Section {
        title: "",
        program: "",
        part: None,
        words: "",
        pages: &[Page::Wallpaper],
    },
    Section {
        title: "Compositor",
        program: "tapwm",
        part: None,
        words: "tapwm",
        pages: &[
            Page::Gestures,
            Page::Regions,
            Page::Keys,
            Page::Windows,
            Page::Animations,
            Page::Screen,
            Page::Touchpad,
            Page::Power,
            Page::Programs,
        ],
    },
    Section {
        title: "Shell",
        program: "tap-shell",
        part: Some(Part::Shell),
        words: "tap-shell panel",
        pages: &[Page::Bar, Page::Shortcuts],
    },
    Section {
        title: "On-screen keyboard",
        program: "tapboard",
        part: Some(Part::Tapboard),
        words: "osk virtual tapboard",
        pages: &[Page::Typing, Page::Size, Page::Languages],
    },
    Section {
        title: "Lock screen",
        program: "",
        part: None,
        words: "locker",
        pages: &[Page::Locking],
    },
];

impl Page {
    pub const ALL: [Self; 16] = [
        Self::Wallpaper,
        Self::Gestures,
        Self::Regions,
        Self::Keys,
        Self::Windows,
        Self::Animations,
        Self::Screen,
        Self::Touchpad,
        Self::Power,
        Self::Programs,
        Self::Bar,
        Self::Shortcuts,
        Self::Typing,
        Self::Size,
        Self::Languages,
        Self::Locking,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Wallpaper => "Wallpaper and colors",
            Self::Gestures => "Gestures",
            Self::Regions => "Gesture regions",
            Self::Keys => "Keyboard shortcuts",
            Self::Windows => "Windows",
            Self::Animations => "Animations",
            Self::Screen => "Display",
            Self::Touchpad => "Touchpad",
            Self::Power => "Power",
            Self::Programs => "Programs",
            Self::Bar => "Bar and notifications",
            Self::Shortcuts => "Shortcuts",
            Self::Typing => "Typing",
            Self::Size => "Size and theme",
            Self::Languages => "Languages",
            Self::Locking => "Locking",
        }
    }

    /// For the command line.
    pub fn name(self) -> &'static str {
        match self {
            Self::Wallpaper => "wallpaper",
            Self::Gestures => "gestures",
            Self::Regions => "regions",
            Self::Keys => "keys",
            Self::Windows => "windows",
            Self::Animations => "animations",
            Self::Screen => "screen",
            Self::Touchpad => "touchpad",
            Self::Power => "power",
            Self::Programs => "programs",
            Self::Bar => "bar",
            Self::Shortcuts => "shortcuts",
            Self::Typing => "keyboard",
            Self::Size => "keyboard-size",
            Self::Languages => "languages",
            Self::Locking => "lock",
        }
    }

    /// Other words for it, to find it by.
    pub fn words(self) -> &'static str {
        match self {
            Self::Wallpaper => "background image picture theme dark light",
            Self::Gestures => "swipe pinch tap fingers touch",
            Self::Regions => "area hot corners",
            Self::Keys => "keybindings hotkeys keybinds bindings volume media",
            Self::Windows => "split tile float",
            Self::Animations => "motion effects",
            Self::Screen => "screen monitor",
            Self::Touchpad => "trackpad mouse",
            Self::Power => "battery energy",
            Self::Programs => "default apps",
            Self::Bar => "panel dock taskbar",
            Self::Shortcuts => "keys pills hotkeys keybindings",
            Self::Typing | Self::Size => "",
            Self::Languages => "layouts input",
            Self::Locking => "password security",
        }
    }

    pub fn section(self) -> &'static Section {
        let mut sections = SECTIONS.iter();
        let own = sections.find(|section| section.pages.contains(&self));
        own.unwrap_or(&SECTIONS[0])
    }
}

/// A program that settings need, and that may not be installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Shell,
    Tapboard,
    /// The on-screen keyboard that tapwm starts, whichever that is.
    Keyboard,
    Matugen,
}

impl Part {
    /// Its name.
    pub fn program(self) -> &'static str {
        match self {
            Self::Shell => "tap-shell",
            Self::Tapboard | Self::Keyboard => "tapboard",
            Self::Matugen => "matugen",
        }
    }

    fn keyboard(files: &Files) -> String {
        match files.get(Which::Tapwm, "on-screen-keyboard") {
            Some(Val::Text(command)) => command,
            _ => String::new(),
        }
    }

    /// What is configured for this part, if it can be another program or empty.
    pub(crate) fn configured(self, files: &Files) -> Option<String> {
        match self {
            Self::Keyboard => {
                let command = Self::keyboard(files);
                let program = command.split_whitespace().next()?;
                Some(program.rsplit('/').next().unwrap_or(program).into())
            }
            _ => Some(self.program().into()),
        }
    }

    /// Those that are not there.
    pub fn missing(files: &Files) -> Vec<Self> {
        let keyboard = Self::keyboard(files);
        let mut commands = files.list(Which::Tapwm, "startup");
        commands.push(keyboard.clone());
        let is_there = |part: Self| {
            let runs_it = |command: &&String| {
                let program = command.split_whitespace().next().unwrap_or_default();
                program.rsplit('/').next() == Some(part.program())
            };
            match part {
                Self::Keyboard => is_installed(&keyboard),
                // It can be somewhere else than programs usually are.
                _ => {
                    let mut own = commands.iter().filter(runs_it);
                    is_installed(part.program()) || own.any(|command| is_installed(command))
                }
            }
        };
        let all = [Self::Shell, Self::Tapboard, Self::Keyboard, Self::Matugen];
        all.into_iter().filter(|part| !is_there(*part)).collect()
    }

    fn reason(self) -> String {
        format!("Requires {}, which is not installed.", self.program())
    }

    fn reason_in(self, files: &Files) -> String {
        match self.configured(files) {
            Some(program) => format!("Requires {program}, which is not installed."),
            None => "No on-screen keyboard program is set.".into(),
        }
    }

    /// The one that a file is for, if that can be missing.
    fn of(which: Which) -> Option<Self> {
        match which {
            Which::Tapwm => None,
            Which::Shell => Some(Self::Shell),
            Which::Keyboard => Some(Self::Tapboard),
        }
    }

    /// The one that an action of a gesture is about.
    pub fn for_action(name: &str, files: &Files) -> Option<Self> {
        match name {
            "control-panel" | "previews" => Some(Self::Shell),
            "on-screen-keyboard" => Some(Self::Keyboard),
            "launcher" | "lock" => {
                let key = if name == "lock" { "lock-command" } else { name };
                Setting::find(Which::Tapwm, key)?.program(files)?.part
            }
            _ => None,
        }
    }
}

/// Why something does nothing at the moment.
#[derive(Debug, Clone, PartialEq)]
pub enum Off {
    Missing(Part),
    Because(String),
}

impl Off {
    pub fn reason(&self) -> String {
        match self {
            Self::Missing(part) => part.reason(),
            Self::Because(reason) => reason.clone(),
        }
    }
}

/// Returns `None` if it can be used.
pub fn off(target: &Target, files: &Files, about: &About) -> Option<Off> {
    let mut parts = target.parts().into_iter().flatten();
    if let Some(part) = parts.find(|part| about.missing.contains(part)) {
        if part.configured(files).as_deref() == Some(part.program()) {
            return Some(Off::Missing(part));
        }
        return Some(Off::Because(part.reason_in(files)));
    }
    let reason = match target {
        Target::Setting(setting) => setting.ruled_out(files)?,
        Target::Profile(_) if about.profiles.is_none() => {
            "Requires power-profiles-daemon or TuneD, which is not running.".into()
        }
        _ => return None,
    };
    Some(Off::Because(reason))
}

/// A value that can stand in the tables below.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fixed {
    Switch(bool),
    Number(f64),
    Text(&'static str),
    /// It is left out of the file, so that the program chooses.
    Unset,
}

impl Fixed {
    pub fn val(self) -> Option<Val> {
        match self {
            Self::Switch(value) => Some(Val::Bool(value)),
            Self::Number(value) => Some(Val::Number(value)),
            Self::Text(value) => Some(Val::Text(value.into())),
            Self::Unset => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Kind {
    Switch,
    Slider {
        from: f64,
        to: f64,
        step: f64,
        unit: Unit,
    },
    Choice(&'static [(&'static str, Fixed)]),
    /// A command, with some to choose from.
    Program(&'static [Program]),
}

#[derive(Debug, Clone, Copy)]
pub enum Unit {
    Pixels,
    Milliseconds,
    Times,
    Plain,
}

impl Unit {
    pub fn write(self, value: f64) -> String {
        match self {
            Self::Pixels => format!("{value} px"),
            Self::Milliseconds => format!("{value} ms"),
            Self::Times => format!("{value}×"),
            Self::Plain => format!("{value}"),
        }
    }
}

#[derive(Debug)]
pub struct Program {
    pub title: &'static str,
    /// It only shows if its first word is installed.
    pub command: &'static str,
    /// For a terminal: what comes before the command of an app that needs one.
    pub before_apps: &'static str,
    /// It is a piece of this, and so is offered even without being installed.
    pub part: Option<Part>,
}

#[derive(Debug)]
pub struct Setting {
    pub page: Page,
    /// Settings with the same one go together.
    pub group: &'static str,
    pub which: Which,
    pub key: &'static str,
    pub title: &'static str,
    pub note: &'static str,
    pub kind: Kind,
    /// Other words for it, to find it by.
    pub words: &'static str,
    /// What it needs besides the program that it is a setting of.
    pub part: Option<Part>,
    /// It does nothing while another setting of the same program has this value.
    pub unless: Option<(&'static str, Fixed)>,
}

impl Setting {
    const fn words(mut self, words: &'static str) -> Self {
        self.words = words;
        self
    }

    const fn needs(mut self, part: Part) -> Self {
        self.part = Some(part);
        self
    }

    const fn unless(mut self, key: &'static str, value: Fixed) -> Self {
        self.unless = Some((key, value));
        self
    }

    fn find(which: Which, key: &str) -> Option<&'static Self> {
        SETTINGS
            .iter()
            .find(|setting| (setting.which, setting.key) == (which, key))
    }

    /// The program that is chosen, if it is one of those that are offered.
    fn program(&self, files: &Files) -> Option<&'static Program> {
        let Kind::Program(programs) = self.kind else {
            return None;
        };
        let command = self.text(files);
        programs.iter().find(|program| program.command == command)
    }

    /// Why another setting keeps this one from doing anything.
    fn ruled_out(&self, files: &Files) -> Option<String> {
        let (key, value) = self.unless?;
        if files.get(self.which, key) != value.val() {
            return None;
        }
        let other = Self::find(self.which, key)?;
        let Kind::Choice(choices) = other.kind else {
            return Some(format!("Requires {}.", other.title));
        };
        let (label, _) = choices.iter().find(|(_, known)| *known == value)?;
        Some(format!("Not used while {} is {label}.", other.title))
    }
}

const WAITS: &[(&str, Fixed)] = &[
    ("Never", Fixed::Number(0.0)),
    ("1 min", Fixed::Number(1.0)),
    ("2 min", Fixed::Number(2.0)),
    ("5 min", Fixed::Number(5.0)),
    ("10 min", Fixed::Number(10.0)),
    ("15 min", Fixed::Number(15.0)),
    ("30 min", Fixed::Number(30.0)),
];

const LATER: &str = "Requires a new login.";

const fn program(title: &'static str, command: &'static str) -> Program {
    Program {
        title,
        command,
        before_apps: "",
        part: None,
    }
}

const fn piece(title: &'static str, command: &'static str, part: Part) -> Program {
    Program {
        title,
        command,
        before_apps: "",
        part: Some(part),
    }
}

const fn terminal(title: &'static str, command: &'static str, before: &'static str) -> Program {
    Program {
        title,
        command,
        before_apps: before,
        part: None,
    }
}

const TERMINALS: &[Program] = &[
    terminal("foot", "foot", "foot"),
    terminal("kitty", "kitty", "kitty"),
    terminal("Alacritty", "alacritty", "alacritty -e"),
    terminal("Ghostty", "ghostty", "ghostty -e"),
    terminal("WezTerm", "wezterm", "wezterm start --"),
    terminal("Konsole", "konsole", "konsole -e"),
    terminal("Ptyxis", "ptyxis", "ptyxis --"),
    terminal("GNOME Terminal", "gnome-terminal", "gnome-terminal --"),
    terminal("Xfce Terminal", "xfce4-terminal", "xfce4-terminal -x"),
];

const LAUNCHERS: &[Program] = &[
    piece("tap-shell search", "bar", Part::Shell),
    program("fuzzel", "fuzzel"),
    program("wofi", "wofi --show drun"),
    program("rofi", "rofi -show drun"),
];

const LOCKERS: &[Program] = &[
    piece("tap-lock", "tap-lock", Part::Shell),
    program("swaylock", "swaylock --indicator-idle-visible -c 1e1e1e"),
];

const WALLPAPER_PROGRAMS: &[Program] = &[
    piece("tap-shell", "bar", Part::Shell),
    program("swaybg", "swaybg -m fill -i"),
];

const STYLES: &[(&str, Fixed)] = &[
    ("None", Fixed::Text("none")),
    ("Fade", Fixed::Text("fade")),
    ("Zoom", Fixed::Text("zoom")),
    ("Slide", Fixed::Text("slide")),
];

const fn setting(
    (page, group): (Page, &'static str),
    (which, key): (Which, &'static str),
    (title, note): (&'static str, &'static str),
    kind: Kind,
) -> Setting {
    Setting {
        page,
        group,
        which,
        key,
        title,
        note,
        kind,
        words: "",
        part: None,
        unless: None,
    }
}

const fn slider(from: f64, to: f64, step: f64, unit: Unit) -> Kind {
    Kind::Slider {
        from,
        to,
        step,
        unit,
    }
}

use Fixed::{Number, Text, Unset};
use Kind::{Choice, Switch};
use Unit::{Milliseconds, Pixels, Plain, Times};
use Which::{Keyboard, Shell, Tapwm};

const PICTURE: (Page, &str) = (Page::Wallpaper, "General");
const TOUCH: (Page, &str) = (Page::Bar, "Touch");
const APPEARANCE: (Page, &str) = (Page::Bar, "Appearance");
const FEATURES: (Page, &str) = (Page::Bar, "Features");
const PILLS: (Page, &str) = (Page::Shortcuts, "Appearance");
const IN_TERMINALS: (Page, &str) = (Page::Shortcuts, "Terminals");
const EDGES: (Page, &str) = (Page::Gestures, "Edge swipes");
const SPLIT: (Page, &str) = (Page::Windows, "Split view");
const OVERVIEW: (Page, &str) = (Page::Windows, "Overview");
const ALL_MOVES: (Page, &str) = (Page::Animations, "General");
const WINDOW_MOVES: (Page, &str) = (Page::Animations, "Windows");
const OTHER_MOVES: (Page, &str) = (Page::Animations, "Panels, keyboard and screen");
const TABLET: (Page, &str) = (Page::Screen, "Tablet screen");
const POWER: (Page, &str) = (Page::Power, "General");
const UNUSED: (Page, &str) = (Page::Power, "While not in use");
const LOCKS: (Page, &str) = (Page::Locking, "When to lock");
const LOCKER: (Page, &str) = (Page::Locking, "Program");
const MONITORS: (Page, &str) = (Page::Screen, "External monitors");
const TAPS: (Page, &str) = (Page::Touchpad, "Tapping and clicking");
const SPEEDS: (Page, &str) = (Page::Touchpad, "Scrolling and speed");
const SHOWS: (Page, &str) = (Page::Typing, "When it shows");
const KEYS: (Page, &str) = (Page::Typing, "Keys");
const SIZE: (Page, &str) = (Page::Size, "Size");
const HALVES: (Page, &str) = (Page::Size, "Split keyboard");
const KEY_COLORS: (Page, &str) = (Page::Size, "Colors");
const PROGRAMS: (Page, &str) = (Page::Programs, "Default programs");

/// All settings that have a row of their own.
///
/// A title names the thing that is set, as literally as possible: a noun, or what a switch does while
/// it is on. A note is for what the title cannot say: limits, units and what happens when it is off.
pub static SETTINGS: &[Setting] = &[
    setting(PICTURE, (Tapwm, "wallpaper-program"), ("Wallpaper program", "Shows the picture that is chosen here."), Kind::Program(WALLPAPER_PROGRAMS)).words("swaybg tap-shell provider background"),
    setting(PICTURE, (Tapwm, "moving-wallpaper"), ("Moving wallpaper", "Moves the wallpaper a little with the windows. The picture is enlarged by a quarter."), Switch).words("parallax background motion"),
    setting(TOUCH, (Shell, "start-anywhere"), ("Slide from anywhere on the bottom edge", "Off: a slide has to start on the bar."), Switch),
    setting(TOUCH, (Shell, "short-slides"), ("Short slide distance", "On: about 9 mm per window. Off: the width of one bar item per window."), Switch),
    setting(APPEARANCE, (Shell, "mode"), ("Layout", "Desktop shows window names, and previews under the mouse. Auto selects Desktop while a keyboard is attached."), Choice(&[("Auto", Text("auto")), ("Tablet", Text("tablet")), ("Desktop", Text("desktop"))])).words("tablet desktop"),
    setting(APPEARANCE, (Shell, "icons"), ("App icon colors", "Themed icons use the colors of the bar."), Choice(&[("Original", Text("color")), ("Themed", Text("themed"))])).words("monochrome themed"),
    setting(APPEARANCE, (Shell, "blur"), ("Background blur", "On: the bar and the control panel are see-through. This takes more work of the graphics chip."), Switch).words("transparent glass see-through opacity"),
    setting(APPEARANCE, (Shell, "clock"), ("Time and battery in the desktop layout", "Shown at the right end of the bar."), Switch).words("time date percent"),
    setting(APPEARANCE, (Shell, "tablet-clock"), ("Time and battery in the tablet layout", "Shown in the bottom right corner."), Switch).words("time date percent"),
    setting(APPEARANCE, (Shell, "keyboard-button"), ("On-screen keyboard button", "Shown on the bar, left of the time. Shows or hides the keyboard."), Switch).words("osk").needs(Part::Keyboard),
    setting(APPEARANCE, (Shell, "hours"), ("Time format", "Auto follows the language settings of the system."), Choice(&[("Auto", Text("auto")), ("12-hour", Text("12")), ("24-hour", Text("24"))])).words("clock 24h am pm"),
    setting(FEATURES, (Shell, "search"), ("App list and search", "Shown on Home, after the last window. Off: the default launcher is used."), Switch).words("launcher home drawer"),
    setting(FEATURES, (Shell, "weather-unit"), ("Weather temperature unit", "Auto follows the language settings of the system."), Choice(&[("Auto", Text("auto")), ("Celsius", Text("c")), ("Fahrenheit", Text("f"))])).words("home forecast celsius fahrenheit"),
    setting(FEATURES, (Shell, "tray"), ("Tray menus", "Adds the tray menu of an app to its windows on the bar. Requires a restart of tap-shell."), Switch).words("systray status icons"),
    setting(FEATURES, (Shell, "notifications"), ("Notifications", "Requires a restart of tap-shell."), Switch).words("alerts popups"),
    setting(FEATURES, (Shell, "progress"), ("Progress on bar items", "Fills the bar item of a window during downloads and builds. Terminals need tap-progress."), Switch).words("percent download build"),
    setting(PILLS, (Shell, "shortcut-labels"), ("Label", "Shorter labels are used if there is not enough room."), Choice(&[("Keys", Text("keys")), ("Names", Text("names")), ("Icons", Text("icons"))])).words("pills"),
    setting(PILLS, (Shell, "desktop-shortcuts"), ("Show with physical keyboard", "Off: hidden in the desktop layout."), Switch).words("pills"),
    setting(IN_TERMINALS, (Tapwm, "terminal-shortcuts"), ("Use terminal keys in terminals", "Copy sends Ctrl+Shift+C instead of Ctrl+C. Off: the same keys in all apps. Also applies to gestures."), Switch).words("copy paste ctrl"),
    setting(EDGES, (Tapwm, "edge-size"), ("Edge width", "An edge swipe has to start within this distance of the screen edge."), slider(5.0, 60.0, 5.0, Pixels)).words("sensitivity border"),
    setting(SPLIT, (Tapwm, "vertical-split-in-portrait"), ("Vertical split in portrait mode", "On: one window above the other. Off: side by side."), Switch).words("tile orientation"),
    setting(SPLIT, (Tapwm, "separator-width"), ("Divider width", "0 px hides the line. The handle remains."), slider(0.0, 20.0, 1.0, Pixels)).words("gap border separator handle"),
    setting(SPLIT, (Tapwm, "active-line-width"), ("Active window line width", "Line at the top edge of the active window. 0 px hides it."), slider(0.0, 10.0, 1.0, Pixels)).words("border focus highlight"),
    setting(OVERVIEW, (Tapwm, "overview.icons"), ("App icons", ""), Switch),
    setting(OVERVIEW, (Tapwm, "overview.names"), ("Labels", ""), Choice(&[("Window title", Text("title")), ("App name", Text("app")), ("None", Text("none"))])).words("titles"),
    setting(OVERVIEW, (Tapwm, "overview.icon-size"), ("Icon size", ""), slider(16.0, 64.0, 4.0, Pixels)).unless("overview.icons", Fixed::Switch(false)),
    setting(OVERVIEW, (Tapwm, "overview.text-size"), ("Label text size", ""), slider(10.0, 24.0, 1.0, Pixels)).words("font").unless("overview.names", Text("none")),
    setting(OVERVIEW, (Tapwm, "overview.buttons"), ("Pair and split buttons", "Shown below the windows."), Switch).words("pin side by side"),
    setting(OVERVIEW, (Tapwm, "overview.blur"), ("Wallpaper blur", "This takes more work of the graphics chip."), Switch).words("transparent glass"),
    setting(ALL_MOVES, (Tapwm, "animations.enabled"), ("Animations", "Off: disables all animations below."), Switch).words("motion effects reduce"),
    setting(ALL_MOVES, (Tapwm, "animations.speed"), ("Animation speed", ""), slider(0.25, 3.0, 0.25, Times)).words("faster slower duration").unless("animations.enabled", Fixed::Switch(false)),
    setting(WINDOW_MOVES, (Tapwm, "animations.window-open.style"), ("Window opening", ""), Choice(STYLES)).unless("animations.enabled", Fixed::Switch(false)),
    setting(WINDOW_MOVES, (Tapwm, "animations.window-close.style"), ("Window closing", ""), Choice(STYLES)).unless("animations.enabled", Fixed::Switch(false)),
    setting(WINDOW_MOVES, (Tapwm, "animations.slide.enabled"), ("Window scrolling", "Movement after a swipe, and when a window opens or closes."), Switch).unless("animations.enabled", Fixed::Switch(false)),
    setting(WINDOW_MOVES, (Tapwm, "animations.split.enabled"), ("Split view", ""), Switch).unless("animations.enabled", Fixed::Switch(false)),
    setting(WINDOW_MOVES, (Tapwm, "animations.overview.enabled"), ("Overview", ""), Switch).unless("animations.enabled", Fixed::Switch(false)),
    setting(OTHER_MOVES, (Tapwm, "animations.panel-open.style"), ("Panel opening", "Applies to launchers, panels and notifications."), Choice(STYLES)).unless("animations.enabled", Fixed::Switch(false)),
    setting(OTHER_MOVES, (Tapwm, "animations.panel-close.style"), ("Panel closing", "Applies to launchers, panels and notifications."), Choice(STYLES)).unless("animations.enabled", Fixed::Switch(false)),
    setting(OTHER_MOVES, (Tapwm, "animations.on-screen-keyboard.enabled"), ("On-screen keyboard", ""), Switch).needs(Part::Keyboard).unless("animations.enabled", Fixed::Switch(false)),
    setting(OTHER_MOVES, (Tapwm, "animations.rotation.enabled"), ("Screen rotation", ""), Switch).unless("animations.enabled", Fixed::Switch(false)),
    setting(TABLET, (Tapwm, "auto-rotate"), ("Auto-rotate", "Active while no keyboard is attached."), Switch).words("rotation orientation"),
    setting(TABLET, (Tapwm, "scale"), ("Scale", LATER), Choice(&[("Auto", Unset), ("100%", Number(1.0)), ("200%", Number(2.0)), ("300%", Number(3.0))])).words("zoom hidpi size resolution bigger"),
    setting(TABLET, (Tapwm, "show-touches"), ("Show touches", "Displays a dot under each finger."), Switch).words("dots recording taps"),
    setting(MONITORS, (Tapwm, "monitors.mode"), ("Mode", "Extend: separate windows. Mirror: same picture as the tablet."), Choice(&[("Extend", Text("extend")), ("Mirror", Text("mirror"))])).words("hdmi projector duplicate screen"),
    setting(MONITORS, (Tapwm, "monitors.position"), ("Position", "Relative to the tablet."), Choice(&[("Left", Text("left")), ("Right", Text("right")), ("Above", Text("above")), ("Below", Text("below"))])).words("hdmi arrange screen").unless("monitors.mode", Text("mirror")),
    setting(MONITORS, (Tapwm, "monitors.scale"), ("Scale", ""), Choice(&[("Auto", Unset), ("100%", Number(1.0)), ("125%", Number(1.25)), ("150%", Number(1.5)), ("200%", Number(2.0)), ("300%", Number(3.0))])).words("zoom hidpi resolution size"),
    setting(POWER, (Tapwm, "power-button"), ("Power button", "Applies to a short press."), Choice(&[("Sleep", Text("sleep")), ("Power menu", Text("power-menu")), ("Lock", Text("lock")), ("Screen off", Text("screen-off")), ("Power off", Text("power-off")), ("None", Text("nothing"))])).words("shutdown suspend"),
    setting(UNUSED, (Tapwm, "screen-off-after"), ("Turn off screen", "Does not lock."), Choice(WAITS)).words("idle timeout blank display inactivity dpms"),
    setting(UNUSED, (Tapwm, "sleep-after"), ("Sleep", "Also applies while charging."), Choice(WAITS)).words("suspend idle timeout standby inactivity"),
    setting(TAPS, (Tapwm, "touchpad.tap-to-click"), ("Tap to click", "1 finger: left click. 2 fingers: right click. 3 fingers: middle click."), Switch).words("mouse trackpad"),
    setting(TAPS, (Tapwm, "touchpad.tap-and-drag"), ("Tap and drag", "Tap, then touch again and move."), Switch).unless("touchpad.tap-to-click", Fixed::Switch(false)),
    setting(TAPS, (Tapwm, "touchpad.right-click"), ("Right-click area", "Where to press the touchpad for a right click."), Choice(&[("Bottom right corner", Text("corner")), ("Two fingers anywhere", Text("two-fingers"))])).words("mouse context menu secondary"),
    setting(TAPS, (Tapwm, "touchpad.disable-while-typing"), ("Disable while typing", ""), Switch).words("palm"),
    setting(SPEEDS, (Tapwm, "touchpad.natural-scrolling"), ("Natural scrolling", "Content moves in the same direction as the fingers."), Switch).words("reverse invert direction"),
    setting(SPEEDS, (Tapwm, "touchpad.pointer-speed"), ("Pointer speed", ""), slider(-1.0, 1.0, 0.1, Plain)).words("mouse sensitivity acceleration"),
    setting(SPEEDS, (Tapwm, "touchpad.scroll-speed"), ("Scroll speed", ""), slider(0.25, 3.0, 0.25, Times)).words("sensitivity"),
    setting(SPEEDS, (Tapwm, "touchpad.swipe-speed"), ("Swipe speed", "Applies to swipes with 3 or 4 fingers."), slider(0.25, 3.0, 0.25, Times)),
    setting(PROGRAMS, (Tapwm, "terminal"), ("Terminal", ""), Kind::Program(TERMINALS)).words("console shell foot kitty"),
    setting(PROGRAMS, (Tapwm, "launcher"), ("Launcher", ""), Kind::Program(LAUNCHERS)).words("fuzzel search apps"),
    setting(SHOWS, (Tapwm, "on-screen-keyboard-auto"), ("Show automatically", "Active while no physical keyboard is attached. Tap: a text field is tapped. Focus: a text field is active. Auto: all the time."), Choice(&[("Tap", Text("tap")), ("Focus", Text("focus")), ("Auto", Text("auto")), ("Never", Text("never"))])).words("popup appear hide text field").needs(Part::Keyboard),
    setting(KEYS, (Keyboard, "hold-keys"), ("Hold keys for more characters", "Accents and symbols. Off: letters repeat while they are held."), Switch).words("long press accents umlaut"),
    setting(KEYS, (Keyboard, "hold-delay"), ("Hold time", ""), slider(200.0, 1000.0, 50.0, Milliseconds)).words("long press duration").unless("hold-keys", Fixed::Switch(false)),
    setting(KEYS, (Keyboard, "slide-on-space"), ("Slide on Space to move the cursor", "Off: Space repeats while it is held."), Switch).words("cursor"),
    setting(KEYS, (Keyboard, "suggestions"), ("Word suggestions", "Above the keys, in apps that support it."), Switch).words("autocomplete prediction words spelling"),
    setting(SIZE, (Keyboard, "height"), ("Height", ""), slider(200.0, 500.0, 10.0, Pixels)).words("bigger smaller"),
    setting(SIZE, (Keyboard, "side-margin"), ("Side margins", "Empty space at the left and right of the keys."), slider(0.0, 300.0, 10.0, Pixels)).words("padding"),
    setting(HALVES, (Keyboard, "split"), ("Split keyboard", "Two halves at the screen edges. The split key also switches this."), Switch),
    setting(HALVES, (Keyboard, "split-width"), ("Split half width", "Width of the keys on each half."), slider(300.0, 600.0, 10.0, Pixels)).unless("split", Fixed::Switch(false)),
    setting(HALVES, (Keyboard, "split-over-windows"), ("Split keyboard overlaps windows", "Off: windows shrink to make room."), Switch).unless("split", Fixed::Switch(false)),
    setting(KEY_COLORS, (Keyboard, "theme"), ("Theme", "Auto follows the desktop theme."), Choice(&[("Auto", Text("auto")), ("Dark", Text("dark")), ("Light", Text("light"))])).words("dark mode light"),
    setting(LOCKS, (Tapwm, "lock-after"), ("Lock while not in use", ""), Choice(WAITS)).words("idle timeout inactivity screensaver"),
    setting(LOCKS, (Tapwm, "lock-on-sleep"), ("Lock on sleep", "Also locks when the cover closes."), Switch).words("suspend cover lid close password"),
    setting(LOCKER, (Tapwm, "lock-command"), ("Lock screen program", "tap-lock has the look of tap-shell, with its own config file."), Kind::Program(LOCKERS)).words("swaylock tap-lock password"),
];

impl Setting {
    pub fn text(&self, files: &Files) -> String {
        match files.get(self.which, self.key) {
            Some(Val::Text(text)) => text,
            _ => String::new(),
        }
    }

    pub fn number(&self, files: &Files) -> Option<f64> {
        let number = |val| match val {
            Val::Number(number) => Some(number),
            _ => None,
        };
        let now = files.get(self.which, self.key).and_then(number);
        now.or_else(|| files.default(self.which, self.key).and_then(number))
    }

    /// What sets it to a command. A terminal has to be known to tap-shell as well.
    pub fn set_program(&'static self, command: String) -> Act {
        let programs = match self.kind {
            Kind::Program(programs) => programs,
            _ => &[],
        };
        let known = programs.iter().find(|p| p.command == command);
        match known.filter(|p| !p.before_apps.is_empty()) {
            Some(known) => Act::Terminal(command, known.before_apps),
            None => Act::Set(self.which, self.key, Some(Val::Text(command))),
        }
    }

    /// What sets it to its default.
    pub fn go_back(&'static self, files: &Files) -> Act {
        match (self.kind, files.default(self.which, self.key)) {
            (Kind::Program(_), Some(Val::Text(command))) => self.set_program(command),
            (_, default) => Act::Set(self.which, self.key, default),
        }
    }

    pub fn is_changed(&self, files: &Files) -> bool {
        files.get(self.which, self.key) != files.default(self.which, self.key)
    }
}

/// Something to touch at the right end of a row, or below its name.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    Switch(bool),
    Slider {
        value: f64,
        from: f64,
        to: f64,
        step: f64,
        text: String,
    },
    Choice {
        labels: Vec<&'static str>,
        chosen: Option<usize>,
    },
    /// Opens something to choose from.
    Open(String),
    /// A part of a small picture of the screen, which is this high for its width.
    Area {
        area: Area,
        shape: f64,
    },
    Remove,
    Button,
    /// There is nothing to touch.
    Nothing,
}

/// What a row or picture is about.
#[derive(Debug, Clone)]
pub enum Target {
    Setting(&'static Setting),
    Gesture(Slot),
    KeyBinding(KeyBinding),
    AddKeyBinding,
    /// A program that starts along with tapwm, and where in the list it is.
    Startup(usize),
    AddStartup,
    /// One of the texts in a list.
    Listed(&'static List, String),
    /// Those that can be added, with what to call them.
    AddTo(&'static List, Vec<(String, String)>),
    Shortcut(OnBar),
    /// Names of those that are not on the bar.
    AddShortcut(Vec<String>),
    /// The place of a region, by the name of that.
    Region(String),
    RegionName(String),
    /// Gestures that the region does not have yet.
    AddGesture(Vec<Slot>),
    RemoveRegion(String),
    AddRegion,
    /// Whether the colors follow the wallpaper.
    Colors,
    /// Dark or light ones.
    Style,
    /// The folder where wallpapers are listed from.
    WallpaperFolder,
    /// Which of these power profiles to use.
    Profile(Vec<Profile>),
    Picture(Option<PathBuf>),
    Reset(Page),
    /// Something else is on another page.
    GoTo(Page),
}

impl Target {
    /// What it needs.
    fn parts(&self) -> [Option<Part>; 2] {
        match self {
            Self::Setting(setting) => [Part::of(setting.which), setting.part],
            Self::Listed(list, _) | Self::AddTo(list, _) => [Part::of(list.which), None],
            Self::Shortcut(_) | Self::AddShortcut(_) => [Some(Part::Shell), None],
            Self::Colors => [Some(Part::Matugen), None],
            _ => [None; 2],
        }
    }
}

/// Apps to choose from: what to call them, and their app IDs.
pub type Choices = Rc<[(String, String)]>;

/// A shortcut on the bar.
#[derive(Debug, Clone)]
pub struct OnBar {
    /// Where in the list it is.
    pub index: usize,
    /// Its name or keys.
    pub text: String,
    /// The apps with their own keys for it.
    pub own: Vec<(String, String)>,
    /// All apps.
    pub apps: Choices,
}

#[derive(Debug, Clone)]
pub enum Item {
    Heading(String),
    Text(String),
    Row {
        title: String,
        note: String,
        control: Control,
        target: Target,
        /// What sets it back to its default, if it differs from that.
        back: Option<Box<Act>>,
    },
    Picture {
        path: Option<PathBuf>,
        chosen: bool,
    },
    /// Most settings of the page do nothing without this.
    Missing(Part),
}

/// What else there is to know than the files.
#[derive(Debug, Clone)]
pub struct About {
    pub folders: Vec<Folder>,
    /// What is not installed.
    pub missing: Vec<Part>,
    /// The colors of the bar are light ones.
    pub is_light: bool,
    /// `None` if nothing here can switch them.
    pub profiles: Option<Profiles>,
    /// Those that are installed.
    pub apps: Vec<App>,
    /// The app IDs of open windows.
    pub open: Vec<String>,
    /// Those of the on-screen keyboard, with their titles.
    pub languages: Vec<(String, String)>,
    /// How high the screen is for its width.
    pub shape: f64,
}

impl Default for About {
    fn default() -> Self {
        Self {
            folders: Vec::new(),
            missing: Vec::new(),
            is_light: false,
            profiles: None,
            apps: Vec::new(),
            open: Vec::new(),
            languages: tap_keyboard::languages::all(None),
            shape: 2.0 / 3.0,
        }
    }
}

impl About {
    /// What to say about something that can be changed, but needs this.
    fn without(&self, part: Option<Part>, files: &Files) -> Option<String> {
        let part = part.filter(|part| self.missing.contains(part))?;
        Some(part.reason_in(files))
    }

    fn app_name(&self, app_id: &str) -> String {
        let app = self.apps.iter().find(|app| app.is_called(app_id));
        app.map_or(app_id, |app| &app.name).into()
    }

    /// Apps to choose from, but not those that are listed already.
    fn choices(&self, listed: &[String]) -> Vec<(String, String)> {
        // An open window says for certain what its app calls itself, so those come first.
        let is_same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        let open = self.open.iter();
        let open = open.filter(|open| !listed.iter().any(|app_id| is_same(app_id, open)));
        let open = open.map(|open| (format!("{} (open)", self.app_name(open)), open.clone()));
        let is_known = |app: &&App| {
            let mut known = listed.iter().chain(&self.open);
            known.any(|app_id| app.is_called(app_id))
        };
        let others = self.apps.iter().filter(|app| !is_known(app));
        let others = others.map(|app| (app.name.clone(), app.id.clone()));
        open.chain(others).collect()
    }
}

/// The one that is showing, as far as the settings say.
pub fn wallpaper(files: &Files) -> Option<PathBuf> {
    if let Some(Val::Text(path)) = files.get(Which::Tapwm, "wallpaper") {
        if !path.is_empty() {
            return Some(expand(&path));
        }
    }
    let startup = files.list(Which::Tapwm, "startup");
    let command = startup.into_iter().find(|command| is_wallpaper(command))?;
    let words: Vec<&str> = command.split_whitespace().collect();
    let at = words.iter().position(|w| ["-i", "--image"].contains(w))?;
    let path = words.get(at + 1)?.trim_matches(['"', '\'']);
    Some(expand(path))
}

/// The custom folder where wallpapers are looked for, if one is set.
pub fn wallpaper_folder(files: &Files) -> Option<PathBuf> {
    let Val::Text(path) = files.get(Which::Tapwm, "wallpaper-folder")? else {
        return None;
    };
    let path = path.trim();
    (!path.is_empty()).then(|| expand(path))
}

/// Write a path under `$HOME` with `~`.
pub fn shorten_home(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME") {
        let home = Path::new(&home);
        if path == home {
            return "~".into();
        }
        if let Ok(rest) = path.strip_prefix(home) {
            return format!("~/{}", rest.display());
        }
    }
    path.display().to_string()
}

fn expand(path: &str) -> PathBuf {
    if let Some(home) = std::env::var_os("HOME") {
        if path == "~" {
            return PathBuf::from(home);
        }
        if let Some(rest) = path.strip_prefix("~/") {
            return Path::new(&home).join(rest);
        }
    }
    path.into()
}

/// Whether a command in `startup` does nothing but show a wallpaper.
pub fn is_wallpaper(command: &str) -> bool {
    let program = command.split_whitespace().next().unwrap_or_default();
    let is_simple = !command.contains([';', '&', '|']);
    is_simple && program.rsplit('/').next() == Some("swaybg")
}

pub fn colors_follow(files: &Files) -> bool {
    Which::ALL
        .into_iter()
        .any(|which| files.dir(which).join("colors.toml").exists())
}

pub fn items(page: Page, files: &Files, about: &About) -> Vec<Item> {
    let mut items = Vec::new();
    for (path, problem) in files.problems() {
        items.push(Item::Text(format!(
            "{} contains an error. Its settings cannot be changed here. {}",
            path.display(),
            problem.lines().next().unwrap_or_default()
        )));
    }
    let missing = page.section().part;
    let missing = missing.filter(|part| about.missing.contains(part));
    if let Some(part) = missing {
        items.push(Item::Missing(part));
    }
    let mut group = "";
    if page == Page::Power {
        group = POWER.1;
        items.push(Item::Heading(group.into()));
        items.push(profile_row(about.profiles.as_ref()));
    }
    if page == Page::Shortcuts {
        add_shortcuts(&mut items, files, about);
    }
    for setting in SETTINGS.iter().filter(|setting| setting.page == page) {
        if setting.group != group {
            group = setting.group;
            items.push(Item::Heading(group.into()));
        }
        items.push(row(setting, files, about));
    }
    match page {
        Page::Wallpaper => add_pictures(&mut items, files, about),
        Page::Gestures => add_gestures(&mut items, files, about),
        Page::Regions => add_regions(&mut items, files, about),
        Page::Keys => add_keys(&mut items, files, about),
        Page::Windows => add_floating(&mut items, files, about),
        Page::Languages => add_languages(&mut items, files, about),
        Page::Programs => add_startup(&mut items, files),
        Page::Power => {
            items.push(Item::Heading(String::new()));
            items.push(button("Lock screen settings", Target::GoTo(Page::Locking)));
        }
        _ => {}
    }
    let has_defaults = ![Page::Wallpaper, Page::Regions, Page::Languages].contains(&page);
    if has_defaults && missing.is_none() {
        let is_changed = |item: &&Item| matches!(item, Item::Row { back: Some(_), .. });
        let is_list_changed = page == Page::Shortcuts
            && files.list(Which::Shell, ON_BAR) != files.default_list(Which::Shell, ON_BAR);
        let changed = items.iter().filter(is_changed).count() + usize::from(is_list_changed);
        let mut note: String = match changed {
            0 => "All settings on this page have their default values.".into(),
            1 => "1 setting on this page is changed.".into(),
            count => format!("{count} settings on this page are changed."),
        };
        note.push_str(match page {
            Page::Programs => " Startup programs are not reset.",
            Page::Windows => " Always-floating apps are not reset.",
            _ => "",
        });
        items.push(Item::Heading(String::new()));
        items.push(Item::Row {
            title: "Reset page to defaults".into(),
            note,
            control: Control::Button,
            target: Target::Reset(page),
            back: None,
        });
    }
    items
}

fn row(setting: &'static Setting, files: &Files, about: &About) -> Item {
    let now = files.get(setting.which, setting.key);
    let control = match setting.kind {
        Kind::Switch => Control::Switch(now == Some(Val::Bool(true))),
        Kind::Slider {
            from,
            to,
            step,
            unit,
        } => {
            let value = setting.number(files).unwrap_or(from);
            Control::Slider {
                value,
                from,
                to,
                step,
                text: unit.write(value),
            }
        }
        Kind::Choice(choices) => Control::Choice {
            labels: choices.iter().map(|(label, _)| *label).collect(),
            chosen: choices.iter().position(|(_, value)| value.val() == now),
        },
        Kind::Program(_) => {
            let command = setting.text(files);
            Control::Open(match setting.program(files) {
                Some(known) => known.title.into(),
                None if command.is_empty() => "None".into(),
                None => command,
            })
        }
    };
    let part = setting.program(files).and_then(|program| program.part);
    let note = about.without(part, files);
    Item::Row {
        title: setting.title.into(),
        note: note.unwrap_or_else(|| setting.note.into()),
        control,
        target: Target::Setting(setting),
        back: setting
            .is_changed(files)
            .then(|| setting.go_back(files).into()),
    }
}

fn add_gestures(items: &mut Vec<Item>, files: &Files, about: &About) {
    let regions = files.regions();
    let has_page = |slot: &Slot| {
        let mut names = regions.iter().map(|region| &region.name);
        names.any(|name| slot.region.as_ref() == Some(name))
    };
    let mut used = files.gestures();
    used.retain(|(slot, _)| !has_page(slot));
    let defaults = files.default_gestures();
    for group in gestures::groups(&used) {
        items.push(Item::Heading(group.title));
        for (title, slot) in group.slots {
            let find = |all: &[(Slot, Doing)]| {
                let found = all.iter().find(|(known, _)| *known == slot);
                found.map_or(Doing::nothing(), |(_, doing)| doing.clone())
            };
            let (doing, default) = (find(&used), find(&defaults));
            let back = if slot.region.is_some() {
                // Somebody wrote these into the file, and a tap must not lose them.
                None
            } else {
                let is_changed = doing != default;
                is_changed.then(|| Act::Gesture(slot.clone(), default).into())
            };
            items.push(gesture(title, (slot, &doing), back, (files, about)));
        }
    }
}

fn gesture(
    title: String,
    (slot, doing): (Slot, &Doing),
    back: Option<Box<Act>>,
    (files, about): (&Files, &About),
) -> Item {
    let part = match doing {
        Doing::Action(name) => Part::for_action(name, files),
        _ => None,
    };
    Item::Row {
        title,
        note: about.without(part, files).unwrap_or_default(),
        control: Control::Open(doing.label()),
        target: Target::Gesture(slot),
        back,
    }
}

fn add_keys(items: &mut Vec<Item>, files: &Files, about: &About) {
    items.push(Item::Text(
        "In a nested window, Super shortcuts (without Alt) use Alt instead. Ctrl+Alt+F1 to F12 \
         always switch virtual terminals."
            .into(),
    ));
    let used = files.key_bindings();
    let defaults = files.default_key_bindings();
    for group in bindings::groups(&used, &defaults) {
        items.push(Item::Heading(group.title.into()));
        for binding in group.bindings {
            let default = defaults
                .iter()
                .find(|known| bindings::same_keys(&known.keys, &binding.keys));
            let is_changed = default.is_none_or(|default| !binding.matches(default));
            let back = is_changed.then(|| Act::ResetKeyBinding(binding.keys.clone()).into());
            let part = match &binding.doing {
                Doing::Action(name) => Part::for_action(name, files),
                _ => None,
            };
            let note = about.without(part, files).unwrap_or_else(|| {
                if binding.doing != Doing::nothing() && binding.works_when_locked() {
                    "Works on lock screen".into()
                } else {
                    String::new()
                }
            });
            let title = bindings::label(&binding.keys);
            let value = bindings::action_label(&binding.doing);
            items.push(Item::Row {
                title,
                note,
                control: Control::Open(value),
                target: Target::KeyBinding(binding),
                back,
            });
        }
    }
    items.push(Item::Heading(String::new()));
    items.push(button("Add shortcut", Target::AddKeyBinding));
}

/// Something to touch without a value of its own.
fn button(title: &str, target: Target) -> Item {
    Item::Row {
        title: title.into(),
        note: String::new(),
        control: Control::Button,
        target,
        back: None,
    }
}

fn add_regions(items: &mut Vec<Item>, files: &Files, about: &About) {
    items.push(Item::Text(
        "Parts of the screen with their own gestures, which take precedence over others. They do not \
         cover the bar of tap-shell."
            .into(),
    ));
    let used = files.gestures();
    for region in files.regions() {
        let row = |title: String, control, target| Item::Row {
            title,
            note: String::new(),
            control,
            target,
            back: None,
        };
        let name = region.name;
        items.push(Item::Heading(name.clone()));
        let area = Control::Area {
            area: region.area,
            shape: about.shape,
        };
        items.push(row("Area".into(), area, Target::Region(name.clone())));
        let own = |slot: &Slot| slot.region.as_ref() == Some(&name);
        for (slot, doing) in used.iter().filter(|(slot, _)| own(slot)) {
            let title = slot.moves_label();
            items.push(gesture(title, (slot.clone(), doing), None, (files, about)));
        }
        let is_free = |slot: &Slot| !used.iter().any(|(known, _)| known == slot);
        let free = gestures::in_region(&name).filter(is_free).collect();
        items.push(button("Add gesture", Target::AddGesture(free)));
        let shown = Control::Open(name.clone());
        items.push(row("Name".into(), shown, Target::RegionName(name.clone())));
        items.push(button("Remove region", Target::RemoveRegion(name)));
    }
    items.push(Item::Heading(String::new()));
    items.push(button("Add region", Target::AddRegion));
}

/// A setting with a list of texts, each of them once.
#[derive(Debug, PartialEq)]
pub struct List {
    pub which: Which,
    pub key: &'static str,
    /// The title of the sheet to add one.
    pub add: &'static str,
    /// What one that is not on that sheet is called, if there can be others.
    pub other: Option<&'static str>,
    /// Other words for it, to find it by.
    pub words: &'static str,
}

/// The app IDs of apps that always float.
pub static FLOATING: List = List {
    which: Tapwm,
    key: "floating-apps",
    add: "Add always-floating app",
    other: Some("app ID"),
    words: "dialog popup",
};

/// What the on-screen keyboard has letters and words for.
pub static LANGUAGES: List = List {
    which: Keyboard,
    key: "layouts",
    add: "Add language",
    other: None,
    // Their titles are in the languages themselves.
    words:
        "layout qwerty locale czech danish german english spanish french italian dutch norwegian \
            polish portuguese finnish swedish greek russian ukrainian",
};

fn add_languages(items: &mut Vec<Item>, files: &Files, about: &About) {
    items.push(Item::Heading("Languages".into()));
    items.push(Item::Text(
        "With more than one, a key with a globe switches between them.".into(),
    ));
    let listed = files.list(LANGUAGES.which, LANGUAGES.key);
    for id in &listed {
        let known = about.languages.iter().find(|(known, _)| known == id);
        items.push(Item::Row {
            title: known.map_or(id, |(_, title)| title).clone(),
            note: String::new(),
            // The keyboard needs one.
            control: if listed.len() > 1 {
                Control::Remove
            } else {
                Control::Nothing
            },
            target: Target::Listed(&LANGUAGES, id.clone()),
            back: None,
        });
    }
    let others = about
        .languages
        .iter()
        .filter(|(id, _)| !listed.contains(id));
    let choices = others.map(|(id, title)| (title.clone(), id.clone()));
    let choices = Target::AddTo(&LANGUAGES, choices.collect());
    items.push(button("Add language", choices));
}

fn add_floating(items: &mut Vec<Item>, files: &Files, about: &About) {
    items.push(Item::Heading("Always-floating apps".into()));
    items.push(Item::Text(
        "Applies to windows that open after the change.".into(),
    ));
    let listed = files.list(FLOATING.which, FLOATING.key);
    for app_id in &listed {
        let name = about.app_name(app_id);
        let is_named = name != *app_id;
        items.push(Item::Row {
            title: name,
            note: if is_named { app_id } else { "" }.into(),
            control: Control::Remove,
            target: Target::Listed(&FLOATING, app_id.clone()),
            back: None,
        });
    }
    let choices = about.choices(&listed);
    items.push(button("Add app", Target::AddTo(&FLOATING, choices)));
}

/// The setting with what is on the bar.
pub const ON_BAR: &str = "shortcuts";

fn add_shortcuts(items: &mut Vec<Item>, files: &Files, about: &About) {
    items.push(Item::Heading("Shortcuts on the bar".into()));
    let known = files.shortcuts();
    let defaults = files.default_shortcuts();
    let on_bar = files.list(Which::Shell, ON_BAR);
    let apps: Choices = about.choices(&[]).into();
    for (index, text) in on_bar.iter().enumerate() {
        let shortcut = known.iter().find(|shortcut| shortcut.name == *text);
        let (title, note, value) = match shortcut {
            Some(shortcut) => {
                let terminal = shortcut.get(&For::Terminals);
                let note = terminal.map(|keys| format!("Terminals: {}", shortcuts::label(keys)));
                let keys = shortcuts::label(&shortcut.keys);
                (text.clone(), note.unwrap_or_default(), keys)
            }
            None if shortcuts::is_valid(text) => {
                (shortcuts::tidy(text), String::new(), "Custom keys".into())
            }
            None => (text.clone(), String::new(), "Unknown".into()),
        };
        let default = defaults.iter().find(|default| default.name == *text);
        let is_changed = default.is_some() && default != shortcut;
        let own = shortcut.map_or(&[][..], |shortcut| &shortcut.apps);
        let own = own.iter().map(|(id, _)| (about.app_name(id), id.clone()));
        items.push(Item::Row {
            title,
            note,
            control: Control::Open(value),
            target: Target::Shortcut(OnBar {
                index,
                text: text.clone(),
                own: own.collect(),
                apps: apps.clone(),
            }),
            back: is_changed.then(|| Act::ResetShortcut(text.clone()).into()),
        });
    }
    let others = known.into_iter().map(|shortcut| shortcut.name);
    let others = others.filter(|name| !on_bar.contains(name)).collect();
    items.push(button("Add shortcut", Target::AddShortcut(others)));
}

fn profile_row(profiles: Option<&Profiles>) -> Item {
    let Profiles { all, active } = &profiles.cloned().unwrap_or_else(Profiles::unknown);
    let is_changed = active.is_some_and(|active| active != Profile::Balanced);
    Item::Row {
        title: "Power profile".into(),
        note: "Power saver: longer battery life. Performance: higher speed.".into(),
        control: Control::Choice {
            labels: all.iter().map(|profile| profile.title()).collect(),
            chosen: all.iter().position(|profile| Some(*profile) == *active),
        },
        target: Target::Profile(all.clone()),
        back: is_changed.then(|| Act::Profile(Profile::Balanced).into()),
    }
}

fn add_startup(items: &mut Vec<Item>, files: &Files) {
    items.push(Item::Heading("Startup programs".into()));
    items.push(Item::Text(LATER.into()));
    let startup = files.list(Which::Tapwm, "startup");
    for (index, command) in startup.into_iter().enumerate() {
        items.push(Item::Row {
            title: command,
            note: String::new(),
            control: Control::Remove,
            target: Target::Startup(index),
            back: None,
        });
    }
    items.push(button("Add command", Target::AddStartup));
}

fn add_pictures(items: &mut Vec<Item>, files: &Files, about: &About) {
    let follow = colors_follow(files);
    items.push(Item::Row {
        title: "Colors from wallpaper".into(),
        note: "Applies to the bar, on-screen keyboard, window divider and this app.".into(),
        control: Control::Switch(follow),
        target: Target::Colors,
        back: follow.then(|| Act::Colors(false).into()),
    });
    items.push(Item::Row {
        title: "Theme".into(),
        note: "Also applies to apps that follow the desktop theme.".into(),
        control: Control::Choice {
            labels: vec!["Dark", "Light"],
            chosen: Some(about.is_light.into()),
        },
        target: Target::Style,
        back: about.is_light.then(|| Act::Light(false).into()),
    });
    let custom_folder = wallpaper_folder(files);
    let shown_folder = custom_folder
        .as_deref()
        .map_or_else(|| "Default".into(), shorten_home);
    items.push(Item::Row {
        title: "Pictures folder".into(),
        note: "Folder shown below for choosing a wallpaper.".into(),
        control: Control::Open(shown_folder),
        target: Target::WallpaperFolder,
        back: custom_folder.map(|_| Act::WallpaperFolder(None).into()),
    });
    let now = wallpaper(files);
    let mut is_first = true;
    for folder in &about.folders {
        items.push(Item::Heading(folder.title.clone()));
        if std::mem::take(&mut is_first) {
            items.push(Item::Picture {
                path: None,
                chosen: now.is_none(),
            });
        }
        if folder.pictures.is_empty() {
            items.push(Item::Text(format!(
                "No pictures in {}.",
                folder.path.display()
            )));
        }
        items.extend(folder.pictures.iter().map(|path| Item::Picture {
            path: Some(path.clone()),
            chosen: now.as_ref() == Some(path),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_exists_and_its_default_can_be_chosen() {
        let files = Files::new(Path::new("/nowhere"));
        for setting in SETTINGS {
            let key = setting.key;
            let default = files.default(setting.which, key);
            match setting.kind {
                Kind::Switch => assert!(matches!(default, Some(Val::Bool(_))), "{key}"),
                Kind::Slider { from, to, step, .. } => {
                    let default = setting.number(&files).expect(key);
                    assert!((from..=to).contains(&default), "{key}");
                    let steps = (default - from) / step;
                    assert!((steps - steps.round()).abs() < 1e-9, "{key}");
                }
                Kind::Choice(choices) => {
                    let mut values = choices.iter().map(|(_, value)| value.val());
                    assert!(values.any(|value| value == default), "{key}");
                }
                Kind::Program(programs) => {
                    let default = setting.text(&files);
                    assert!(programs.iter().any(|p| p.command == default), "{key}");
                }
            }
        }
    }

    /// How many rows are marked as changed, and what sets the first one back.
    fn changed(page: Page, files: &Files) -> (usize, Option<Act>) {
        let items = items(page, files, &About::default());
        let mut backs = items.into_iter().filter_map(|item| match item {
            Item::Row {
                back: Some(back), ..
            } => Some(*back),
            _ => None,
        });
        let first = backs.next();
        (backs.count() + usize::from(first.is_some()), first)
    }

    #[test]
    fn what_differs_from_the_defaults_is_marked() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = Files::new(dir.path());
        for page in Page::ALL {
            assert_eq!(changed(page, &files), (0, None), "{page:?}");
        }
        let two = Val::Number(2.0);
        files.set(Which::Tapwm, "scale", Some(&two)).unwrap();
        let back = Act::Set(Which::Tapwm, "scale", None);
        assert_eq!(changed(Page::Screen, &files), (1, Some(back)));

        let slot = Slot::anywhere(3, "swipe", "down");
        files.set_gesture(&slot, &Doing::nothing()).unwrap();
        let back = Act::Gesture(slot, Doing::Action("overview".into()));
        assert_eq!(changed(Page::Gestures, &files), (1, Some(back)));
        // A tap must not lose a gesture that somebody wrote into the file.
        let corner = Slot {
            region: Some("corner".into()),
            ..Slot::anywhere(2, "tap", "")
        };
        files.set_gesture(&corner, &Doing::Run("x".into())).unwrap();
        assert_eq!(changed(Page::Gestures, &files).0, 1);

        // Apps that need a terminal have to get the default one, too.
        let kitty = Val::Text("kitty".into());
        files.set(Which::Tapwm, "terminal", Some(&kitty)).unwrap();
        let back = Act::Terminal("foot".into(), "foot");
        assert_eq!(changed(Page::Programs, &files), (1, Some(back)));
    }

    #[test]
    fn a_changed_shortcut_is_marked() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = Files::new(dir.path());
        let keys = shortcuts::Choice::Keys("Alt+W".into());
        let app = For::App("emacs".into());
        files.set_keys("Copy", &app, keys).unwrap();
        let back = Act::ResetShortcut("Copy".into());
        assert_eq!(changed(Page::Shortcuts, &files), (1, Some(back)));
        for text in ["f5", "nothing"] {
            files.add_to_list(Which::Shell, ON_BAR, text).unwrap();
        }
        // The list itself counts, too.
        let mut rows = Vec::new();
        for item in items(Page::Shortcuts, &files, &About::default()) {
            match item {
                Item::Row {
                    title,
                    note,
                    control: Control::Open(value),
                    ..
                } => rows.push([title, note, value]),
                Item::Row {
                    note,
                    target: Target::Reset(_),
                    ..
                } => assert_eq!(note, "2 settings on this page are changed."),
                _ => {}
            }
        }
        let wanted = [
            ["Copy", "Terminals: Ctrl+Shift+C", "Ctrl+C"],
            ["Paste", "Terminals: Ctrl+Shift+V", "Ctrl+V"],
            ["Undo", "Terminals: Not available", "Ctrl+Z"],
            ["F5", "", "Custom keys"],
            ["nothing", "", "Unknown"],
        ];
        assert_eq!(rows, wanted);
    }

    #[test]
    fn apps_that_can_float_are_offered_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = Files::new(dir.path());
        for app_id in ["org.Mail", "other"] {
            files
                .add_to_list(FLOATING.which, FLOATING.key, app_id)
                .unwrap();
        }
        let app = |id: &str, name: &str, class: Option<&str>| App {
            id: id.into(),
            name: name.into(),
            class: class.map(Into::into),
            ..App::default()
        };
        let about = About {
            apps: vec![
                app("org.Mail", "Mail", None),
                app("maps", "Maps", Some("Maps-window")),
                app("notes", "Notes", None),
            ],
            open: ["maps-window", "unknown", "org.mail"]
                .map(Into::into)
                .into(),
            ..About::default()
        };
        let mut rows = Vec::new();
        let mut offered = Vec::new();
        for item in items(Page::Windows, &files, &about) {
            if let Item::Row {
                title,
                note,
                target,
                ..
            } = item
            {
                match target {
                    Target::Listed(..) => rows.push((title, note)),
                    Target::AddTo(_, apps) => offered = apps,
                    _ => {}
                }
            }
        }
        let pairs = |all: &[(&str, &str)]| -> Vec<(String, String)> {
            let all = all.iter().map(|(a, b)| (a.to_string(), b.to_string()));
            all.collect()
        };
        assert_eq!(rows, pairs(&[("Mail", "org.Mail"), ("other", "")]));
        let wanted = [
            ("Maps (open)", "maps-window"),
            ("unknown (open)", "unknown"),
            ("Notes", "notes"),
        ];
        assert_eq!(offered, pairs(&wanted));
    }

    #[test]
    fn a_power_profile_other_than_the_usual_one_is_marked() {
        let files = Files::new(Path::new("/nowhere"));
        let page = |profiles| {
            let about = About {
                profiles,
                ..About::default()
            };
            items(Page::Power, &files, &about)
        };
        let row = |profiles| match page(profiles).swap_remove(1) {
            Item::Row {
                control: Control::Choice { chosen, .. },
                back,
                ..
            } => (chosen, back.map(|back| *back)),
            other => panic!("{other:?}"),
        };
        assert_eq!(row(None), (None, None));
        let mut profiles = Profiles::unknown();
        assert_eq!(row(Some(profiles.clone())), (None, None));
        profiles.active = Some(Profile::Balanced);
        assert_eq!(row(Some(profiles.clone())), (Some(1), None));
        profiles.active = Some(Profile::PowerSaver);
        let back = Act::Profile(Profile::Balanced);
        assert_eq!(row(Some(profiles)), (Some(0), Some(back)));
    }

    /// The reasons on a page, by title.
    fn reasons(page: Page, files: &Files, about: &About) -> Vec<(String, String)> {
        let rows = items(page, files, about).into_iter();
        rows.filter_map(|item| match item {
            Item::Row { title, target, .. } => Some((title, off(&target, files, about)?.reason())),
            _ => None,
        })
        .collect()
    }

    #[test]
    fn what_does_nothing_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = Files::new(dir.path());
        let mut about = About {
            profiles: Some(Profiles::unknown()),
            ..About::default()
        };
        let mirror = Val::Text("mirror".into());
        files
            .set(Which::Tapwm, "monitors.mode", Some(&mirror))
            .unwrap();
        let [position] = &reasons(Page::Screen, &files, &about)[..] else {
            panic!("more than one");
        };
        assert!(position.1.starts_with("Not used while "), "{position:?}");
        assert_eq!(reasons(Page::Size, &files, &about).len(), 2);
        files
            .set(Which::Keyboard, "split", Some(&Val::Bool(true)))
            .unwrap();
        assert_eq!(reasons(Page::Size, &files, &about), []);

        about.missing = vec![Part::Tapboard, Part::Keyboard];
        let settings = SETTINGS.iter().filter(|setting| setting.page == Page::Size);
        let all = reasons(Page::Size, &files, &about);
        assert_eq!(all.len(), settings.count());
        // It is a setting of tapwm, but about the keyboard.
        assert_eq!(reasons(Page::Typing, &files, &about).len(), 5);
        let reason = "Requires tapboard, which is not installed.".to_string();
        assert!(all.iter().all(|(_, why)| *why == reason));
        let button = ("On-screen keyboard button".to_string(), reason);
        assert!(reasons(Page::Bar, &files, &about).contains(&button));
    }

    #[test]
    fn a_gesture_for_something_missing_can_be_changed() {
        let files = Files::new(Path::new("/nowhere"));
        let about = About {
            missing: vec![Part::Shell],
            ..About::default()
        };
        assert_eq!(reasons(Page::Gestures, &files, &about), []);
        let mut notes = Vec::new();
        for item in items(Page::Gestures, &files, &about) {
            match item {
                Item::Row {
                    note,
                    control: Control::Open(doing),
                    ..
                } if !note.is_empty() => notes.push(doing),
                _ => {}
            }
        }
        assert!(notes.contains(&"Toggle control panel".into()), "{notes:?}");
        assert!(!notes.contains(&"Overview".into()));
    }

    #[test]
    fn every_page_is_in_one_section() {
        let pages = SECTIONS.iter().flat_map(|section| section.pages);
        assert!(pages.eq(Page::ALL.iter()));
        // What another setting rules out has to exist.
        for (which, key) in SETTINGS.iter().filter_map(|s| Some((s.which, s.unless?.0))) {
            assert!(Setting::find(which, key).is_some(), "{key}");
        }
    }

    #[test]
    fn the_wallpaper_is_found_in_the_startup_list_too() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = Files::new(dir.path());
        assert_eq!(wallpaper(&files), None);
        let command = "/usr/bin/swaybg -m fill -i '/a/b.jpg'";
        files.add_to_list(Which::Tapwm, "startup", command).unwrap();
        assert_eq!(wallpaper(&files), Some("/a/b.jpg".into()));
        let path = Val::Text("/c.png".into());
        files.set(Which::Tapwm, "wallpaper", Some(&path)).unwrap();
        assert_eq!(wallpaper(&files), Some("/c.png".into()));
        assert!(!is_wallpaper("sleep 2; swaybg -i x"));
        assert!(!is_wallpaper("mako"));
    }

    #[test]
    fn keyboard_reason_matches_configured_program() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = Files::new(dir.path());
        let about = About {
            missing: vec![Part::Keyboard],
            ..About::default()
        };

        files
            .set(
                Which::Tapwm,
                "on-screen-keyboard",
                Some(&Val::Text(String::new())),
            )
            .unwrap();
        assert!(Part::missing(&files).contains(&Part::Keyboard));
        let expected = (
            "On-screen keyboard button".to_string(),
            "No on-screen keyboard program is set.".to_string(),
        );
        assert!(reasons(Page::Bar, &files, &about).contains(&expected));

        let other = Val::Text("/usr/bin/wvkbd-mobintl -L 300".into());
        files
            .set(Which::Tapwm, "on-screen-keyboard", Some(&other))
            .unwrap();
        let expected = (
            "On-screen keyboard button".to_string(),
            "Requires wvkbd-mobintl, which is not installed.".to_string(),
        );
        assert!(reasons(Page::Bar, &files, &about).contains(&expected));
    }

    #[test]
    fn colors_follow_checks_all_programs() {
        for which in Which::ALL {
            let dir = tempfile::tempdir().unwrap();
            let files = Files::new(dir.path());
            assert!(!colors_follow(&files));
            std::fs::create_dir_all(files.dir(which)).unwrap();
            std::fs::write(files.dir(which).join("colors.toml"), "").unwrap();
            assert!(colors_follow(&files), "{which:?}");
        }
    }

    #[test]
    fn theme_toggle_works_without_matugen_or_colors_file() {
        let dir = tempfile::tempdir().unwrap();
        let files = Files::new(dir.path());
        let about = About {
            missing: vec![Part::Matugen],
            ..About::default()
        };
        assert!(!colors_follow(&files));
        assert_eq!(off(&Target::Style, &files, &about), None);
        assert_eq!(
            off(&Target::Colors, &files, &about),
            Some(Off::Missing(Part::Matugen))
        );
    }

    #[test]
    fn changed_and_custom_key_bindings_are_marked() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = Files::new(dir.path());
        assert_eq!(changed(Page::Keys, &files), (0, None));
        files
            .set_key_binding(&KeyBinding {
                keys: "Super+Q".into(),
                doing: Doing::nothing(),
                when_locked: None,
            })
            .unwrap();
        assert_eq!(
            changed(Page::Keys, &files),
            (1, Some(Act::ResetKeyBinding("Super+Q".into())))
        );
        files
            .set_key_binding(&KeyBinding {
                keys: "Power".into(),
                doing: Doing::Action("sleep".into()),
                when_locked: None,
            })
            .unwrap();
        assert_eq!(changed(Page::Keys, &files).0, 2);
    }
}
