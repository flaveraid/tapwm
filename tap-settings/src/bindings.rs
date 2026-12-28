//! Compositor keyboard shortcuts (`[[key]]`) and what they can do, in words.

use tapdraw::Keys;
use toml_edit::{value, Table, TableLike};

use crate::{
    gestures::{self, Doing},
    shortcuts,
};

/// Hardware keys offered directly on the shortcut pad and grouped together.
pub const HARDWARE_KEYS: [&str; 7] = [
    "Volume up",
    "Volume down",
    "Mute",
    "Play",
    "Next track",
    "Previous track",
    "Power",
];

/// Extra actions that `[[key]]` supports beyond gestures.
pub const POWER_ACTIONS: [(&str, &str); 4] = [
    ("sleep", "Sleep"),
    ("power-menu", "Power menu"),
    ("screen-off", "Turn off screen"),
    ("power-off", "Power off"),
];

/// A keyboard shortcut handled by tapwm itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBinding {
    pub keys: String,
    pub doing: Doing,
    /// `None` lets tapwm choose based on the keys and action.
    pub when_locked: Option<bool>,
}

/// Whether two key strings refer to the same shortcut.
pub fn same_keys(a: &str, b: &str) -> bool {
    match (a.parse::<Keys>(), b.parse::<Keys>()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.trim().eq_ignore_ascii_case(b.trim()),
    }
}

/// Display name for a binding's keys.
pub fn label(keys: &str) -> String {
    shortcuts::tidy(keys)
}

/// All actions allowed in `[[key]]`.
pub fn actions() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    let gesture = gestures::ACTIONS
        .iter()
        .filter(|(name, _)| !matches!(*name, "scroll" | "previews"));
    gesture.chain(POWER_ACTIONS.iter())
}

/// What to call what a key binding does.
pub fn action_label(doing: &Doing) -> String {
    match doing {
        Doing::Action(name) => {
            let known = actions().find(|(known, _)| known == name);
            known.map_or(name.as_str(), |(_, label)| label).into()
        }
        other => other.label(),
    }
}

fn is_hardware_key(keys: &str) -> bool {
    let Ok(parsed) = keys.parse::<Keys>() else {
        return false;
    };
    HARDWARE_KEYS
        .iter()
        .filter_map(|known| known.parse::<Keys>().ok())
        .any(|known| known.key == parsed.key)
}

/// Mirrors `default_when_locked` in `src/config.rs`.
pub fn default_when_locked(keys: &str, doing: &Doing) -> bool {
    if let Doing::Action(name) = doing {
        return matches!(
            name.as_str(),
            "on-screen-keyboard" | "sleep" | "power-menu" | "lock" | "screen-off" | "power-off"
        );
    }
    matches!(doing, Doing::Run(_)) && is_hardware_key(keys)
}

impl KeyBinding {
    pub fn read(table: &dyn TableLike) -> Option<Self> {
        let text = |name: &str| Some(table.get(name)?.as_str()?.to_string());
        let keys = text("keys")?;
        let mut known = Doing::KINDS.into_iter();
        let doing = known.find_map(|(name, of)| text(name).map(of))?;
        let when_locked = table.get("when-locked").and_then(|item| item.as_bool());
        Some(Self {
            keys,
            doing,
            when_locked,
        })
    }

    pub fn table(&self) -> Table {
        let mut table = Table::new();
        table["keys"] = value(self.keys.as_str());
        let (kind, text) = self.doing.written();
        table[kind] = value(text);
        if let Some(when_locked) = self.when_locked {
            table["when-locked"] = value(when_locked);
        }
        table
    }

    /// Effective lock-screen behaviour.
    pub fn works_when_locked(&self) -> bool {
        self.when_locked
            .unwrap_or_else(|| default_when_locked(&self.keys, &self.doing))
    }

    /// Whether this matches another binding semantically (ignoring key spelling).
    pub fn matches(&self, other: &Self) -> bool {
        same_keys(&self.keys, &other.keys)
            && self.doing == other.doing
            && self.works_when_locked() == other.works_when_locked()
    }
}

/// Bindings grouped for display. Any that are not in a known group come last.
pub struct Group {
    pub title: &'static str,
    pub bindings: Vec<KeyBinding>,
}

fn group_of(binding: &KeyBinding) -> &'static str {
    if is_hardware_key(&binding.keys) {
        return "Hardware keys";
    }
    match &binding.doing {
        Doing::Action(name) => match name.as_str() {
            "focus-left" | "focus-right" | "overview" | "close-window" | "split" | "float"
            | "picture-in-picture" => "Windows",
            "next-monitor" | "move-to-monitor" | "mirror" | "rotate" | "rotation-lock" => "Display",
            "terminal" | "launcher" | "control-panel" | "on-screen-keyboard" | "lock" | "sleep"
            | "power-menu" | "screen-off" | "power-off" | "quit" => "Apps and system",
            _ => "Custom shortcuts",
        },
        _ => "Custom shortcuts",
    }
}

/// Group bindings using defaults to place disabled defaults in their original group.
pub fn groups(all: &[KeyBinding], defaults: &[KeyBinding]) -> Vec<Group> {
    let order = [
        "Windows",
        "Apps and system",
        "Display",
        "Hardware keys",
        "Custom shortcuts",
    ];
    let mut grouped: Vec<Group> = order
        .into_iter()
        .map(|title| Group {
            title,
            bindings: Vec::new(),
        })
        .collect();
    for binding in all {
        let default = defaults.iter().find(|d| same_keys(&d.keys, &binding.keys));
        let title = match default {
            Some(default) => group_of(default),
            None => "Custom shortcuts",
        };
        if let Some(group) = grouped.iter_mut().find(|g| g.title == title) {
            group.bindings.push(binding.clone());
        }
    }
    grouped.retain(|g| !g.bindings.is_empty());
    grouped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_binding_reads_as_it_was_written() {
        let binding = KeyBinding {
            keys: "Super+Q".into(),
            doing: Doing::Action("close-window".into()),
            when_locked: Some(true),
        };
        assert_eq!(KeyBinding::read(&binding.table()), Some(binding));
        assert!(same_keys("super + return", "Super+Enter"));
        assert!(!same_keys("Super+Q", "Super+W"));
        assert!(actions().all(|(name, _)| !matches!(*name, "scroll" | "previews")));
        assert!(actions().any(|(name, _)| *name == "power-off"));
    }

    #[test]
    fn default_when_locked_matches_compositor_rules() {
        let run = Doing::Run("wpctl".into());
        assert!(default_when_locked("Volume up", &run));
        assert!(default_when_locked("Power", &run));
        assert!(!default_when_locked("Super+X", &run));
        assert!(default_when_locked(
            "Super+X",
            &Doing::Action("sleep".into())
        ));
        assert!(!default_when_locked(
            "Super+X",
            &Doing::Action("terminal".into())
        ));
    }
}
