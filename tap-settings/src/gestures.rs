//! Gestures and what they can do, in words.

use tap_gesture::{ActionKind, Direction, Edge, Pinch, Trigger};
use toml_edit::{value, Table, TableLike};

/// A movement in a place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub fingers: i64,
    /// "swipe", "pinch", "hold" or "tap".
    pub kind: String,
    /// Such as "left", or "in" for a pinch. Empty for a tap and a hold.
    pub way: String,
    pub edge: Option<String>,
    pub region: Option<String>,
}

/// What a gesture does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Doing {
    Action(String),
    /// The name of a shortcut to send, or its keys.
    Shortcut(String),
    Run(String),
}

type MakeDoing = fn(String) -> Doing;

impl Doing {
    /// What the settings file calls each kind.
    pub const KINDS: [(&'static str, MakeDoing); 3] = [
        ("action", Self::Action),
        ("shortcut", Self::Shortcut),
        ("run", Self::Run),
    ];

    /// The name of its kind, and what is written there.
    pub fn written(&self) -> (&'static str, &str) {
        match self {
            Self::Action(name) => ("action", name),
            Self::Shortcut(shortcut) => ("shortcut", shortcut),
            Self::Run(command) => ("run", command),
        }
    }

    pub fn nothing() -> Self {
        Self::Action("none".into())
    }

    pub fn label(&self) -> String {
        match self {
            Self::Action(name) if name == "none" => "None".into(),
            Self::Action(name) => ActionKind::from_name(name)
                .map(ActionKind::label)
                .unwrap_or(name)
                .into(),
            Self::Shortcut(shortcut) => format!("Shortcut: {shortcut}"),
            Self::Run(command) => format!("Run: {command}"),
        }
    }
}

impl Slot {
    pub fn anywhere(fingers: i64, kind: &str, way: &str) -> Self {
        Self {
            fingers,
            kind: kind.into(),
            way: way.into(),
            edge: None,
            region: None,
        }
    }

    pub fn trigger(&self) -> Option<Trigger> {
        match self.kind.as_str() {
            "tap" => Some(Trigger::Tap),
            "hold" => Some(Trigger::Hold),
            "swipe" => self.way.parse().ok().map(Trigger::Swipe),
            "pinch" => self.way.parse().ok().map(Trigger::Pinch),
            _ => None,
        }
    }

    pub fn read(table: &dyn TableLike) -> Option<(Self, Doing)> {
        let text = |name: &str| Some(table.get(name)?.as_str()?.to_string());
        let (kind, way) = if let Some(way) = text("swipe") {
            ("swipe", way)
        } else if let Some(way) = text("pinch") {
            ("pinch", way)
        } else {
            let is_on = |kind: &&str| table.get(kind).and_then(|on| on.as_bool()) == Some(true);
            (["tap", "hold"].into_iter().find(is_on)?, String::new())
        };
        let mut known = Doing::KINDS.into_iter();
        let doing = known.find_map(|(name, of)| text(name).map(of))?;
        let slot = Self {
            fingers: table.get("fingers")?.as_integer()?,
            kind: kind.into(),
            way,
            edge: text("edge"),
            region: text("region"),
        };
        Some((slot, doing))
    }

    pub fn table(&self) -> Table {
        let mut table = Table::new();
        table["fingers"] = value(self.fingers);
        match self.kind.as_str() {
            kind @ ("tap" | "hold") => table[kind] = value(true),
            kind => table[kind] = value(self.way.as_str()),
        }
        if let Some(edge) = &self.edge {
            table["edge"] = value(edge.as_str());
        }
        if let Some(region) = &self.region {
            table["region"] = value(region.as_str());
        }
        table
    }

    /// Without its place.
    pub fn label(&self) -> String {
        match (self.kind.as_str(), self.way.as_str()) {
            ("tap", _) => "Tap".into(),
            ("hold", _) => "Hold".into(),
            ("pinch", "in") => "Pinch in".into(),
            ("pinch", _) => "Pinch out".into(),
            (_, way) => format!("Swipe {way}"),
        }
    }

    fn fingers_label(&self) -> &'static str {
        match self.fingers {
            1 => "1 finger",
            2 => "2 fingers",
            3 => "3 fingers",
            _ => "4 fingers",
        }
    }

    /// With everything that tells it apart from others.
    pub fn whole_label(&self) -> String {
        let place = match (&self.edge, &self.region) {
            (Some(edge), _) => format!(" from {edge} edge"),
            (_, Some(region)) => format!(" in region {region}"),
            _ => String::new(),
        };
        format!("{}{place}", self.moves_label())
    }

    /// With its fingers, but without its place.
    pub fn moves_label(&self) -> String {
        format!("{}-finger {}", self.fingers, self.label().to_lowercase())
    }

    /// The actions that it can have.
    pub fn actions(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let trigger = self.trigger();
        let none = self.region.is_none().then_some(("none", "None"));
        let actions = ActionKind::ALL.into_iter().filter(move |action| {
            trigger.is_some_and(|trigger| action.allowed_on_gesture(trigger))
        });
        none.into_iter()
            .chain(actions.map(|action| (action.config_name(), action.label())))
    }
}

/// Everything that so many fingers can do.
fn moves(fingers: i64) -> impl Iterator<Item = Slot> {
    let swipes = Direction::ALL.map(|dir| (Trigger::Swipe(dir), "swipe", dir.as_str()));
    let pinches = Pinch::ALL.map(|pinch| (Trigger::Pinch(pinch), "pinch", pinch.as_str()));
    let still = [(Trigger::Tap, "tap", ""), (Trigger::Hold, "hold", "")];
    swipes
        .into_iter()
        .chain(pinches)
        .chain(still)
        .filter(move |(trigger, _, _)| {
            let (swipe, pinch, tap, hold) = match *trigger {
                Trigger::Swipe(dir) => (Some(dir), None, false, false),
                Trigger::Pinch(pinch) => (None, Some(pinch), false, false),
                Trigger::Tap => (None, None, true, false),
                Trigger::Hold => (None, None, false, true),
            };
            usize::try_from(fingers)
                .ok()
                .is_some_and(|n| tap_gesture::validate_trigger(n, swipe, pinch, tap, hold).is_ok())
        })
        .map(move |(_, kind, way)| Slot::anywhere(fingers, kind, way))
}

/// All that a region can have.
pub fn in_region(name: &str) -> impl Iterator<Item = Slot> + '_ {
    (1..=4).flat_map(moves).map(|slot| Slot {
        region: Some(name.into()),
        ..slot
    })
}

/// Gestures that go together, with a title for them and one for each.
pub struct Group {
    pub title: String,
    pub slots: Vec<(String, Slot)>,
}

/// All that make sense, in groups. Others that are in use come last.
pub fn groups(used: &[(Slot, Doing)]) -> Vec<Group> {
    let mut groups = Vec::new();
    for (fingers, title) in [(3, "3 fingers"), (4, "4 fingers")] {
        groups.push(Group {
            title: title.into(),
            slots: moves(fingers).map(|slot| (slot.label(), slot)).collect(),
        });
    }
    for (edge, way) in [
        (Edge::Left, Direction::Right),
        (Edge::Right, Direction::Left),
        (Edge::Top, Direction::Down),
        (Edge::Bottom, Direction::Up),
    ] {
        let slots = (1..=4).map(|fingers| {
            let slot = Slot {
                edge: Some(edge.as_str().into()),
                ..Slot::anywhere(fingers, "swipe", way.as_str())
            };
            (slot.fingers_label().to_string(), slot)
        });
        groups.push(Group {
            title: format!("Swipe from {} edge", edge.as_str()),
            slots: slots.collect(),
        });
    }
    let is_there = |slot: &Slot| {
        let mut all = groups.iter().flat_map(|group| &group.slots);
        all.any(|(_, known)| known == slot)
    };
    let others = used.iter().filter(|(slot, _)| !is_there(slot));
    let others: Vec<_> = others
        .map(|(slot, _)| (slot.whole_label(), slot.clone()))
        .collect();
    if !others.is_empty() {
        groups.push(Group {
            title: "Other gestures".into(),
            slots: others,
        });
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gesture_reads_as_it_was_written() {
        let corner = Slot {
            region: Some("corner".into()),
            ..Slot::anywhere(2, "tap", "")
        };
        let used = [(corner.clone(), Doing::nothing())];
        let all = groups(&used);
        assert_eq!(all.last().unwrap().slots.len(), 1);
        let slots = all.iter().flat_map(|group| &group.slots);
        for (_, slot) in slots {
            for (name, of) in Doing::KINDS {
                let mut table = slot.table();
                table[name] = value("x");
                let doing = of("x".into());
                assert_eq!(doing.written(), (name, "x"));
                assert_eq!(Slot::read(&table), Some((slot.clone(), doing)));
            }
        }
        let label = "2-finger tap in region corner";
        assert_eq!(corner.whole_label(), label);
    }

    #[test]
    fn gesture_actions_include_power_actions() {
        let swipe_down = Slot::anywhere(3, "swipe", "down");
        let names: Vec<_> = swipe_down.actions().map(|(name, _)| name).collect();
        for power in ["sleep", "power-menu", "screen-off", "power-off"] {
            assert!(names.contains(&power), "missing {power} in {names:?}");
        }
        assert!(!names.contains(&"scroll"));
        assert!(!names.contains(&"previews"));

        let swipe_left: Vec<_> = Slot::anywhere(3, "swipe", "left")
            .actions()
            .map(|(name, _)| name)
            .collect();
        assert!(swipe_left.contains(&"scroll"));

        let hold: Vec<_> = Slot::anywhere(3, "hold", "")
            .actions()
            .map(|(name, _)| name)
            .collect();
        assert!(hold.contains(&"previews"));
    }
}
