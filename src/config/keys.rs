//! Keyboard shortcuts from the settings file that tapwm handles itself.

use serde::Deserialize;
use smithay::input::keyboard::Keysym;
use tapdraw::Keys;

use super::{check_command, ActionChoice, ActionKind, Command};
use crate::shortcuts::Shortcut;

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

    pub(super) fn set(&mut self, binding: KeyBinding) {
        self.bindings.retain(|known| known.keys != binding.keys);
        self.bindings.push(binding);
    }

    pub(super) fn remove(&mut self, keys: Keys) {
        self.bindings.retain(|known| known.keys != keys);
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub(super) struct RawKey {
    keys: String,
    action: Option<ActionChoice>,
    shortcut: Option<String>,
    run: Option<String>,
    when_locked: Option<bool>,
}

fn default_when_locked(keys: Keys, command: &Command) -> bool {
    if command
        .action_kind()
        .is_some_and(ActionKind::default_when_locked)
    {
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
    pub(super) fn check(
        self,
        shortcuts: &[Shortcut],
    ) -> Result<(Keys, Option<Command>, bool), String> {
        let keys: Keys = self.keys.parse()?;
        let command = check_command(self.action, self.shortcut, self.run, shortcuts, None)?;
        let when_locked = self
            .when_locked
            .or_else(|| command.as_ref().map(|c| default_when_locked(keys, c)))
            .unwrap_or(false);
        Ok((keys, command, when_locked))
    }
}
