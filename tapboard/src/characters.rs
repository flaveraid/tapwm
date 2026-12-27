//! How to type characters: those on a US keyboard, and others that get a place next to them.

use std::{collections::HashMap, fmt::Write};

use crate::layout::{Modifier, CHARACTERS};

/// A complete US keymap, from `xkbcli compile-keymap --layout us`.
const US: &str = include_str!("../assets/us.xkb");
/// What the modifier maps begin with there, which come after the keys.
const AFTER_KEYS: &str = "\tmodifier_map ";
/// Keymaps count from 8, like X11 did.
const FIRST_CODE: u32 = 8;

/// F13 to F24, which no layout has.
const SPARE: std::ops::RangeInclusive<u32> = 183..=194;
/// AltGr. Its bit in the modifier mask is that of Mod5.
const THIRD_LEVEL: u32 = 1 << 7;
/// What to hold for each of the characters on a key.
const LEVELS: [u32; 4] = [
    0,
    Modifier::Shift.mask(),
    THIRD_LEVEL,
    THIRD_LEVEL | Modifier::Shift.mask(),
];

/// A key, and what has to be held along with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stroke {
    pub code: u32,
    pub modifiers: u32,
}

/// All that can be typed.
#[derive(Debug, Clone, PartialEq)]
pub struct Characters {
    strokes: HashMap<char, Stroke>,
    /// Up to four of them on each key.
    keys: Vec<(u32, Vec<char>)>,
}

impl Characters {
    /// Those of a US keyboard and these. They go where other layouts have such characters too:
    /// on the same keys, together with AltGr. Those for which there is no room any more cannot
    /// be typed.
    pub fn new(more: impl IntoIterator<Item = char>) -> Self {
        let mut strokes = HashMap::new();
        let mut keys = Vec::new();
        for (code, plain, shifted) in CHARACTERS {
            for (character, modifiers) in [plain, shifted].into_iter().zip(LEVELS) {
                strokes.insert(character, Stroke { code, modifiers });
            }
            keys.push((code, vec![plain, shifted]));
        }
        keys.extend(SPARE.map(|code| (code, Vec::new())));

        let mut more = more.into_iter();
        for (code, characters) in &mut keys {
            while characters.len() < LEVELS.len() {
                let Some(character) = more.find(|c| !strokes.contains_key(c)) else {
                    break;
                };
                let stroke = Stroke {
                    code: *code,
                    modifiers: LEVELS[characters.len()],
                };
                strokes.insert(character, stroke);
                characters.push(character);
            }
        }
        Self { strokes, keys }
    }

    pub fn stroke(&self, character: char) -> Option<Stroke> {
        self.strokes.get(&character).copied()
    }

    /// For the compositor.
    pub fn keymap(&self) -> String {
        keymap(&self.keys)
    }
}

/// The US keymap with these characters on these keys.
fn keymap(keys: &[(u32, Vec<char>)]) -> String {
    let mut lines = String::new();
    let mut replaced = Vec::new();
    for (code, characters) in keys.iter().filter(|(_, c)| !c.is_empty()) {
        let name = key_name(code + FIRST_CODE);
        let symbols: Vec<_> = characters
            .iter()
            .map(|character| format!("U{:04X}", u32::from(*character)))
            .collect();
        let symbols = symbols.join(", ");
        writeln!(
            lines,
            "\tkey {name} {{ type= \"FOUR_LEVEL\", [ {symbols} ] }};"
        )
        .expect("text can always grow");
        replaced.push(format!("\tkey {name} "));
    }
    let kept = US
        .lines()
        .filter(|line| !replaced.iter().any(|start| line.starts_with(start)));
    let mut text = String::with_capacity(US.len() + lines.len());
    for line in kept {
        if line.starts_with(AFTER_KEYS) {
            text.push_str(&std::mem::take(&mut lines));
        }
        text.push_str(line);
        text.push('\n');
    }
    text
}

/// What the keymap calls a key, such as `<AD01>`.
fn key_name(code: u32) -> &'static str {
    let end = format!("= {code};");
    US.lines()
        .find(|line| line.starts_with("\t<") && line.ends_with(&end))
        .and_then(|line| line.split_whitespace().next())
        .expect("the built-in keymap has all these keys")
}

/// The capital letter, if there is one.
pub fn capital(character: char) -> char {
    let mut capital = character.to_uppercase();
    match (capital.next(), capital.next()) {
        (Some(capital), None) => capital,
        _ => character,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use xkbcommon::xkb;

    fn typed(characters: &Characters, stroke: Stroke) -> String {
        let context = xkb::Context::new(xkb::CONTEXT_NO_DEFAULT_INCLUDES);
        let keymap = xkb::Keymap::new_from_string(
            &context,
            characters.keymap(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        );
        let mut state = xkb::State::new(&keymap.unwrap());
        state.update_mask(stroke.modifiers, 0, 0, 0, 0, 0);
        state.key_get_utf8((stroke.code + FIRST_CODE).into())
    }

    #[test]
    fn everything_types_what_it_says() {
        let characters = Config::default().layouts.remove(0).characters;
        assert!(characters.strokes.len() > CHARACTERS.len() * 2 + 50);
        for (character, stroke) in &characters.strokes {
            assert_eq!(typed(&characters, *stroke), character.to_string());
        }
        // The other keys are still there.
        let enter = Stroke {
            code: 28,
            modifiers: 0,
        };
        assert_eq!(typed(&characters, enter), "\r");
    }

    #[test]
    fn there_is_only_so_much_room() {
        let many: Vec<char> = ('а'..='я').chain('一'..='龥').collect();
        let characters = Characters::new(many.iter().copied());
        let have = |c: &&char| characters.stroke(**c).is_some();
        let room = CHARACTERS.len() * 2 + SPARE.count() * LEVELS.len();
        assert_eq!(many.iter().filter(have).count(), room);
        assert!(many[..room].iter().all(|c| have(&c)));
        let last = characters.stroke(many[room - 1]).unwrap();
        assert_eq!(typed(&characters, last), many[room - 1].to_string());
    }

    #[test]
    fn some_letters_have_no_capital() {
        assert_eq!(['é', 'ß', '€', 'ÿ'].map(capital), ['É', 'ß', '€', 'Ÿ']);
    }
}
