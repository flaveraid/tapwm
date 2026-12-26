//! What is on each page, and what it says right now.

use std::path::{Path, PathBuf};

use crate::{
    files::{Files, Val, Which},
    gestures::{self, Doing, Slot},
    pictures::Folder,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Wallpaper,
    Bar,
    Gestures,
    Windows,
    Animations,
    Screen,
    Touchpad,
    Keyboard,
    Programs,
}

impl Page {
    pub const ALL: [Self; 9] = [
        Self::Wallpaper,
        Self::Bar,
        Self::Gestures,
        Self::Windows,
        Self::Animations,
        Self::Screen,
        Self::Touchpad,
        Self::Keyboard,
        Self::Programs,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Wallpaper => "Wallpaper and colors",
            Self::Bar => "Bar and panel",
            Self::Gestures => "Gestures",
            Self::Windows => "Windows",
            Self::Animations => "Animations",
            Self::Screen => "Screen",
            Self::Touchpad => "Touchpad",
            Self::Keyboard => "On-screen keyboard",
            Self::Programs => "Programs",
        }
    }

    /// For the command line.
    pub fn name(self) -> &'static str {
        match self {
            Self::Wallpaper => "wallpaper",
            Self::Bar => "bar",
            Self::Gestures => "gestures",
            Self::Windows => "windows",
            Self::Animations => "animations",
            Self::Screen => "screen",
            Self::Touchpad => "touchpad",
            Self::Keyboard => "keyboard",
            Self::Programs => "programs",
        }
    }
}

/// A value that can stand in the tables below.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fixed {
    Number(f64),
    Text(&'static str),
    /// It is left out of the file, so that the program chooses.
    Unset,
}

impl Fixed {
    pub fn val(self) -> Option<Val> {
        match self {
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
    Times,
    Plain,
}

impl Unit {
    pub fn write(self, value: f64) -> String {
        match self {
            Self::Pixels => format!("{value} px"),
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
}

const LATER: &str = "Takes effect after the next login.";

const fn program(title: &'static str, command: &'static str) -> Program {
    Program {
        title,
        command,
        before_apps: "",
    }
}

const fn terminal(title: &'static str, command: &'static str, before: &'static str) -> Program {
    Program {
        title,
        command,
        before_apps: before,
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
    program("The search of tap-shell", "bar"),
    program("fuzzel", "fuzzel"),
    program("wofi", "wofi --show drun"),
    program("rofi", "rofi -show drun"),
];

const LOCKERS: &[Program] = &[
    program("tap-lock", "tap-lock"),
    program("swaylock", "swaylock --indicator-idle-visible -c 1e1e1e"),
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
use Unit::{Pixels, Plain, Times};
use Which::{Keyboard, Shell, Tapwm};

const ON_BAR: (Page, &str) = (Page::Bar, "With fingers");
const LOOK: (Page, &str) = (Page::Bar, "Look");
const PARTS: (Page, &str) = (Page::Bar, "Parts");
const EDGES: (Page, &str) = (Page::Gestures, "Edges");
const SIDES: (Page, &str) = (Page::Windows, "Side by side");
const OVERVIEW: (Page, &str) = (Page::Windows, "When all windows show");
const ALL_MOVES: (Page, &str) = (Page::Animations, "");
const WINDOW_MOVES: (Page, &str) = (Page::Animations, "Windows");
const OTHER_MOVES: (Page, &str) = (Page::Animations, "Everything else");
const TABLET: (Page, &str) = (Page::Screen, "Tablet");
const MONITORS: (Page, &str) = (Page::Screen, "External monitors");
const TAPS: (Page, &str) = (Page::Touchpad, "Taps and clicks");
const SPEEDS: (Page, &str) = (Page::Touchpad, "Movement");
const KEYS: (Page, &str) = (Page::Keyboard, "");
const PROGRAMS: (Page, &str) = (Page::Programs, "");

/// All settings that have a row of their own.
pub static SETTINGS: &[Setting] = &[
    setting(
        ON_BAR,
        (Shell, "start-anywhere"),
        ("Start anywhere", "Slide from anywhere on the bottom edge, and the bar comes to your finger."),
        Switch,
    ),
    setting(
        ON_BAR,
        (Shell, "short-slides"),
        ("Short slides", "A short way with the finger is enough for each window."),
        Switch,
    ),
    setting(
        LOOK,
        (Shell, "mode"),
        ("Made for", "The keyboard decides, unless you choose one. For the mouse, the bar has names and a clock."),
        Choice(&[
            ("Automatic", Text("auto")),
            ("Fingers", Text("tablet")),
            ("Mouse", Text("desktop")),
        ]),
    ),
    setting(
        LOOK,
        (Shell, "icons"),
        ("Icons", ""),
        Choice(&[("In the colors of the bar", Text("themed")), ("As they are", Text("color"))]),
    ),
    setting(LOOK, (Shell, "clock"), ("Clock and battery on the bar", "While it shows names."), Switch),
    setting(
        LOOK,
        (Shell, "hours"),
        ("Time", ""),
        Choice(&[
            ("Automatic", Text("auto")),
            ("12 hours", Text("12")),
            ("24 hours", Text("24")),
        ]),
    ),
    setting(
        PARTS,
        (Shell, "search"),
        ("Apps and search", "On the empty screen after the last window."),
        Switch,
    ),
    setting(PARTS, (Shell, "tray"), ("Menus of apps in the tray", LATER), Switch),
    setting(PARTS, (Shell, "notifications"), ("Notifications", LATER), Switch),
    setting(
        EDGES,
        (Tapwm, "edge-size"),
        ("Width of the edges", "How close to the edge a swipe has to start."),
        slider(5.0, 60.0, 5.0, Pixels),
    ),
    setting(
        SIDES,
        (Tapwm, "separator-width"),
        ("Line between two windows", "Without it, you can still drag the handle."),
        slider(0.0, 20.0, 1.0, Pixels),
    ),
    setting(
        SIDES,
        (Tapwm, "active-line-width"),
        ("Line on top of the active one", ""),
        slider(0.0, 10.0, 1.0, Pixels),
    ),
    setting(OVERVIEW, (Tapwm, "overview.icons"), ("Icons", ""), Switch),
    setting(
        OVERVIEW,
        (Tapwm, "overview.names"),
        ("Names", ""),
        Choice(&[
            ("Of windows", Text("title")),
            ("Of apps", Text("app")),
            ("None", Text("none")),
        ]),
    ),
    setting(
        OVERVIEW,
        (Tapwm, "overview.icon-size"),
        ("Size of the icons", ""),
        slider(16.0, 64.0, 4.0, Pixels),
    ),
    setting(
        OVERVIEW,
        (Tapwm, "overview.text-size"),
        ("Size of the names", ""),
        slider(10.0, 24.0, 1.0, Pixels),
    ),
    setting(
        ALL_MOVES,
        (Tapwm, "animations.enabled"),
        ("Animations", "Without them, windows still follow your fingers."),
        Switch,
    ),
    setting(
        ALL_MOVES,
        (Tapwm, "animations.speed"),
        ("Speed", ""),
        slider(0.25, 3.0, 0.25, Times),
    ),
    setting(
        WINDOW_MOVES,
        (Tapwm, "animations.window-open.style"),
        ("A window opens", ""),
        Choice(STYLES),
    ),
    setting(
        WINDOW_MOVES,
        (Tapwm, "animations.window-close.style"),
        ("A window closes", ""),
        Choice(STYLES),
    ),
    setting(
        WINDOW_MOVES,
        (Tapwm, "animations.slide.enabled"),
        ("Slide along the strip", "After a swipe, and when a window opens or closes."),
        Switch,
    ),
    setting(
        WINDOW_MOVES,
        (Tapwm, "animations.split.enabled"),
        ("Go side by side", ""),
        Switch,
    ),
    setting(
        WINDOW_MOVES,
        (Tapwm, "animations.overview.enabled"),
        ("Show all windows", ""),
        Switch,
    ),
    setting(
        OTHER_MOVES,
        (Tapwm, "animations.panel-open.style"),
        ("A launcher or panel opens", ""),
        Choice(STYLES),
    ),
    setting(
        OTHER_MOVES,
        (Tapwm, "animations.panel-close.style"),
        ("A launcher or panel closes", ""),
        Choice(STYLES),
    ),
    setting(
        OTHER_MOVES,
        (Tapwm, "animations.on-screen-keyboard.enabled"),
        ("On-screen keyboard", ""),
        Switch,
    ),
    setting(
        OTHER_MOVES,
        (Tapwm, "animations.rotation.enabled"),
        ("Turn the screen", ""),
        Switch,
    ),
    setting(
        TABLET,
        (Tapwm, "auto-rotate"),
        ("Turn along with the tablet", "While no keyboard is attached."),
        Switch,
    ),
    setting(
        TABLET,
        (Tapwm, "scale"),
        ("Size of everything", LATER),
        Choice(&[
            ("Automatic", Unset),
            ("1×", Number(1.0)),
            ("2×", Number(2.0)),
            ("3×", Number(3.0)),
        ]),
    ),
    setting(
        TABLET,
        (Tapwm, "lock-on-sleep"),
        ("Lock before sleep", "And when the cover closes."),
        Switch,
    ),
    setting(
        TABLET,
        (Tapwm, "power-button"),
        ("Power button", "Applies to a short press."),
        Choice(&[
            ("Sleep", Text("sleep")),
            ("Lock", Text("lock")),
            ("Screen off", Text("screen-off")),
            ("Power off", Text("power-off")),
            ("Nothing", Text("nothing")),
        ]),
    ),
    setting(
        TABLET,
        (Tapwm, "show-touches"),
        ("Show touches", "A dot below every finger, for demos and recordings."),
        Switch,
    ),
    setting(
        MONITORS,
        (Tapwm, "monitors.mode"),
        ("Show", ""),
        Choice(&[
            ("Windows of their own", Text("extend")),
            ("The same as the tablet", Text("mirror")),
        ]),
    ),
    setting(
        MONITORS,
        (Tapwm, "monitors.position"),
        ("Where they are", "Seen from the tablet."),
        Choice(&[
            ("Left", Text("left")),
            ("Right", Text("right")),
            ("Above", Text("above")),
            ("Below", Text("below")),
        ]),
    ),
    setting(
        MONITORS,
        (Tapwm, "monitors.scale"),
        ("Size of everything", ""),
        Choice(&[
            ("Automatic", Unset),
            ("1×", Number(1.0)),
            ("1.25×", Number(1.25)),
            ("1.5×", Number(1.5)),
            ("2×", Number(2.0)),
            ("3×", Number(3.0)),
        ]),
    ),
    setting(TAPS, (Tapwm, "touchpad.tap-to-click"), ("Tap to click", "Two fingers right-click, three middle-click."), Switch),
    setting(TAPS, (Tapwm, "touchpad.tap-and-drag"), ("Tap and drag", "Tap, then touch again and move."), Switch),
    setting(
        TAPS,
        (Tapwm, "touchpad.right-click"),
        ("Right-click by pressing", ""),
        Choice(&[
            ("In the right corner", Text("corner")),
            ("With two fingers", Text("two-fingers")),
        ]),
    ),
    setting(TAPS, (Tapwm, "touchpad.disable-while-typing"), ("Off while you type", ""), Switch),
    setting(
        SPEEDS,
        (Tapwm, "touchpad.natural-scrolling"),
        ("Natural scrolling", "The page follows your fingers."),
        Switch,
    ),
    setting(
        SPEEDS,
        (Tapwm, "touchpad.pointer-speed"),
        ("Speed of the pointer", ""),
        slider(-1.0, 1.0, 0.1, Plain),
    ),
    setting(
        SPEEDS,
        (Tapwm, "touchpad.scroll-speed"),
        ("Speed of scrolling", ""),
        slider(0.25, 3.0, 0.25, Times),
    ),
    setting(
        SPEEDS,
        (Tapwm, "touchpad.swipe-speed"),
        ("Speed of swipes", "With three or four fingers."),
        slider(0.25, 3.0, 0.25, Times),
    ),
    setting(
        KEYS,
        (Tapwm, "on-screen-keyboard-auto"),
        ("Show it without a keyboard", "Whenever the real one is detached or folded back."),
        Switch,
    ),
    setting(
        KEYS,
        (Keyboard, "height"),
        ("Height", ""),
        slider(200.0, 500.0, 10.0, Pixels),
    ),
    setting(
        KEYS,
        (Keyboard, "theme"),
        ("Style", "Automatic is that of the desktop, if it tells."),
        Choice(&[
            ("Automatic", Text("auto")),
            ("Dark", Text("dark")),
            ("Light", Text("light")),
        ]),
    ),
    setting(PROGRAMS, (Tapwm, "terminal"), ("Terminal", ""), Kind::Program(TERMINALS)),
    setting(PROGRAMS, (Tapwm, "launcher"), ("Launcher", ""), Kind::Program(LAUNCHERS)),
    setting(
        PROGRAMS,
        (Tapwm, "lock-command"),
        ("Lock screen", ""),
        Kind::Program(LOCKERS),
    ),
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
    Remove,
    Button,
}

/// What a row or picture is about.
#[derive(Debug, Clone)]
pub enum Target {
    Setting(&'static Setting),
    Gesture(Slot),
    /// A program that starts along with tapwm, and where in the list it is.
    Startup(usize),
    AddStartup,
    /// Whether the colors follow the wallpaper.
    Colors,
    /// Dark or light ones.
    Style,
    Picture(Option<PathBuf>),
    Reset(Page),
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
    },
    Picture {
        path: Option<PathBuf>,
        chosen: bool,
    },
}

/// What else there is to know than the files.
#[derive(Debug, Clone, Default)]
pub struct About {
    pub folders: Vec<Folder>,
    pub has_matugen: bool,
    /// The colors of the bar are light ones.
    pub is_light: bool,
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

fn expand(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => path.into(),
    }
}

/// Whether a command in `startup` does nothing but show a wallpaper.
pub fn is_wallpaper(command: &str) -> bool {
    let program = command.split_whitespace().next().unwrap_or_default();
    let is_simple = !command.contains([';', '&', '|']);
    is_simple && program.rsplit('/').next() == Some("swaybg")
}

pub fn colors_follow(files: &Files) -> bool {
    files.dir(Which::Shell).join("colors.toml").exists()
}

pub fn items(page: Page, files: &Files, about: &About) -> Vec<Item> {
    let mut items = Vec::new();
    for (path, problem) in files.problems() {
        items.push(Item::Text(format!(
            "There is a mistake in {}, so nothing in it can be changed here. {}",
            path.display(),
            problem.lines().next().unwrap_or_default()
        )));
    }
    let mut group = "";
    for setting in SETTINGS.iter().filter(|setting| setting.page == page) {
        if setting.group != group {
            group = setting.group;
            items.push(Item::Heading(group.into()));
        }
        items.push(row(setting, files));
    }
    match page {
        Page::Wallpaper => add_pictures(&mut items, files, about),
        Page::Gestures => add_gestures(&mut items, files),
        Page::Programs => add_startup(&mut items, files),
        _ => {}
    }
    if page != Page::Wallpaper && page != Page::Programs {
        items.push(Item::Heading(String::new()));
        items.push(Item::Row {
            title: "Go back to the defaults".into(),
            note: String::new(),
            control: Control::Button,
            target: Target::Reset(page),
        });
    }
    items
}

fn row(setting: &'static Setting, files: &Files) -> Item {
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
        Kind::Program(programs) => {
            let command = setting.text(files);
            let known = programs.iter().find(|p| p.command == command);
            Control::Open(match known {
                Some(known) => known.title.into(),
                None if command.is_empty() => "None".into(),
                None => command,
            })
        }
    };
    Item::Row {
        title: setting.title.into(),
        note: setting.note.into(),
        control,
        target: Target::Setting(setting),
    }
}

fn add_gestures(items: &mut Vec<Item>, files: &Files) {
    let used = files.gestures();
    for group in gestures::groups(&used) {
        let is_bottom = group.title.contains("bottom");
        items.push(Item::Heading(group.title));
        if is_bottom {
            items.push(Item::Text(
                "While tap-shell runs, these belong to its bar, and what you set here does not count."
                    .into(),
            ));
        }
        for (title, slot) in group.slots {
            let doing = used.iter().find(|(known, _)| *known == slot);
            let doing = doing.map_or(Doing::nothing(), |(_, doing)| doing.clone());
            items.push(Item::Row {
                title,
                note: String::new(),
                control: Control::Open(doing.label()),
                target: Target::Gesture(slot),
            });
        }
    }
}

fn add_startup(items: &mut Vec<Item>, files: &Files) {
    items.push(Item::Heading("Start along with tapwm".into()));
    items.push(Item::Text(LATER.into()));
    let startup = files.list(Which::Tapwm, "startup");
    for (index, command) in startup.into_iter().enumerate() {
        items.push(Item::Row {
            title: command,
            note: String::new(),
            control: Control::Remove,
            target: Target::Startup(index),
        });
    }
    items.push(Item::Row {
        title: "Add a command".into(),
        note: String::new(),
        control: Control::Button,
        target: Target::AddStartup,
    });
}

fn add_pictures(items: &mut Vec<Item>, files: &Files, about: &About) {
    let follow = colors_follow(files);
    if about.has_matugen {
        items.push(Item::Row {
            title: "Colors from the wallpaper".into(),
            note: "For the bar, the keyboard, the line between windows and this app.".into(),
            control: Control::Switch(follow),
            target: Target::Colors,
        });
        if follow {
            items.push(Item::Row {
                title: "Style".into(),
                note: "Apps are asked to use the same.".into(),
                control: Control::Choice {
                    labels: vec!["Dark", "Light"],
                    chosen: Some(about.is_light.into()),
                },
                target: Target::Style,
            });
        }
    } else {
        items.push(Item::Text(
            "Install matugen to have the colors follow the wallpaper.".into(),
        ));
    }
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
                "Pictures that you put in {} show up here.",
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
}
