//! What the keys of a keyboard mean, and keys that repeat while they are held.

use std::{
    fs::File,
    os::{fd::OwnedFd, unix::fs::FileExt},
    time::Duration,
};

use xkbcommon::xkb::{self, keysyms, Keycode, Keysym};

/// Real ones are far smaller.
const LARGEST_KEYMAP: u32 = 4 << 20;
/// Between the numbers of the kernel and those of a keymap.
const OFFSET: u32 = 8;

/// What a key does here.
#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Text(String),
    Back,
    /// The whole word before.
    BackWord,
    Enter,
    Escape,
    Left,
    Right,
    Up,
    Down,
}

pub struct Keys {
    state: Option<xkb::State>,
    /// The first time after this, and the next ones after that. `None` for never.
    repeat: Option<(Duration, Duration)>,
    held: Option<Held>,
}

struct Held {
    code: u32,
    key: Key,
    next: Duration,
}

impl Default for Keys {
    fn default() -> Self {
        Self {
            state: None,
            repeat: Some((Duration::from_millis(400), Duration::from_millis(40))),
            held: None,
        }
    }
}

impl Keys {
    pub fn set_keymap(&mut self, file: OwnedFd, size: u32) {
        let mut text = vec![0; size.min(LARGEST_KEYMAP) as usize];
        // Others read the same file, so where they are in it does not count.
        let read = File::from(file).read_exact_at(&mut text, 0);
        let text = String::from_utf8_lossy(&text);
        let text = text.trim_end_matches('\0').to_string();
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let format = xkb::KEYMAP_FORMAT_TEXT_V1;
        let flags = xkb::KEYMAP_COMPILE_NO_FLAGS;
        let keymap = read
            .ok()
            .and_then(|_| xkb::Keymap::new_from_string(&context, text, format, flags));
        self.state = keymap.map(|keymap| xkb::State::new(&keymap));
        self.held = None;
    }

    /// `rate` is in keys per second, `delay` in milliseconds.
    pub fn set_repeat(&mut self, rate: i32, delay: i32) {
        let rate = u32::try_from(rate).ok().filter(|rate| *rate > 0);
        let delay = Duration::from_millis(delay.max(0) as u64);
        self.repeat = rate.map(|rate| (delay, Duration::from_secs(1) / rate));
    }

    pub fn set_modifiers(&mut self, down: u32, latched: u32, locked: u32, layout: u32) {
        if let Some(state) = &mut self.state {
            state.update_mask(down, latched, locked, 0, 0, layout);
        }
    }

    /// Whether letters come out as capitals until that key is pressed again.
    pub fn is_caps_lock_on(&self) -> bool {
        let is_on = |state: &xkb::State| {
            state.mod_name_is_active(xkb::MOD_NAME_CAPS, xkb::STATE_MODS_LOCKED)
        };
        self.state.as_ref().is_some_and(is_on)
    }

    pub fn press(&mut self, code: u32, now: Duration) -> Option<Key> {
        let state = self.state.as_ref()?;
        let number = Keycode::new(code.checked_add(OFFSET)?);
        let is_down = |name: &str| state.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE);
        let (ctrl, alt) = (is_down(xkb::MOD_NAME_CTRL), is_down(xkb::MOD_NAME_ALT));
        let is_plain = !ctrl && !alt && !is_down(xkb::MOD_NAME_LOGO);
        let text = is_plain.then(|| state.key_get_utf8(number));
        let key = meaning(state.key_get_one_sym(number), text, ctrl)?;
        let repeats = state.get_keymap().key_repeats(number);
        let repeats = repeats && !matches!(key, Key::Enter | Key::Escape);
        self.held = self.repeat.filter(|_| repeats).map(|(delay, _)| Held {
            code,
            key: key.clone(),
            next: now + delay,
        });
        Some(key)
    }

    pub fn release(&mut self, code: u32) {
        self.held.take_if(|held| held.code == code);
    }

    pub fn release_all(&mut self) {
        self.held = None;
    }

    pub fn deadline(&self) -> Option<Duration> {
        self.held.as_ref().map(|held| held.next)
    }

    /// The held key once more, if it is time for that.
    pub fn again(&mut self, now: Duration) -> Option<Key> {
        let (_, pause) = self.repeat?;
        let held = self.held.as_mut().filter(|held| now >= held.next)?;
        held.next = now + pause;
        Some(held.key.clone())
    }
}

fn meaning(symbol: Keysym, text: Option<String>, ctrl: bool) -> Option<Key> {
    Some(match symbol.raw() {
        keysyms::KEY_BackSpace if ctrl => Key::BackWord,
        keysyms::KEY_w if ctrl => Key::BackWord,
        keysyms::KEY_BackSpace => Key::Back,
        keysyms::KEY_Return | keysyms::KEY_KP_Enter => Key::Enter,
        keysyms::KEY_Escape => Key::Escape,
        keysyms::KEY_Left => Key::Left,
        keysyms::KEY_Right | keysyms::KEY_Tab => Key::Right,
        keysyms::KEY_ISO_Left_Tab => Key::Left,
        keysyms::KEY_Up => Key::Up,
        keysyms::KEY_Down => Key::Down,
        _ => {
            let text = text.filter(|text| !text.is_empty());
            Key::Text(text.filter(|text| !text.contains(char::is_control))?)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_edit_or_are_text() {
        let text = |text: &str| Some(text.to_string());
        let key = |symbol: u32, text, ctrl| meaning(Keysym::new(symbol), text, ctrl);
        assert_eq!(
            key(keysyms::KEY_a, text("a"), false),
            Some(Key::Text("a".into()))
        );
        assert_eq!(key(keysyms::KEY_a, None, true), None);
        assert_eq!(
            key(keysyms::KEY_BackSpace, text("\u{8}"), false),
            Some(Key::Back)
        );
        assert_eq!(key(keysyms::KEY_BackSpace, None, true), Some(Key::BackWord));
        assert_eq!(key(keysyms::KEY_Delete, text("\u{7f}"), false), None);
        assert_eq!(key(keysyms::KEY_Shift_L, text(""), false), None);
    }

    #[test]
    fn a_held_key_repeats_until_it_is_let_go() {
        let ms = Duration::from_millis;
        let mut keys = Keys::default();
        keys.set_repeat(50, 300);
        keys.held = Some(Held {
            code: 30,
            key: Key::Back,
            next: ms(300),
        });
        assert_eq!(keys.again(ms(299)), None);
        assert_eq!(keys.again(ms(301)), Some(Key::Back));
        assert_eq!(keys.deadline(), Some(ms(321)));
        keys.release(31);
        assert!(keys.deadline().is_some());
        keys.release(30);
        assert_eq!(keys.again(ms(400)), None);
    }
}
