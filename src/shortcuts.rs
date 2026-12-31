//! Keyboard shortcuts that a tap or a gesture sends, such as Ctrl+C.
//!
//! The settings give some of them a name, with keys of their own for terminals and for single
//! apps. The keys go the same way as those of the physical keyboard, so they also reach input
//! methods and the shortcuts of tapwm itself.

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;
use smithay::{
    backend::input::KeyState,
    input::keyboard::{
        xkb::{self, LayoutIndex, LevelIndex},
        Keycode, Keysym,
    },
    reexports::calloop::channel::{self, Event},
};
use tapdraw::{Keys, Library, Modifier};
use tracing::{debug, warn};

use crate::state::{app_id, App};

/// The most characters that a key has, with Shift and AltGr.
const LEVELS: LevelIndex = 4;

/// The keys of a shortcut with a name. `None` is for an app that has no such shortcut.
#[derive(Debug, Clone, PartialEq)]
pub struct Shortcut {
    pub name: String,
    keys: Keys,
    terminal: Option<Keys>,
    /// By the names that apps give their windows.
    apps: BTreeMap<String, Option<Keys>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawShortcut {
    pub name: String,
    keys: String,
    terminal: Option<String>,
    #[serde(default)]
    apps: BTreeMap<String, String>,
}

/// Where keys go.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Target {
    /// Nothing gets them, as in the overview.
    Nothing,
    /// It is not known yet whether this app is a terminal.
    Unknown(String),
    App {
        app_id: String,
        is_terminal: bool,
    },
    /// Something that is not a window, such as the search. It has the usual shortcuts.
    #[default]
    Other,
}

/// What became of a shortcut that was to be sent.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Sent(Keys),
    /// This app has no such shortcut.
    NotIn(String),
    /// Nothing gets the keys.
    NoApp,
    /// It is not known yet which keys are right for the app.
    NotReady,
    /// The keyboard layout does not have one of the keys.
    NoKey,
}

impl RawShortcut {
    pub fn check(self) -> Result<Shortcut, String> {
        // Empty for an app that has no such shortcut.
        let read = |keys: &str| match keys.trim() {
            "" => Ok(None),
            keys => keys.parse().map(Some),
        };
        let name = self.name.trim();
        if name.is_empty() {
            return Err("needs a name".into());
        }
        let keys = self.keys.parse()?;
        let apps = self.apps.into_iter();
        Ok(Shortcut {
            name: name.into(),
            keys,
            terminal: self.terminal.map_or(Ok(Some(keys)), |keys| read(&keys))?,
            apps: apps
                .map(|(app_id, keys)| Ok((app_id, read(&keys)?)))
                .collect::<Result<_, String>>()?,
        })
    }
}

impl Shortcut {
    /// What to press for this target. `None` if it has no such shortcut.
    pub fn keys_for(&self, target: &Target, terminals_differ: bool) -> Option<Keys> {
        match target {
            Target::Nothing | Target::Unknown(_) => None,
            Target::Other => Some(self.keys),
            Target::App {
                app_id,
                is_terminal,
            } => {
                let mut apps = self.apps.iter();
                let own = apps.find(|(known, _)| known.eq_ignore_ascii_case(app_id));
                match own {
                    Some((_, keys)) => *keys,
                    None if *is_terminal && terminals_differ => self.terminal,
                    None => Some(self.keys),
                }
            }
        }
    }

    /// The longest of its keys as text, for a place that has room for each of them.
    pub fn longest(&self, terminals_differ: bool) -> String {
        let terminal = self.terminal.filter(|_| terminals_differ);
        let others = terminal
            .into_iter()
            .chain(self.apps.values().flatten().copied());
        let all = others.chain([self.keys]).map(|keys| keys.to_string());
        all.max_by_key(|keys| keys.chars().count())
            .unwrap_or_default()
    }
}

/// Sends shortcuts to the app that has the keys.
#[derive(Debug, Default)]
pub struct Shortcuts {
    /// What gets the keys of a shortcut from the bar or a gesture.
    pub target: Target,
    pub terminals: Terminals,
}

/// Which windows are those of a terminal. A thread looks that up in the files of apps.
#[derive(Debug)]
pub struct Terminals {
    pub library: Library,
    /// `None` until the answer is there.
    known: HashMap<String, Option<bool>>,
}

impl Default for Terminals {
    fn default() -> Self {
        Self {
            library: Library::system(),
            known: HashMap::new(),
        }
    }
}

/// A key to press and how to get this character from it.
fn find(keymap: &xkb::Keymap, active: LayoutIndex, key: Keysym) -> Option<(Keycode, LevelIndex)> {
    // Another layout has it if this one is for other letters, as for shortcuts of a physical
    // keyboard.
    let others = (0..keymap.num_layouts()).filter(|layout| *layout != active);
    let layouts = [active].into_iter().chain(others);
    let mut ways = layouts.flat_map(|layout| (0..LEVELS).map(move |level| (layout, level)));
    ways.find_map(|(layout, level)| {
        let mut codes = keymap.min_keycode().raw()..=keymap.max_keycode().raw();
        let code = codes.find(|code| {
            let code = Keycode::new(*code);
            layout < keymap.num_layouts_for_key(code)
                && keymap.key_get_syms_by_level(code, layout, level) == [key]
        })?;
        Some((Keycode::new(code), level))
    })
}

/// All keys to press in this order, to let go in the other one.
fn presses(keymap: &xkb::Keymap, active: LayoutIndex, keys: Keys) -> Option<Vec<Keycode>> {
    let (key, level) = find(keymap, active, keys.key)?;
    let mut held: Vec<Keysym> = keys.modifiers().map(Modifier::key).collect();
    for (bit, key) in [(1, Modifier::Shift.key()), (2, Keysym::ISO_Level3_Shift)] {
        if level & bit != 0 && !held.contains(&key) {
            held.push(key);
        }
    }
    let held = held.into_iter();
    let codes = held.map(|key| Some(find(keymap, active, key)?.0));
    codes.chain([Some(key)]).collect()
}

impl App {
    /// Find out which app gets the keys now.
    pub fn update_shortcut_target(&mut self) {
        let Some(focus) = self.input.keyboard.current_focus() else {
            self.shortcuts.target = Target::Nothing;
            return;
        };
        let root = self.root_window_surface(&focus);
        let window = root.and_then(|root| self.window_for(&root));
        self.shortcuts.target = match window {
            Some(window) => {
                let app_id = app_id(window);
                match self.is_terminal(&app_id) {
                    Some(is_terminal) => Target::App {
                        app_id,
                        is_terminal,
                    },
                    None => Target::Unknown(app_id),
                }
            }
            None => Target::Other,
        };
    }

    /// `None` if that is not known yet.
    fn is_terminal(&mut self, app_id: &str) -> Option<bool> {
        if let Some(known) = self.shortcuts.terminals.known.get(app_id) {
            return *known;
        }
        let (answer, answers) = channel::channel();
        let source = self.loop_handle.insert_source(answers, |event, _, app| {
            if let Event::Msg((app_id, is_terminal)) = event {
                app.shortcuts
                    .terminals
                    .known
                    .insert(app_id, Some(is_terminal));
            }
        });
        if let Err(err) = source {
            warn!(%err, "cannot find out which apps are terminals");
            return None;
        }
        self.shortcuts.terminals.known.insert(app_id.into(), None);
        let (library, app_id) = (self.shortcuts.terminals.library.clone(), app_id.to_string());
        std::thread::spawn(move || {
            let is_terminal = library.is_terminal(&app_id);
            // If tapwm has ended, nobody needs to know.
            let _ = answer.send((app_id, is_terminal));
        });
        None
    }

    /// Press the keys of a shortcut, which has a name in the settings or is just keys.
    pub fn send_shortcut(&mut self, shortcut: &str) -> Outcome {
        let differ = self.settings.config.terminal_shortcuts;
        let keys = match self.settings.config.shortcut(shortcut) {
            Some(shortcut) => shortcut.keys_for(&self.shortcuts.target, differ),
            None => match shortcut.parse() {
                Ok(keys) => Some(keys),
                Err(problem) => {
                    warn!("{problem}");
                    return Outcome::NoKey;
                }
            },
        };
        let Some(keys) = keys else {
            debug!(shortcut, target = ?self.shortcuts.target, "not available here");
            return match &self.shortcuts.target {
                Target::App { app_id, .. } => Outcome::NotIn(app_id.clone()),
                Target::Unknown(_) => Outcome::NotReady,
                Target::Nothing | Target::Other => Outcome::NoApp,
            };
        };
        let Some(keymap) = self.physical_keymap() else {
            return Outcome::NoKey;
        };
        let layout = self
            .input
            .keyboard
            .modifier_state()
            .serialized
            .layout_effective;
        let Some(codes) = presses(&keymap, layout, keys) else {
            warn!("the keyboard layout has no key for {keys}");
            return Outcome::NoKey;
        };
        let has_target = self.shortcuts.target != Target::Nothing;
        let time = self.now().as_millis() as u32;
        for code in &codes {
            self.key(*code, KeyState::Pressed, time);
        }
        // Without an app, it can still be a shortcut of tapwm.
        let is_ours = codes.iter().any(|code| self.input.is_suppressed(*code));
        for code in codes.iter().rev() {
            self.key(*code, KeyState::Released, time);
        }
        if has_target || is_ours {
            Outcome::Sent(keys)
        } else {
            Outcome::NoApp
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shortcut(text: &str) -> Shortcut {
        toml::from_str::<RawShortcut>(text)
            .unwrap()
            .check()
            .unwrap()
    }

    fn keys(shortcut: &Shortcut, app_id: &str, is_terminal: bool, differ: bool) -> String {
        let target = Target::App {
            app_id: app_id.into(),
            is_terminal,
        };
        let keys = shortcut.keys_for(&target, differ);
        keys.map_or(String::new(), |keys| keys.to_string())
    }

    #[test]
    fn keys_depend_on_the_app() {
        let copy = shortcut(
            "name = 'Copy'\nkeys = 'Ctrl+C'\nterminal = 'Ctrl+Shift+C'\n\
             apps = { emacs = 'Alt+W', game = '' }",
        );
        assert_eq!(keys(&copy, "firefox", false, true), "Ctrl+C");
        assert_eq!(keys(&copy, "foot", true, true), "Ctrl+Shift+C");
        assert_eq!(keys(&copy, "foot", true, false), "Ctrl+C");
        assert_eq!(keys(&copy, "Emacs", true, true), "Alt+W");
        assert_eq!(keys(&copy, "game", false, true), "");
        assert_eq!(copy.keys_for(&Target::Other, true), "Ctrl+C".parse().ok());
        // Ctrl+C would end what runs in a terminal, so wait until that is known.
        assert_eq!(copy.keys_for(&Target::Nothing, true), None);
        assert_eq!(copy.keys_for(&Target::Unknown("foot".into()), true), None);
        assert_eq!(copy.longest(true), "Ctrl+Shift+C");
        assert_eq!(copy.longest(false), "Ctrl+C");
    }

    #[test]
    fn terminals_have_the_same_keys_unless_something_else_is_set() {
        let same = shortcut("name = 'Reload'\nkeys = 'F5'");
        assert_eq!(keys(&same, "foot", true, true), "F5");
        let none = shortcut("name = 'Undo'\nkeys = 'Ctrl+Z'\nterminal = ''");
        assert_eq!(keys(&none, "foot", true, true), "");
        assert_eq!(keys(&none, "foot", true, false), "Ctrl+Z");
    }

    fn keymap(layout: &str) -> xkb::Keymap {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let flags = xkb::KEYMAP_COMPILE_NO_FLAGS;
        xkb::Keymap::new_from_names(&context, "", "", layout, "", None, flags).unwrap()
    }

    /// What an app would see, by the names of the characters or keys.
    fn seen(layouts: &str, active: LayoutIndex, keys: &str) -> Option<String> {
        let keymap = keymap(layouts);
        let codes = presses(&keymap, active, keys.parse().unwrap())?;
        let mut state = xkb::State::new(&keymap);
        state.update_mask(0, 0, 0, 0, 0, active);
        let mut names = Vec::new();
        for code in codes {
            names.push(xkb::keysym_get_name(state.key_get_one_sym(code)));
            state.update_key(code, xkb::KeyDirection::Down);
        }
        Some(names.join(" "))
    }

    #[test]
    fn keys_are_found_in_every_layout() {
        let seen = |layouts, active, keys| seen(layouts, active, keys).unwrap_or_default();
        assert_eq!(seen("us", 0, "Ctrl+C"), "Control_L c");
        assert_eq!(seen("us", 0, "Ctrl+Shift+V"), "Control_L Shift_L V");
        assert_eq!(seen("us", 0, "F5"), "F5");
        assert_eq!(seen("us", 0, "x"), "x");
        assert_eq!(seen("us", 0, "Super"), "Super_L");
        assert_eq!(seen("us", 0, "Ctrl+Alt+Delete"), "Control_L Alt_L Delete");
        // Where a character needs Shift or AltGr, these come along.
        assert_eq!(seen("us", 0, "Ctrl++"), "Control_L Shift_L plus");
        assert_eq!(seen("de", 0, "Ctrl++"), "Control_L plus");
        assert_eq!(seen("de", 0, "@"), "ISO_Level3_Shift at");
        assert_eq!(seen("fr", 0, "Ctrl+A"), "Control_L a");
        // Apps look at the other layouts by themselves for a shortcut.
        assert_eq!(seen("us,ru", 1, "Ctrl+C"), "Control_L Cyrillic_es");
        assert_eq!(seen("us", 0, "Ctrl+ß"), "");
    }
}
