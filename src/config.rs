//! Settings file: programs, gestures and custom regions.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use serde::Deserialize;
use smithay::input::keyboard::Keysym;
use tapdraw::Keys;

use crate::{
    animation::{Animations, RawAnimations},
    colors::{Colors, RawColors},
    labels::Style,
    monitors::Settings,
    shortcuts::{RawShortcut, Shortcut},
};

/// The built-in settings, which double as the documentation for the file.
pub const DEFAULT: &str = include_str!("../assets/config.toml");

/// A day, in minutes.
const LONGEST_WAIT: u64 = 24 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// Fingers that move together or apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Pinch {
    In,
    Out,
}

/// The movement that sets off a gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Tap,
    /// Fingers that land and stay where they are.
    Hold,
    Swipe(Direction),
    Pinch(Pinch),
}

impl Command {
    /// What the settings file calls it.
    pub fn name(&self) -> &str {
        match self {
            Self::Scroll => "scroll",
            Self::FocusLeft => "focus-left",
            Self::FocusRight => "focus-right",
            Self::CloseWindow => "close-window",
            Self::Terminal => "terminal",
            Self::Launcher => "launcher",
            Self::Split => "split",
            Self::Float => "float",
            Self::PictureInPicture => "picture-in-picture",
            Self::Overview => "overview",
            Self::ControlPanel => "control-panel",
            Self::Previews => "previews",
            Self::NextMonitor => "next-monitor",
            Self::MoveToMonitor => "move-to-monitor",
            Self::Mirror => "mirror",
            Self::Rotate => "rotate",
            Self::RotationLock => "rotation-lock",
            Self::OnScreenKeyboard => "on-screen-keyboard",
            Self::Lock => "lock",
            Self::Sleep => "sleep",
            Self::PowerMenu => "power-menu",
            Self::ScreenOff => "screen-off",
            Self::PowerOff => "power-off",
            Self::Quit => "quit",
            Self::Shortcut(what) | Self::Run(what) => what,
        }
    }
}

/// Where a gesture has to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Region(String),
    Edge(Edge),
    Anywhere,
}

/// What a gesture does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// The windows follow the fingers.
    Scroll,
    FocusLeft,
    FocusRight,
    CloseWindow,
    Terminal,
    Launcher,
    /// Let two windows share the screen, or put them back on their own.
    Split,
    /// Let a window float over the others, or put it on the strip.
    Float,
    /// Send a picture-in-picture window to the next corner.
    PictureInPicture,
    /// Show all windows at once, or go back.
    Overview,
    /// Show or hide the panel of tap-shell. It can follow a finger that comes down.
    ControlPanel,
    /// Show the previews of tap-shell. The strip then moves along with the fingers.
    Previews,
    /// Use the other screen.
    NextMonitor,
    /// Take the window there.
    MoveToMonitor,
    /// Let monitors show the same as the tablet, or give them their own windows.
    Mirror,
    /// Turn the screen by a quarter.
    Rotate,
    /// Keep the screen as it is, or let it turn with the tablet again.
    RotationLock,
    OnScreenKeyboard,
    Lock,
    Sleep,
    PowerMenu,
    ScreenOff,
    PowerOff,
    Quit,
    /// The name of a shortcut from the settings, or its keys.
    Shortcut(String),
    Run(String),
}

#[derive(Debug, Clone, PartialEq)]
struct Binding {
    fingers: usize,
    trigger: Trigger,
    place: Place,
    command: Command,
}

/// A rectangle in percent of the screen.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Region {
    name: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// All gestures, and the places they refer to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Gestures {
    bindings: Vec<Binding>,
    regions: Vec<Region>,
    edge_size: f64,
    /// There is a bar with a control panel and previews. Without that, gestures for them do
    /// not count, so that nothing is kept from apps.
    pub has_panel: bool,
}

impl Gestures {
    /// Edges and regions that contain a point on a screen of the given size.
    pub fn places(&self, (x, y): (f64, f64), (width, height): (f64, f64)) -> Vec<Place> {
        let edges = [
            (Edge::Left, x < self.edge_size),
            (Edge::Right, x >= width - self.edge_size),
            (Edge::Top, y < self.edge_size),
            (Edge::Bottom, y >= height - self.edge_size),
        ];
        let (px, py) = (100.0 * x / width, 100.0 * y / height);
        let regions = self
            .regions
            .iter()
            .filter(|r| (r.x..r.x + r.width).contains(&px) && (r.y..r.y + r.height).contains(&py));
        regions
            .map(|r| Place::Region(r.name.clone()))
            .chain(
                edges
                    .into_iter()
                    .filter(|(_, hit)| *hit)
                    .map(|(edge, _)| Place::Edge(edge)),
            )
            .collect()
    }

    /// The command for a gesture. Regions win over edges, and both win over
    /// gestures that work anywhere.
    pub fn find(&self, fingers: usize, trigger: Trigger, places: &[Place]) -> Option<&Command> {
        let rank = |place: &Place| match place {
            Place::Region(_) => 0,
            Place::Edge(_) => 1,
            Place::Anywhere => 2,
        };
        self.bindings
            .iter()
            .filter(|b| b.fingers == fingers && b.trigger == trigger && self.is_on(b))
            .filter(|b| b.place == Place::Anywhere || places.contains(&b.place))
            .min_by_key(|b| rank(&b.place))
            .map(|b| &b.command)
    }

    /// Whether a one or two finger gesture, with at least this many fingers,
    /// could start in one of these places.
    pub fn may_start(&self, fingers: usize, places: &[Place]) -> bool {
        self.bindings
            .iter()
            .filter(|b| self.is_on(b))
            .any(|b| (fingers..=2).contains(&b.fingers) && places.contains(&b.place))
    }

    fn is_on(&self, binding: &Binding) -> bool {
        let needs_bar = [Command::ControlPanel, Command::Previews];
        self.has_panel || !needs_bar.contains(&binding.command)
    }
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
            Self::Sleep => Some(Command::Sleep),
            Self::PowerMenu => Some(Command::PowerMenu),
            Self::Lock => Some(Command::Lock),
            Self::ScreenOff => Some(Command::ScreenOff),
            Self::PowerOff => Some(Command::PowerOff),
            Self::Nothing => None,
        }
    }
}

/// A keyboard shortcut handled by the compositor itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBinding {
    pub keys: Keys,
    pub command: Command,
    /// Works while the screen is locked.
    pub when_locked: bool,
}

/// All compositor keyboard bindings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeyBindings {
    bindings: Vec<KeyBinding>,
}

impl KeyBindings {
    pub fn iter(&self) -> impl Iterator<Item = &KeyBinding> {
        self.bindings.iter()
    }

    pub fn get(&self, keys: Keys) -> Option<&KeyBinding> {
        self.bindings.iter().find(|binding| binding.keys == keys)
    }

    pub fn power(&self) -> Option<&KeyBinding> {
        self.get(Keys::new(Keysym::XF86_PowerOff))
    }

    fn set(&mut self, binding: KeyBinding) {
        self.bindings.retain(|known| known.keys != binding.keys);
        self.bindings.push(binding);
    }

    fn remove(&mut self, keys: Keys) {
        self.bindings.retain(|known| known.keys != keys);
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
    /// What shows it: "tap-shell", or a command that takes the file.
    pub wallpaper_program: String,
    /// Move it a little along with the windows.
    pub moving_wallpaper: bool,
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
    pub colors: Colors,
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
    wallpaper_folder: Option<String>,
    wallpaper_program: Option<String>,
    moving_wallpaper: Option<bool>,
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
    colors: Option<RawColors>,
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawKey {
    keys: String,
    action: Option<ActionName>,
    shortcut: Option<String>,
    run: Option<String>,
    when_locked: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGesture {
    fingers: usize,
    swipe: Option<Direction>,
    pinch: Option<Pinch>,
    #[serde(default)]
    tap: bool,
    #[serde(default)]
    hold: bool,
    edge: Option<Edge>,
    region: Option<String>,
    action: Option<ActionName>,
    shortcut: Option<String>,
    run: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum ActionName {
    Scroll,
    FocusLeft,
    FocusRight,
    CloseWindow,
    Terminal,
    Launcher,
    Split,
    Float,
    PictureInPicture,
    Overview,
    ControlPanel,
    Previews,
    NextMonitor,
    MoveToMonitor,
    Mirror,
    Rotate,
    RotationLock,
    OnScreenKeyboard,
    Lock,
    Sleep,
    PowerMenu,
    ScreenOff,
    PowerOff,
    Quit,
    None,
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
            moving_wallpaper: false,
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
            colors: Colors::default(),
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
        if let Some(moving) = file.moving_wallpaper {
            self.moving_wallpaper = moving;
        }
        // Only tap-settings reads this setting.
        let _ = file.wallpaper_folder;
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
        if let Some(colors) = file.colors {
            self.colors.apply(colors, &mut problems);
        }

        let mut names = HashSet::new();
        for region in file.region {
            let fits = |start: f64, size: f64| start >= 0.0 && size > 0.0 && start + size <= 100.0;
            if !names.insert(region.name.clone()) {
                problems.push(format!("there are two regions called {:?}", region.name));
            } else if !fits(region.x, region.width) || !fits(region.y, region.height) {
                problems.push(format!(
                    "region {:?} does not fit on the screen, which goes from 0 to 100",
                    region.name
                ));
            } else {
                self.gestures.regions.push(region);
            }
        }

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

        for (index, raw) in file.gesture.into_iter().enumerate() {
            match raw.check(&self.gestures.regions, &self.shortcuts) {
                Ok((fingers, trigger, place, command)) => {
                    self.gestures
                        .bindings
                        .retain(|b| (b.fingers, b.trigger, &b.place) != (fingers, trigger, &place));
                    if let Some(command) = command {
                        self.gestures.bindings.push(Binding {
                            fingers,
                            trigger,
                            place,
                            command,
                        });
                    }
                }
                Err(problem) => problems.push(format!("gesture {}: {problem}", index + 1)),
            }
        }
        problems
    }

    /// One that has a name.
    pub fn shortcut(&self, name: &str) -> Option<&Shortcut> {
        self.shortcuts.iter().find(|shortcut| shortcut.name == name)
    }
}

fn check_command(
    action: Option<ActionName>,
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
        (Some(action), None, None) => Ok(match action {
            ActionName::Scroll => {
                let Some(trigger) = trigger else {
                    return Err("scroll only works with a gesture".into());
                };
                let sideways = [Direction::Left, Direction::Right].map(Trigger::Swipe);
                if !sideways.contains(&trigger) {
                    return Err("scroll only works with a left or right swipe".into());
                }
                Some(Command::Scroll)
            }
            ActionName::FocusLeft => Some(Command::FocusLeft),
            ActionName::FocusRight => Some(Command::FocusRight),
            ActionName::CloseWindow => Some(Command::CloseWindow),
            ActionName::Terminal => Some(Command::Terminal),
            ActionName::Launcher => Some(Command::Launcher),
            ActionName::Split => Some(Command::Split),
            ActionName::Float => Some(Command::Float),
            ActionName::PictureInPicture => Some(Command::PictureInPicture),
            ActionName::Overview => Some(Command::Overview),
            ActionName::ControlPanel => Some(Command::ControlPanel),
            ActionName::Previews => {
                if trigger != Some(Trigger::Hold) {
                    return Err("previews only works with hold = true".into());
                }
                Some(Command::Previews)
            }
            ActionName::NextMonitor => Some(Command::NextMonitor),
            ActionName::MoveToMonitor => Some(Command::MoveToMonitor),
            ActionName::Mirror => Some(Command::Mirror),
            ActionName::Rotate => Some(Command::Rotate),
            ActionName::RotationLock => Some(Command::RotationLock),
            ActionName::OnScreenKeyboard => Some(Command::OnScreenKeyboard),
            ActionName::Lock => Some(Command::Lock),
            ActionName::Sleep => Some(Command::Sleep),
            ActionName::PowerMenu => Some(Command::PowerMenu),
            ActionName::ScreenOff => Some(Command::ScreenOff),
            ActionName::PowerOff => Some(Command::PowerOff),
            ActionName::Quit => Some(Command::Quit),
            ActionName::None => None,
        }),
        _ => Err("needs one of an action, a shortcut or a command to run".into()),
    }
}

fn default_when_locked(keys: Keys, command: &Command) -> bool {
    if matches!(
        command,
        Command::OnScreenKeyboard
            | Command::Sleep
            | Command::PowerMenu
            | Command::Lock
            | Command::ScreenOff
            | Command::PowerOff
    ) {
        return true;
    }
    matches!(command, Command::Run(_))
        && matches!(
            keys.key,
            Keysym::XF86_AudioRaiseVolume
                | Keysym::XF86_AudioLowerVolume
                | Keysym::XF86_AudioMute
                | Keysym::XF86_AudioPlay
                | Keysym::XF86_AudioNext
                | Keysym::XF86_AudioPrev
                | Keysym::XF86_PowerOff
        )
}

impl RawKey {
    fn check(self, shortcuts: &[Shortcut]) -> Result<(Keys, Option<Command>, bool), String> {
        let keys: Keys = self.keys.parse()?;
        let command = check_command(self.action, self.shortcut, self.run, shortcuts, None)?;
        let when_locked = self
            .when_locked
            .or_else(|| command.as_ref().map(|c| default_when_locked(keys, c)))
            .unwrap_or(false);
        Ok((keys, command, when_locked))
    }
}

impl RawGesture {
    fn check(
        self,
        regions: &[Region],
        shortcuts: &[Shortcut],
    ) -> Result<(usize, Trigger, Place, Option<Command>), String> {
        if !(1..=4).contains(&self.fingers) {
            return Err(format!("fingers must be from 1 to 4, not {}", self.fingers));
        }
        let trigger = match (self.swipe, self.pinch, self.tap, self.hold) {
            (Some(direction), None, false, false) => Trigger::Swipe(direction),
            (None, Some(_), false, false) if self.fingers < 2 => {
                return Err("a pinch needs two fingers or more".into())
            }
            (None, Some(pinch), false, false) => Trigger::Pinch(pinch),
            (None, None, true, false) => Trigger::Tap,
            // Apps have long presses of their own.
            (None, None, false, true) if self.fingers < 3 => {
                return Err("hold = true needs three or four fingers".into())
            }
            (None, None, false, true) => Trigger::Hold,
            _ => {
                return Err(
                    "needs one of a swipe direction, a pinch, tap = true or hold = true".into(),
                )
            }
        };
        let place = match (self.edge, self.region) {
            (Some(_), Some(_)) => return Err("can have an edge or a region, not both".into()),
            (Some(edge), None) => Place::Edge(edge),
            (None, Some(name)) if regions.iter().any(|r| r.name == name) => Place::Region(name),
            (None, Some(name)) => return Err(format!("there is no usable region called {name:?}")),
            (None, None) if self.fingers < 3 => {
                return Err("one and two finger gestures need an edge or a region".into())
            }
            (None, None) => Place::Anywhere,
        };
        let command = check_command(
            self.action,
            self.shortcut,
            self.run,
            shortcuts,
            Some(trigger),
        )?;
        Ok((self.fingers, trigger, place, command))
    }
}

/// `~/.config/tapwm/config.toml`, or its equivalent.
pub fn default_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(Path::new(&std::env::var_os("HOME")?).join(".config")))?;
    Some(base.join("tapwm/config.toml"))
}

/// Watches a settings file for changes.
#[derive(Debug)]
pub struct ConfigFile {
    path: PathBuf,
    /// When it was written, and its size.
    version: Option<(SystemTime, u64)>,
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
        let version = std::fs::metadata(&self.path)
            .and_then(|m| Ok((m.modified()?, m.len())))
            .ok();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::{Kind, Style};

    const SCREEN: (f64, f64) = (1000.0, 500.0);

    fn find(text: &str, fingers: usize, trigger: Trigger, at: (f64, f64)) -> Option<Command> {
        let (config, problems) = Config::parse(text);
        assert_eq!(problems, Vec::<String>::new());
        let places = config.gestures.places(at, SCREEN);
        config.gestures.find(fingers, trigger, &places).cloned()
    }

    #[test]
    fn on_screen_keyboard_has_four_modes() {
        let auto = |text: &str| {
            let text = format!("on-screen-keyboard-auto = {text}");
            let (config, problems) = Config::parse(&text);
            (config.on_screen_keyboard_auto, problems.len())
        };
        assert_eq!(auto("'tap'"), (ShowKeys::Tap, 0));
        assert_eq!(auto("'focus'"), (ShowKeys::Focus, 0));
        assert_eq!(auto("'auto'"), (ShowKeys::Auto, 0));
        assert_eq!(auto("'never'"), (ShowKeys::Never, 0));
        // From older files.
        assert_eq!(auto("true"), (ShowKeys::Auto, 0));
        assert_eq!(auto("false"), (ShowKeys::Never, 0));
        assert_eq!(auto("'text-fields'"), (ShowKeys::Tap, 0));
        assert_eq!(auto("'x'"), (Config::default().on_screen_keyboard_auto, 1));
        let (_, problems) = Config::parse("on-screen-keyboard-auto = 'x'");
        assert!(problems[0].contains("focus"), "{problems:?}");
    }

    #[test]
    fn defaults_apply_and_can_be_replaced_or_turned_off() {
        let down = Trigger::Swipe(Direction::Down);
        let middle = (500.0, 250.0);
        assert_eq!(find("", 3, down, middle), Some(Command::Overview));
        let changed = "[[gesture]]\nfingers = 3\nswipe = 'down'\nrun = 'grim'";
        assert_eq!(
            find(changed, 3, down, middle),
            Some(Command::Run("grim".into()))
        );
        let off = "[[gesture]]\nfingers = 3\nswipe = 'down'\naction = 'none'";
        assert_eq!(find(off, 3, down, middle), None);
        let pinch = Trigger::Pinch(Pinch::In);
        assert_eq!(find("", 4, pinch, middle), Some(Command::Overview));
        assert_eq!(find("", 3, pinch, middle), None);
        assert_eq!(find(off, 4, Trigger::Tap, middle), Some(Command::Terminal));
    }

    #[test]
    fn places_are_matched_by_position() {
        let up = Trigger::Swipe(Direction::Up);
        assert_eq!(find("", 1, up, (500.0, 495.0)), Some(Command::Launcher));
        assert_eq!(find("", 1, up, (500.0, 470.0)), None);
        let down = Trigger::Swipe(Direction::Down);
        assert_eq!(find("", 4, down, (500.0, 5.0)), Some(Command::Lock));
        assert_eq!(find("", 4, down, (500.0, 100.0)), None);
        let right = Trigger::Swipe(Direction::Right);
        assert_eq!(find("", 1, right, (5.0, 300.0)), Some(Command::Overview));

        let region = "
            [[region]]
            name = 'corner'
            x = 90
            y = 0
            width = 10
            height = 10
            [[gesture]]
            fingers = 1
            tap = true
            region = 'corner'
            action = 'quit'";
        assert_eq!(
            find(region, 1, Trigger::Tap, (950.0, 40.0)),
            Some(Command::Quit)
        );
        assert_eq!(find(region, 1, Trigger::Tap, (950.0, 60.0)), None);
    }

    #[test]
    fn waiting_times_are_in_minutes() {
        let text = "lock-after = 5\nscreen-off-after = 0\nsleep-after = 2000";
        let (config, problems) = Config::parse(text);
        let lock = Some(Duration::from_secs(300));
        let wanted = WhenUnused {
            lock,
            ..WhenUnused::default()
        };
        assert_eq!(config.when_unused, wanted);
        assert_eq!(problems, ["sleep-after must be from 0 to 1440, not 2000"]);
    }

    #[test]
    fn mistakes_are_explained_and_the_rest_still_works() {
        let cases = [
            (
                "[[gesture]]\nfingers = 1\ntap = true\naction = 'quit'",
                "need an edge or a region",
            ),
            (
                "[[gesture]]\nfingers = 5\ntap = true\naction = 'quit'",
                "from 1 to 4",
            ),
            (
                "[[gesture]]\nfingers = 3\naction = 'quit'",
                "a pinch, tap = true or hold",
            ),
            (
                "[[gesture]]\nfingers = 1\npinch = 'in'\nedge = 'left'\naction = 'quit'",
                "two fingers or more",
            ),
            (
                "[[gesture]]\nfingers = 2\npinch = 'in'\naction = 'quit'",
                "need an edge or a region",
            ),
            (
                "[[gesture]]\nfingers = 3\ntap = true",
                "a shortcut or a command",
            ),
            (
                "[[gesture]]\nfingers = 3\nswipe = 'up'\naction = 'scroll'",
                "left or right",
            ),
            (
                "[[gesture]]\nfingers = 2\nhold = true\naction = 'overview'",
                "three or four fingers",
            ),
            (
                "[[gesture]]\nfingers = 3\nswipe = 'up'\naction = 'previews'",
                "hold = true",
            ),
            (
                "[[gesture]]\nfingers = 1\ntap = true\nregion = 'x'\nrun = 'y'",
                "called \"x\"",
            ),
            (
                "[[region]]\nname='r'\nx=50\ny=0\nwidth=60\nheight=5",
                "does not fit",
            ),
            ("separator-width = -1", "from 0 to 100"),
            ("active-line-width = 101", "from 0 to 100"),
            ("scale = 0", "from 1 to 8"),
            ("edge-size = 0", "from 1 to 200"),
            ("[touchpad]\npointer-speed = 2", "from -1 to 1"),
            ("[touchpad]\nswipe-speed = 0", "swipe-speed must be"),
            ("[touchpad]\nnatural = true", "unknown field"),
            ("[animations]\nspeed = 0", "from 0.1 to 10"),
            ("[animations.slide]\nduration = 9000", "from 0 to 5000"),
            ("[animations.split]\nstyle = 'fade'", "no style"),
            ("[animations.slide]\ncurve = 'wild'", "unknown variant"),
            ("[colors]\nline = 'red'", "not a color"),
            ("teminal = 'foot'", "unknown field"),
            (
                "[[gesture]]\nfingers = 3\nswipe = 'sideways'\nrun = 'y'",
                "line 3",
            ),
            (
                "[[gesture]]\nfingers = 3\ntap = true\nshortcut = 'Cpoy'",
                "no key called",
            ),
            (
                "[[shortcut]]\nname = 'A'\nkeys = 'B+C'",
                "shortcut 1: \"B+C\" is not",
            ),
            ("[[shortcut]]\nname = 'A'\nkeys = ''", "no key called"),
            ("[[shortcut]]\nname = ''\nkeys = 'A'", "needs a name"),
            ("not toml", "line 1"),
        ];
        for (text, expected) in cases {
            let (config, problems) = Config::parse(text);
            assert_eq!(problems.len(), 1, "{text}");
            assert!(problems[0].contains(expected), "{text}: {}", problems[0]);
            assert_eq!(config, Config::default(), "{text}");
        }
    }

    #[test]
    fn touchpad_settings_left_out_keep_their_defaults() {
        // Config::default() reads the built-in file, so this compares the two.
        assert_eq!(Config::default().touchpad, Touchpad::default());
        let (config, problems) = Config::parse(
            "[touchpad]\nnatural-scrolling = false\nright-click = 'two-fingers'\nscroll-speed = 2",
        );
        assert_eq!(problems, Vec::<String>::new());
        let expected = Touchpad {
            natural_scrolling: false,
            right_click: RightClick::TwoFingers,
            scroll_speed: 2.0,
            ..Touchpad::default()
        };
        assert_eq!(config.touchpad, expected);
    }

    #[test]
    fn animations_can_be_changed_one_setting_at_a_time() {
        let defaults = Config::default().animations;
        assert_eq!(defaults.style(Kind::WindowOpen), Style::Zoom);
        let (config, problems) = Config::parse(
            "[animations]\nspeed = 2\n[animations.window-open]\nstyle = 'fade'\n\
             [animations.split]\nenabled = false\n[animations.panel-open]\nstyle = 'none'",
        );
        assert_eq!(problems, Vec::<String>::new());
        let changed = config.animations;
        assert_eq!(changed.style(Kind::WindowOpen), Style::Fade);
        let (before, now) = (
            defaults.timing(Kind::WindowOpen),
            changed.timing(Kind::WindowOpen),
        );
        assert_eq!(
            (before.duration, before.curve),
            (now.duration * 2, now.curve)
        );
        assert!(changed.timing(Kind::Split).is_instant());
        assert!(changed.timing(Kind::PanelOpen).is_instant());
        assert!(!changed.timing(Kind::PanelClose).is_instant());

        let off = Config::parse("[animations]\nenabled = false").0.animations;
        assert!(off.timing(Kind::Slide).is_instant());
        assert_eq!(off.style(Kind::WindowClose), Style::None);
    }

    #[test]
    fn file_changes_are_noticed_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut file = ConfigFile::new(path.clone());
        assert!(file.poll().is_none());
        std::fs::write(&path, "scale = 2").unwrap();
        assert_eq!(file.poll().unwrap().unwrap(), "scale = 2");
        assert!(file.poll().is_none());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(file.poll().unwrap().unwrap(), "");
    }

    #[test]
    fn keys_can_be_changed_or_disabled() {
        let defaults = Config::default();
        let vol_up = "Volume up".parse().unwrap();
        let power = "Power".parse().unwrap();
        let super_q = "Super+Q".parse().unwrap();
        assert!(defaults.keys.get(vol_up).is_some_and(|b| b.when_locked));
        assert!(defaults.keys.get(super_q).is_some_and(|b| !b.when_locked));

        let text = "
            [[key]]
            keys = 'Super+Q'
            action = 'none'
            [[key]]
            keys = 'Power'
            run = 'notify-send power'
            [[key]]
            keys = 'Super+X'
            action = 'sleep'
        ";
        let (config, problems) = Config::parse(text);
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(config.keys.get(super_q), None);
        assert_eq!(
            config.keys.get(power),
            Some(&KeyBinding {
                keys: power,
                command: Command::Run("notify-send power".into()),
                when_locked: true,
            })
        );
        assert!(config
            .keys
            .get("Super+X".parse().unwrap())
            .is_some_and(|b| b.command == Command::Sleep && b.when_locked));

        let (off, problems) = Config::parse("[[key]]\nkeys = 'Power'\naction = 'none'");
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(off.keys.power(), None);
        assert_eq!(off.power_button, PowerButton::Nothing);
    }

    #[test]
    fn bad_keys_are_reported() {
        let cases = [
            (
                "[[key]]\nkeys = 'NopeKey'\naction = 'quit'",
                "no key called",
            ),
            (
                "[[key]]\nkeys = 'Super+Z'\naction = 'scroll'",
                "only works with a gesture",
            ),
            (
                "[[key]]\nkeys = 'Super+Z'\naction = 'previews'",
                "hold = true",
            ),
            (
                "[[key]]\nkeys = 'Super+Z'",
                "an action, a shortcut or a command",
            ),
        ];
        for (text, expected) in cases {
            let (config, problems) = Config::parse(text);
            assert_eq!(problems.len(), 1, "{text}");
            assert!(problems[0].contains(expected), "{text}: {}", problems[0]);
            assert_eq!(config, Config::default(), "{text}");
        }
    }
}
