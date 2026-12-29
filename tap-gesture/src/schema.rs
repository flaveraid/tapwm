//! Canonical gesture types, action metadata, and validation rules.

use std::{fmt, str::FromStr};

/// Error returned when parsing a direction, edge, or pinch name fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnknownValue;

impl fmt::Display for UnknownValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("unknown gesture value")
    }
}

impl std::error::Error for UnknownValue {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Up => "up",
            Self::Down => "down",
        }
    }
}

impl FromStr for Direction {
    type Err = UnknownValue;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            "up" => Ok(Self::Up),
            "down" => Ok(Self::Down),
            _ => Err(UnknownValue),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Top, Self::Bottom];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
}

impl FromStr for Edge {
    type Err = UnknownValue;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            "top" => Ok(Self::Top),
            "bottom" => Ok(Self::Bottom),
            _ => Err(UnknownValue),
        }
    }
}

/// Fingers that move together or apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Pinch {
    In,
    Out,
}

impl Pinch {
    pub const ALL: [Self; 2] = [Self::In, Self::Out];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::In => "in",
            Self::Out => "out",
        }
    }
}

impl FromStr for Pinch {
    type Err = UnknownValue;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "in" => Ok(Self::In),
            "out" => Ok(Self::Out),
            _ => Err(UnknownValue),
        }
    }
}

/// The movement that sets off a gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Trigger {
    Tap,
    /// Fingers that land and stay where they are.
    Hold,
    Swipe(Direction),
    Pinch(Pinch),
}

/// Where a gesture has to start.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Place {
    Region(String),
    Edge(Edge),
    Anywhere,
}

/// Built-in compositor actions shared by gestures and key bindings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum ActionKind {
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
}

impl ActionKind {
    /// Ordered list matching the settings UI display order.
    pub const ALL: [Self; 24] = [
        Self::Scroll,
        Self::FocusLeft,
        Self::FocusRight,
        Self::Overview,
        Self::Previews,
        Self::Split,
        Self::CloseWindow,
        Self::Float,
        Self::PictureInPicture,
        Self::ControlPanel,
        Self::Launcher,
        Self::Terminal,
        Self::OnScreenKeyboard,
        Self::Lock,
        Self::Rotate,
        Self::RotationLock,
        Self::NextMonitor,
        Self::MoveToMonitor,
        Self::Mirror,
        Self::Quit,
        Self::Sleep,
        Self::PowerMenu,
        Self::ScreenOff,
        Self::PowerOff,
    ];

    pub const fn config_name(self) -> &'static str {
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
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|action| action.config_name() == name)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Scroll => "Scroll windows",
            Self::FocusLeft => "Focus window on the left",
            Self::FocusRight => "Focus window on the right",
            Self::Overview => "Overview",
            Self::Previews => "Window previews",
            Self::Split => "Toggle split view",
            Self::CloseWindow => "Close window",
            Self::Float => "Toggle floating window",
            Self::PictureInPicture => "Move picture-in-picture to next corner",
            Self::ControlPanel => "Toggle control panel",
            Self::Launcher => "Open launcher",
            Self::Terminal => "Open terminal",
            Self::OnScreenKeyboard => "Toggle on-screen keyboard",
            Self::Lock => "Lock screen",
            Self::Rotate => "Rotate screen by 90°",
            Self::RotationLock => "Toggle rotation lock",
            Self::NextMonitor => "Focus next monitor",
            Self::MoveToMonitor => "Move window to next monitor",
            Self::Mirror => "Toggle screen mirroring",
            Self::Quit => "Quit tapwm",
            Self::Sleep => "Sleep",
            Self::PowerMenu => "Power menu",
            Self::ScreenOff => "Turn off screen",
            Self::PowerOff => "Power off",
        }
    }

    pub const fn needs_bar(self) -> bool {
        matches!(self, Self::ControlPanel | Self::Previews)
    }

    pub const fn allowed_on_gesture(self, trigger: Trigger) -> bool {
        validate_action(self, Some(trigger)).is_ok()
    }

    pub const fn allowed_on_key(self) -> bool {
        validate_action(self, None).is_ok()
    }

    pub const fn is_power_action(self) -> bool {
        matches!(
            self,
            Self::Sleep | Self::PowerMenu | Self::ScreenOff | Self::PowerOff
        )
    }

    pub const fn default_when_locked(self) -> bool {
        matches!(
            self,
            Self::OnScreenKeyboard
                | Self::Sleep
                | Self::PowerMenu
                | Self::Lock
                | Self::ScreenOff
                | Self::PowerOff
        )
    }
}

/// Check whether an action is valid for a gesture trigger, or for a key when `trigger` is `None`.
pub const fn validate_action(
    action: ActionKind,
    trigger: Option<Trigger>,
) -> Result<(), &'static str> {
    match action {
        ActionKind::Scroll => match trigger {
            None => Err("scroll only works with a gesture"),
            Some(Trigger::Swipe(Direction::Left | Direction::Right)) => Ok(()),
            Some(_) => Err("scroll only works with a left or right swipe"),
        },
        ActionKind::Previews => match trigger {
            Some(Trigger::Hold) => Ok(()),
            _ => Err("previews only works with hold = true"),
        },
        _ => Ok(()),
    }
}

/// Validate finger count and trigger fields for a gesture.
pub fn validate_trigger(
    fingers: usize,
    swipe: Option<Direction>,
    pinch: Option<Pinch>,
    tap: bool,
    hold: bool,
) -> Result<Trigger, String> {
    if !(1..=4).contains(&fingers) {
        return Err(format!("fingers must be from 1 to 4, not {fingers}"));
    }
    match (swipe, pinch, tap, hold) {
        (Some(direction), None, false, false) => Ok(Trigger::Swipe(direction)),
        (None, Some(_), false, false) if fingers < 2 => {
            Err("a pinch needs two fingers or more".into())
        }
        (None, Some(pinch), false, false) => Ok(Trigger::Pinch(pinch)),
        (None, None, true, false) => Ok(Trigger::Tap),
        // Apps have long presses of their own.
        (None, None, false, true) if fingers < 3 => {
            Err("hold = true needs three or four fingers".into())
        }
        (None, None, false, true) => Ok(Trigger::Hold),
        _ => Err("needs one of a swipe direction, a pinch, tap = true or hold = true".into()),
    }
}

/// Validate edge/region mutual exclusion and minimum finger rules for a gesture place.
/// Callers check whether a returned `Place::Region(name)` exists in the config.
pub fn validate_place(
    fingers: usize,
    edge: Option<Edge>,
    region: Option<String>,
) -> Result<Place, String> {
    match (edge, region) {
        (Some(_), Some(_)) => Err("can have an edge or a region, not both".into()),
        (Some(edge), None) => Ok(Place::Edge(edge)),
        (None, Some(name)) => Ok(Place::Region(name)),
        (None, None) if fingers < 3 => {
            Err("one and two finger gestures need an edge or a region".into())
        }
        (None, None) => Ok(Place::Anywhere),
    }
}

/// Validate both trigger and place for a gesture definition.
pub fn validate_gesture(
    fingers: usize,
    swipe: Option<Direction>,
    pinch: Option<Pinch>,
    tap: bool,
    hold: bool,
    edge: Option<Edge>,
    region: Option<String>,
) -> Result<(Trigger, Place), String> {
    let trigger = validate_trigger(fingers, swipe, pinch, tap, hold)?;
    let place = validate_place(fingers, edge, region)?;
    Ok((trigger, place))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for dir in Direction::ALL {
            assert_eq!(dir.as_str().parse(), Ok(dir));
        }
        assert_eq!("sideways".parse::<Direction>(), Err(UnknownValue));

        for edge in Edge::ALL {
            assert_eq!(edge.as_str().parse(), Ok(edge));
        }
        assert_eq!("center".parse::<Edge>(), Err(UnknownValue));

        for pinch in Pinch::ALL {
            assert_eq!(pinch.as_str().parse(), Ok(pinch));
        }
        assert_eq!("twist".parse::<Pinch>(), Err(UnknownValue));

        for action in ActionKind::ALL {
            assert_eq!(ActionKind::from_name(action.config_name()), Some(action));
            assert!(!action.label().is_empty());
        }
        assert_eq!(ActionKind::from_name("none"), None);
    }

    #[test]
    fn action_metadata_matches_rules() {
        assert!(ActionKind::ControlPanel.needs_bar());
        assert!(ActionKind::Previews.needs_bar());
        assert!(!ActionKind::Overview.needs_bar());

        assert!(ActionKind::Scroll.allowed_on_gesture(Trigger::Swipe(Direction::Left)));
        assert!(ActionKind::Scroll.allowed_on_gesture(Trigger::Swipe(Direction::Right)));
        assert!(!ActionKind::Scroll.allowed_on_gesture(Trigger::Swipe(Direction::Up)));
        assert!(!ActionKind::Scroll.allowed_on_key());

        assert!(ActionKind::Previews.allowed_on_gesture(Trigger::Hold));
        assert!(!ActionKind::Previews.allowed_on_gesture(Trigger::Tap));
        assert!(!ActionKind::Previews.allowed_on_key());

        assert!(ActionKind::Overview.allowed_on_key());
        assert!(ActionKind::Sleep.is_power_action());
        assert!(ActionKind::PowerMenu.is_power_action());
        assert!(ActionKind::ScreenOff.is_power_action());
        assert!(ActionKind::PowerOff.is_power_action());
        assert!(!ActionKind::Lock.is_power_action());

        for locked in [
            ActionKind::OnScreenKeyboard,
            ActionKind::Lock,
            ActionKind::Sleep,
            ActionKind::PowerMenu,
            ActionKind::ScreenOff,
            ActionKind::PowerOff,
        ] {
            assert!(locked.default_when_locked());
        }
        assert!(!ActionKind::Terminal.default_when_locked());
    }

    #[test]
    fn gesture_validation_checks_bounds_and_combinations() {
        assert!(validate_trigger(0, Some(Direction::Up), None, false, false).is_err());
        assert!(validate_trigger(5, None, None, true, false).is_err());
        assert!(validate_trigger(1, None, Some(Pinch::In), false, false).is_err());
        assert_eq!(
            validate_trigger(2, None, Some(Pinch::Out), false, false),
            Ok(Trigger::Pinch(Pinch::Out))
        );
        assert!(validate_trigger(2, None, None, false, true).is_err());
        assert_eq!(
            validate_trigger(3, None, None, false, true),
            Ok(Trigger::Hold)
        );
        assert!(validate_trigger(3, Some(Direction::Up), None, true, false).is_err());
        assert!(validate_trigger(3, None, None, false, false).is_err());

        assert!(validate_place(3, Some(Edge::Top), Some("r".into())).is_err());
        assert!(validate_place(2, None, None).is_err());
        assert_eq!(validate_place(3, None, None), Ok(Place::Anywhere));
        assert_eq!(
            validate_place(1, Some(Edge::Left), None),
            Ok(Place::Edge(Edge::Left))
        );
        assert_eq!(
            validate_place(1, None, Some("corner".into())),
            Ok(Place::Region("corner".into()))
        );
        assert_eq!(
            validate_gesture(
                1,
                Some(Direction::Up),
                None,
                false,
                false,
                Some(Edge::Bottom),
                None
            ),
            Ok((Trigger::Swipe(Direction::Up), Place::Edge(Edge::Bottom)))
        );
    }
}
