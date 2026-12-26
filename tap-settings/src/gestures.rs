//! Gestures and what they can do, in words.

use toml_edit::{value, Table, TableLike};

/// A movement in a place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub fingers: i64,
    /// "swipe", "pinch" or "tap".
    pub kind: String,
    /// Such as "left", or "in" for a pinch. Empty for a tap.
    pub way: String,
    pub edge: Option<String>,
    pub region: Option<String>,
}

/// What a gesture does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Doing {
    Action(String),
    Run(String),
}

/// The name in the settings file, and what to call it.
pub const ACTIONS: [(&str, &str); 20] = [
    ("none", "Nothing"),
    ("scroll", "Move along the strip"),
    ("focus-left", "Go to the window on the left"),
    ("focus-right", "Go to the window on the right"),
    ("overview", "Show all windows"),
    ("split", "Put two windows side by side"),
    ("close-window", "Close the window"),
    ("float", "Let the window float"),
    ("picture-in-picture", "Move the video to the next corner"),
    ("control-panel", "Open the control panel"),
    ("launcher", "Open the launcher"),
    ("terminal", "Open a terminal"),
    ("on-screen-keyboard", "Show or hide the keyboard"),
    ("lock", "Lock the screen"),
    ("rotate", "Turn the screen"),
    ("rotation-lock", "Lock the rotation"),
    ("next-monitor", "Go to the next monitor"),
    ("move-to-monitor", "Move the window to the next monitor"),
    ("mirror", "Show the same on all monitors"),
    ("quit", "Quit tapwm"),
];

impl Doing {
    pub fn nothing() -> Self {
        Self::Action("none".into())
    }

    pub fn label(&self) -> String {
        match self {
            Self::Action(name) => {
                let known = ACTIONS.iter().find(|(known, _)| known == name);
                known.map_or(name.as_str(), |(_, label)| label).into()
            }
            Self::Run(command) => format!("Run {command}"),
        }
    }
}

const WAYS: [&str; 4] = ["left", "right", "up", "down"];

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

    pub fn read(table: &dyn TableLike) -> Option<(Self, Doing)> {
        let text = |name: &str| Some(table.get(name)?.as_str()?.to_string());
        let (kind, way) = if let Some(way) = text("swipe") {
            ("swipe", way)
        } else if let Some(way) = text("pinch") {
            ("pinch", way)
        } else {
            table.get("tap")?.as_bool().filter(|tap| *tap)?;
            ("tap", String::new())
        };
        let doing = text("run").map(Doing::Run);
        let doing = doing.or_else(|| text("action").map(Doing::Action))?;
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
            "tap" => table["tap"] = value(true),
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
            ("pinch", "in") => "Pinch together".into(),
            ("pinch", _) => "Spread apart".into(),
            (_, way) => format!("Swipe {way}"),
        }
    }

    fn fingers_label(&self) -> &'static str {
        match self.fingers {
            1 => "One finger",
            2 => "Two fingers",
            3 => "Three fingers",
            _ => "Four fingers",
        }
    }

    /// With everything that tells it apart from others.
    pub fn whole_label(&self) -> String {
        let place = match (&self.edge, &self.region) {
            (Some(edge), _) => format!(", from the {edge} edge"),
            (_, Some(region)) => format!(", in the region {region}"),
            _ => String::new(),
        };
        format!(
            "{}, {}{place}",
            self.fingers_label(),
            self.label().to_lowercase()
        )
    }

    /// The actions that it can have.
    pub fn actions(&self) -> impl Iterator<Item = &'static (&'static str, &'static str)> {
        let sideways = self.kind == "swipe" && ["left", "right"].contains(&self.way.as_str());
        ACTIONS
            .iter()
            .filter(move |(name, _)| *name != "scroll" || sideways)
    }
}

/// Gestures that go together, with a title for them and one for each.
pub struct Group {
    pub title: String,
    pub slots: Vec<(String, Slot)>,
}

/// All that make sense, in groups. Others that are in use come last.
pub fn groups(used: &[(Slot, Doing)]) -> Vec<Group> {
    let mut groups = Vec::new();
    for (fingers, title) in [(3, "Three fingers"), (4, "Four fingers")] {
        let swipes = WAYS.map(|way| Slot::anywhere(fingers, "swipe", way));
        let pinches = ["in", "out"].map(|way| Slot::anywhere(fingers, "pinch", way));
        let tap = Slot::anywhere(fingers, "tap", "");
        let slots = swipes.into_iter().chain(pinches).chain([tap]);
        groups.push(Group {
            title: title.into(),
            slots: slots.map(|slot| (slot.label(), slot)).collect(),
        });
    }
    for (edge, way) in [
        ("left", "right"),
        ("right", "left"),
        ("top", "down"),
        ("bottom", "up"),
    ] {
        let slots = (1..=4).map(|fingers| {
            let slot = Slot {
                edge: Some(edge.into()),
                ..Slot::anywhere(fingers, "swipe", way)
            };
            (slot.fingers_label().to_string(), slot)
        });
        groups.push(Group {
            title: format!("Swipe in from the {edge} edge"),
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
            title: "Others".into(),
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
            let mut table = slot.table();
            table["run"] = value("x");
            assert_eq!(
                Slot::read(&table),
                Some((slot.clone(), Doing::Run("x".into())))
            );
        }
        let label = "Two fingers, tap, in the region corner";
        assert_eq!(corner.whole_label(), label);
    }
}
