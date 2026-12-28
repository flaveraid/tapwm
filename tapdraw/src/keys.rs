//! Keyboard shortcuts as text, such as `Ctrl+Shift+V`.

use std::{fmt, str::FromStr};

use xkbcommon::xkb::{self, Keysym};

/// Keys that are called something else than in the names of X11, as people know them.
const NAMES: [(&str, Keysym); 18] = [
    ("Esc", Keysym::Escape),
    ("Enter", Keysym::Return),
    ("Space", Keysym::space),
    ("Backspace", Keysym::BackSpace),
    ("Page Up", Keysym::Page_Up),
    ("Page Down", Keysym::Page_Down),
    ("Print Screen", Keysym::Print),
    ("Scroll Lock", Keysym::Scroll_Lock),
    ("Num Lock", Keysym::Num_Lock),
    ("Caps Lock", Keysym::Caps_Lock),
    ("Play", Keysym::XF86_AudioPlay),
    ("Next track", Keysym::XF86_AudioNext),
    ("Previous track", Keysym::XF86_AudioPrev),
    ("Mute", Keysym::XF86_AudioMute),
    ("Volume up", Keysym::XF86_AudioRaiseVolume),
    ("Volume down", Keysym::XF86_AudioLowerVolume),
    ("Power", Keysym::XF86_PowerOff),
    ("AltGr", Keysym::ISO_Level3_Shift),
];

/// A key that is held along with another one. This is also the order to write them in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Super,
}

impl Modifier {
    pub const ALL: [Self; 4] = [Self::Ctrl, Self::Alt, Self::Shift, Self::Super];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl",
            Self::Alt => "Alt",
            Self::Shift => "Shift",
            Self::Super => "Super",
        }
    }

    /// The key for it on the left of a keyboard.
    pub fn key(self) -> Keysym {
        match self {
            Self::Ctrl => Keysym::Control_L,
            Self::Alt => Keysym::Alt_L,
            Self::Shift => Keysym::Shift_L,
            Self::Super => Keysym::Super_L,
        }
    }

    fn called(name: &str) -> Option<Self> {
        let name = name.to_lowercase();
        Some(match name.as_str() {
            "ctrl" | "control" => Self::Ctrl,
            "alt" => Self::Alt,
            "shift" => Self::Shift,
            "super" | "meta" | "win" => Self::Super,
            _ => return None,
        })
    }
}

/// A key, with those to hold along with it. There may be none of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keys {
    held: [bool; Modifier::ALL.len()],
    pub key: Keysym,
}

impl Keys {
    pub fn new(key: Keysym) -> Self {
        Self {
            held: [false; Modifier::ALL.len()],
            key,
        }
    }

    pub fn holds(&self, modifier: Modifier) -> bool {
        self.held[modifier as usize]
    }

    /// Those to hold.
    pub fn modifiers(&self) -> impl Iterator<Item = Modifier> + '_ {
        let all = Modifier::ALL.into_iter();
        all.filter(|modifier| self.holds(*modifier))
    }

    /// Hold this one, or do not.
    pub fn hold(&mut self, modifier: Modifier, held: bool) {
        self.held[modifier as usize] = held;
    }
}

impl fmt::Display for Keys {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for modifier in self.modifiers() {
            write!(f, "{}+", modifier.name())?;
        }
        f.write_str(&key_name(self.key))
    }
}

/// What a key is called. A letter is a capital one, as on a keyboard.
fn key_name(key: Keysym) -> String {
    let modifier = Modifier::ALL.into_iter().find(|m| m.key() == key);
    let known = NAMES.iter().find(|(_, known)| *known == key);
    if let Some(name) = modifier
        .map(Modifier::name)
        .or(known.map(|(name, _)| *name))
    {
        return name.into();
    }
    match key.key_char().filter(|letter| !letter.is_control()) {
        Some(letter) => match_case(letter, char::to_uppercase),
        None => xkb::keysym_get_name(key),
    }
}

/// The letter in the other case, if that is a single letter as well.
fn match_case<I: Iterator<Item = char>>(letter: char, change: impl Fn(char) -> I) -> String {
    let mut changed = change(letter);
    let first = changed.next().unwrap_or(letter);
    match changed.next() {
        Some(_) => letter.into(),
        None => first.into(),
    }
}

fn key_called(name: &str) -> Option<Keysym> {
    let mut letters = name.chars();
    if let (Some(letter), None) = (letters.next(), letters.next()) {
        let small = match_case(letter, char::to_lowercase).chars().next()?;
        let key = xkb::utf32_to_keysym(small.into());
        return Some(key).filter(|key| *key != Keysym::NoSymbol && !letter.is_control());
    }
    if let Some(modifier) = Modifier::called(name) {
        return Some(modifier.key());
    }
    let plain = |name: &str| name.replace(' ', "").to_lowercase();
    let known = NAMES
        .iter()
        .find(|(known, _)| plain(known) == plain(name))
        .map(|(_, key)| *key);
    known.or_else(|| {
        // A name with a zero in it is not one, and the library cannot take it.
        let name = Some(name).filter(|name| !name.contains('\0'))?;
        let key = xkb::keysym_from_name(name, xkb::KEYSYM_CASE_INSENSITIVE);
        Some(key).filter(|key| *key != Keysym::NoSymbol)
    })
}

impl FromStr for Keys {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let text = text.trim();
        // The plus sign is a key as well.
        let (held, name) = match text.strip_suffix("++") {
            Some(held) => (held, "+"),
            None if text == "+" => ("", text),
            None => text.rsplit_once('+').unwrap_or(("", text)),
        };
        let mut keys = Self::new(key_called(name.trim()).ok_or_else(|| {
            format!("{text:?} is not a shortcut, as there is no key called {name:?}")
        })?);
        for name in held.split('+').filter(|_| !held.is_empty()) {
            let modifier = Modifier::called(name.trim()).ok_or_else(|| {
                format!(
                    "{text:?} is not a shortcut, as only Ctrl, Alt, Shift and Super can come \
                     before another key"
                )
            })?;
            keys.hold(modifier, true);
        }
        Ok(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_are_read_and_written() {
        let cases = [
            ("Ctrl+C", "Ctrl+C"),
            ("shift + control + v", "Ctrl+Shift+V"),
            ("Super+Tab", "Super+Tab"),
            ("Alt+Left", "Alt+Left"),
            ("F5", "F5"),
            ("f12", "F12"),
            ("Escape", "Esc"),
            ("esc", "Esc"),
            ("Return", "Enter"),
            ("x", "X"),
            ("7", "7"),
            ("PageUp", "Page Up"),
            ("page down", "Page Down"),
            ("+", "+"),
            ("Ctrl++", "Ctrl++"),
            ("Ctrl+-", "Ctrl+-"),
            ("Ctrl+ß", "Ctrl+ß"),
            ("Ctrl+Ö", "Ctrl+Ö"),
            ("Alt+Ц", "Alt+Ц"),
            ("super", "Super"),
            ("Ctrl+Alt", "Ctrl+Alt"),
            ("XF86AudioPlay", "Play"),
            ("XF86Calculator", "XF86Calculator"),
            ("Delete", "Delete"),
        ];
        for (text, wanted) in cases {
            let keys: Keys = text.parse().unwrap();
            assert_eq!(keys.to_string(), wanted, "{text}");
            assert_eq!(wanted.parse(), Ok(keys), "{text}");
        }
    }

    #[test]
    fn a_letter_is_the_same_key_in_both_cases() {
        let keys: Keys = "Ctrl+C".parse().unwrap();
        assert_eq!(keys.key, Keysym::c);
        assert!(keys.holds(Modifier::Ctrl) && !keys.holds(Modifier::Shift));
        assert_eq!("ctrl+c".parse(), Ok(keys));
    }

    #[test]
    fn mistakes_are_explained() {
        for (text, wanted) in [
            ("", "no key called"),
            ("Ctrl+", "no key called"),
            ("Ctrl+Copy that", "no key called \"Copy that\""),
            ("A+B", "only Ctrl"),
            ("Ctrl+a\0b", "no key called"),
        ] {
            let problem = text.parse::<Keys>().unwrap_err();
            assert!(problem.contains(wanted), "{text}: {problem}");
        }
    }
}
