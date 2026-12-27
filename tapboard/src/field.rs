//! The text field that is typed into, as far as its app tells. No Wayland in here, so it can be
//! tested on its own.

use crate::words::{is_apostrophe, Words};

/// Punctuation marks that follow a word without a space.
const CLOSING: &str = ".,?!:;)";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Field {
    /// There is one.
    pub is_active: bool,
    /// What is in it is not for words, such as passwords and numbers.
    pub is_private: bool,
    /// The text around the cursor, if the app tells.
    pub text: Option<Text>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Text {
    pub text: String,
    /// In bytes.
    pub cursor: usize,
    /// Where the selection began. The same if there is none.
    pub anchor: usize,
}

/// A change to the text at the cursor.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    /// How many bytes before the cursor go away.
    pub delete: usize,
    pub insert: String,
}

impl Field {
    /// Whether words can be suggested for it.
    pub fn takes_words(&self) -> bool {
        self.is_active && !self.is_private && self.text.is_some()
    }

    /// The text on both sides of the cursor.
    fn around(&self) -> Option<(&str, &str)> {
        let text = self.text.as_ref().filter(|_| self.takes_words())?;
        if text.cursor != text.anchor {
            return None;
        }
        text.text.split_at_checked(text.cursor)
    }

    /// The word that is being typed, up to the cursor at its end.
    pub fn word(&self) -> Option<&str> {
        let (before, after) = self.around()?;
        let in_word = |c: char| c.is_alphabetic() || is_apostrophe(c);
        let word = before.trim_end_matches(in_word);
        let start = before[word.len()..].trim_start_matches(is_apostrophe);
        // Names of files and the like are not words.
        let is_part = |c: char| c.is_numeric() || "_@/\\.".contains(c);
        let is_name = word.ends_with(is_part);
        let goes_on = after.starts_with(|c: char| c.is_alphanumeric());
        (!start.is_empty() && !is_name && !goes_on).then_some(start)
    }

    /// What puts this word in place of the end of the typed one, from this byte on. A space goes
    /// after it, if there is none.
    pub fn put(&self, word: &str, start: usize) -> Option<Edit> {
        let (_, after) = self.around()?;
        let typed = self.word()?.get(start..)?;
        // The less that is taken away, the better.
        let same = typed.char_indices().zip(word.chars());
        let same = same.take_while(|((_, a), b)| a == b);
        let kept: usize = same.map(|((_, a), _)| a.len_utf8()).sum();
        let space = if after.starts_with(char::is_whitespace) {
            ""
        } else {
            " "
        };
        Some(Edit {
            delete: typed.len() - kept,
            insert: format!("{}{space}", &word[kept..]),
        })
    }
}

/// Suggestions for what is being typed.
#[derive(Debug, Default)]
pub struct Suggestions {
    pub words: Vec<String>,
    /// Where in the typed word they begin.
    start: usize,
    /// What is before the cursor since a suggestion was taken, if a space came with it.
    with_space: Option<String>,
}

impl Suggestions {
    /// The text changed. This can take another change, as a space that came with a suggestion is
    /// wrong before a comma.
    pub fn update(
        &mut self,
        field: &Field,
        words: Option<&Words>,
        space_before: &str,
        count: usize,
    ) -> Option<Edit> {
        let typed = field.word();
        let found = typed
            .zip(words)
            .map(|(typed, words)| words.suggest(typed, count));
        let found = found.unwrap_or_default();
        (self.words, self.start) = (found.words, found.start);

        let expected = self.with_space.as_ref()?;
        let before = field.around().map(|(before, _)| before);
        // The app may not have seen the suggestion yet.
        if before.is_some_and(|before| expected.starts_with(before)) {
            return None;
        }
        let mark = before.and_then(|before| before.strip_prefix(expected.as_str()));
        let mark = mark.filter(|mark| {
            let mut characters = mark.chars();
            let first = characters.next();
            let fits = |c| CLOSING.contains(c) && !space_before.contains(c);
            first.is_some_and(fits) && characters.next().is_none()
        });
        let edit = mark.map(|mark| Edit {
            delete: 1 + mark.len(),
            insert: mark.into(),
        });
        self.with_space = None;
        edit
    }

    /// Take one of them.
    pub fn take(&mut self, index: usize, field: &Field) -> Option<Edit> {
        let word = self.words.get(index)?;
        let edit = field.put(word, self.start)?;
        let (before, _) = field.around()?;
        let kept = &before[..before.len() - edit.delete];
        self.with_space = edit
            .insert
            .ends_with(' ')
            .then(|| format!("{kept}{}", edit.insert));
        self.words.clear();
        Some(edit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cursor is at the bar.
    fn field(text: &str) -> Field {
        let cursor = text.find('|').unwrap();
        Field {
            is_active: true,
            is_private: false,
            text: Some(Text {
                text: text.replace('|', ""),
                cursor,
                anchor: cursor,
            }),
        }
    }

    #[test]
    fn the_word_at_the_cursor_is_found() {
        let word = |text| field(text).word().map(String::from);
        assert_eq!(word("say hel|"), Some("hel".into()));
        assert_eq!(word("(don't| go"), Some("don't".into()));
        assert_eq!(word("'été|"), Some("été".into()));
        for none in [
            "|", "say |", "hel|lo", "file.tx|", "a_b|", "me@exa|", "x2go|", "'|",
        ] {
            assert_eq!(word(none), None, "{none}");
        }
        let mut private = field("hel|");
        private.is_private = true;
        assert_eq!(private.word(), None);
        let mut selected = field("say hel|");
        selected.text.as_mut().unwrap().anchor = 0;
        assert_eq!(selected.word(), None);
        // An app that counts wrong is no reason to crash.
        let mut wrong = field("é|");
        wrong.text.as_mut().unwrap().cursor = 1;
        wrong.text.as_mut().unwrap().anchor = 1;
        assert_eq!(wrong.word(), None);
    }

    fn put(text: &str, word: &str, start: usize) -> (usize, String) {
        let edit = field(text).put(word, start).unwrap();
        (edit.delete, edit.insert)
    }

    #[test]
    fn only_what_differs_is_replaced() {
        assert_eq!(put("say hel|", "hello", 0), (0, "lo ".into()));
        assert_eq!(put("say hel| there", "hello", 0), (0, "lo".into()));
        assert_eq!(put("fur|", "für", 0), (2, "ür ".into()));
        assert_eq!(put("éta|", "était", 0), (0, "it ".into()));
        assert_eq!(put("d'ami|", "amis", 2), (0, "s ".into()));
        assert_eq!(put("lon|", "London", 0), (3, "London ".into()));
    }

    #[test]
    fn the_space_after_a_suggestion_makes_way() {
        let words = Words("hello\n".into());
        let mut suggestions = Suggestions::default();
        let mut update = |text: &str, take: bool, space_before: &str| {
            let field = field(text);
            let edit = suggestions.update(&field, Some(&words), space_before, 3);
            if take {
                assert_eq!(suggestions.words, ["hello"]);
                suggestions.take(0, &field).unwrap();
                assert!(suggestions.words.is_empty());
            }
            edit
        };
        let comma = Some(Edit {
            delete: 2,
            insert: ",".into(),
        });
        assert_eq!(update("a hel|", true, ""), None);
        assert_eq!(update("a hel|", false, ""), None);
        assert_eq!(update("a hello |", false, ""), None);
        assert_eq!(update("a hello ,|", false, ""), comma);
        // Only once, and not for what people type themselves.
        assert_eq!(update("a hello ,|", false, ""), None);
        for (text, space_before) in [("a hello x|", ""), ("a hello !|", "!"), ("b|", "")] {
            update("a hel|", true, "");
            assert_eq!(update(text, false, space_before), None);
            assert_eq!(update("a hello ,|", false, ""), None);
        }
    }
}
