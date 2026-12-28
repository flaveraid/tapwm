//! Finds words that a few typed letters can become.

use std::borrow::Cow;

/// Typed words that are shorter than this are taken as they are, because nearly every short word is
/// one mistake away.
const LONG_ENOUGH: usize = 3;
/// How much further back in the list a word moves for not being quite what was typed, as the
/// logarithm of its place.
const OTHER_ACCENTS: f64 = 1.0;
const MISTAKE: f64 = 4.5;
/// How much further to the front it moves if no letter is missing at its end.
const COMPLETE: f64 = 1.0;
/// People rarely get the first letter wrong.
const FIRST_LETTER: f64 = 2.0;
/// But they often write a double letter once, or the other way around.
const DOUBLE: f64 = -1.5;

/// The words of a language, one in each line, with the most common ones first.
#[derive(Debug, Clone, PartialEq)]
pub struct Words(pub Cow<'static, str>);

/// Words that can take the place of the typed one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Found {
    /// Where in the typed word they begin, in bytes. The rest stays, such as the "l'" in "l'ami".
    pub start: usize,
    /// The best one first.
    pub words: Vec<String>,
}

/// Belongs to a word if there are letters around it.
pub fn is_apostrophe(character: char) -> bool {
    matches!(character, '\'' | '’')
}

impl Words {
    /// At most `count` words that begin like this one, also if it lacks accents or has a mistake.
    pub fn suggest(&self, typed: &str, count: usize) -> Found {
        let mut ends = typed.char_indices().map(|(at, c)| (c, at + c.len_utf8()));
        let after = ends.rfind(|(c, _)| is_apostrophe(*c)).map(|(_, end)| end);
        let ways = match after {
            Some(after) => &[(0, false), (after, true), (0, true)][..],
            None => &[(0, true)],
        };
        for &(start, mistakes) in ways {
            let (is_word, words) = self.search(&typed[start..], count, mistakes);
            if is_word || !words.is_empty() {
                return Found { start, words };
            }
        }
        Found::default()
    }

    /// Also returns whether what was typed is a word already.
    fn search(&self, typed: &str, count: usize, mistakes: bool) -> (bool, Vec<String>) {
        // A word can be typed without its apostrophe, but not with one that it does not have.
        let has_apostrophe = typed.contains(is_apostrophe);
        let wanted: Vec<char> = plain_letters(typed, true).collect();
        if wanted.is_empty() {
            return (false, Vec::new());
        }
        let lower = typed.to_lowercase();
        let mut is_word = false;
        // The best ones so far, and how far back they are.
        let mut best: Vec<(f64, bool, &str)> = Vec::new();
        let mut letters = Vec::new();
        let mistakes = mistakes && wanted.len() >= LONG_ENOUGH;
        for (place, word) in self.0.lines().enumerate() {
            // The first two letters rule out most words, before the others are looked at.
            let mut rest = plain_letters(word, has_apostrophe);
            letters.clear();
            letters.extend(rest.by_ref().take(2));
            if !can_match(&wanted, &letters, mistakes) {
                continue;
            }
            letters.extend(rest);
            let Some((mistake, left)) = compare(&wanted, &letters) else {
                continue;
            };
            let is_mistake = mistake > 0.0;
            if is_mistake && !mistakes {
                continue;
            }
            let mut score = (place as f64 + 10.0).ln() + mistake;
            if left == 0 {
                score -= COMPLETE;
                is_word |= !is_mistake;
                if like(typed, word) == typed {
                    // There is nothing to change.
                    continue;
                }
            }
            if !is_mistake && !begins_with(word, &lower) {
                score += OTHER_ACCENTS;
            }
            let index = best.partition_point(|(other, ..)| *other <= score);
            best.insert(index, (score, is_mistake, word));
            // One more, as two of them can turn out the same.
            best.truncate(count + 1);
        }
        let mut words: Vec<String> = Vec::new();
        for (_, is_mistake, word) in best {
            let word = like(typed, word);
            if !(is_word && is_mistake) && !words.contains(&word) {
                words.push(word);
            }
        }
        words.truncate(count);
        (is_word, words)
    }
}

/// Whether `compare` can find anything for a word with these letters at its start. Without a
/// mistake, the first ones are the same. With one, the first or second letter of the word is still
/// one of the first two that were typed.
fn can_match(typed: &[char], start: &[char], mistakes: bool) -> bool {
    if mistakes {
        let typed = &typed[..typed.len().min(2)];
        start.iter().any(|letter| typed.contains(letter))
    } else {
        start.first() == typed.first()
    }
}

/// Whether a word has these small letters at its start.
fn begins_with(word: &str, lower: &str) -> bool {
    let mut letters = word.chars().flat_map(char::to_lowercase);
    lower.chars().all(|c| letters.next() == Some(c))
}

/// The word with the capital letters of the typed one.
fn like(typed: &str, word: &str) -> String {
    let mut letters = typed.chars().filter(|c| c.is_alphabetic());
    let first = letters.next().is_some_and(char::is_uppercase);
    let mut others = letters.peekable();
    if first && others.peek().is_some() && others.all(char::is_uppercase) {
        return word.chars().map(capital).collect();
    }
    let mut characters = word.chars();
    match characters.next() {
        Some(start) if first => std::iter::once(capital(start)).chain(characters).collect(),
        _ => word.into(),
    }
}

/// Compare what was typed with the start of a word. Returns how much worse it is for having a
/// mistake, up to one, and how many letters are left at the end of the word.
fn compare(typed: &[char], word: &[char]) -> Option<(f64, usize)> {
    let same = typed.iter().zip(word).take_while(|(a, b)| a == b).count();
    if same == typed.len() {
        return Some((0.0, word.len() - same));
    }
    let (typed_rest, word_rest) = (&typed[same..], &word[same..]);
    // Go on after the mistake, which takes this many letters in each of them.
    let left = |typed_skip: usize, word_skip: usize| {
        let (typed, word) = (typed_rest.get(typed_skip..)?, word_rest.get(word_skip..)?);
        let left = word.starts_with(typed).then(|| word.len() - typed.len())?;
        // If nothing comes after it, it could be any word.
        (left == 0 || !typed.is_empty()).then_some(left)
    };
    let is_swapped =
        matches!((typed_rest, word_rest), ([a, b, ..], [c, d, ..]) if a == d && b == c);
    let is_double = |letters: &[char]| same > 0 && letters.get(same) == letters.get(same - 1);
    let usual = MISTAKE + if same == 0 { FIRST_LETTER } else { 0.0 };
    let of_double = |letters| usual + if is_double(letters) { DOUBLE } else { 0.0 };
    let ways = [
        (of_double(word), left(0, 1)),
        (of_double(typed), left(1, 0)),
        (usual, left(1, 1)),
        (usual, left(2, 2).filter(|_| is_swapped)),
    ];
    let ways = ways
        .into_iter()
        .filter_map(|(cost, left)| Some((cost, left?)));
    ways.min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
}

/// The small letters of a word without accents, and perhaps without apostrophes.
fn plain_letters(word: &str, with_apostrophe: bool) -> impl Iterator<Item = char> + '_ {
    word.chars()
        .filter(move |c| with_apostrophe || !is_apostrophe(*c))
        .flat_map(char::to_lowercase)
        .flat_map(|c| {
            let (first, second) = without_accent(c);
            std::iter::once(first).chain(second)
        })
}

/// What people type for a small letter if they are in a hurry.
fn without_accent(letter: char) -> (char, Option<char>) {
    let plain = match letter {
        'a'..='z' => letter,
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'ì'..='ï' | 'ī' | 'į' | 'ı' => 'i',
        'ł' | 'ľ' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'š' | 'ş' | 'ș' => 's',
        'ť' | 'ţ' | 'ț' => 't',
        'ù'..='ü' | 'ū' | 'ů' | 'ű' | 'ų' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ž' | 'ż' => 'z',
        'æ' => return ('a', Some('e')),
        'œ' => return ('o', Some('e')),
        'ß' => return ('s', Some('s')),
        'ё' => 'е',
        'ґ' => 'г',
        'ά' => 'α',
        'έ' => 'ε',
        'ή' => 'η',
        'ί' | 'ϊ' | 'ΐ' => 'ι',
        'ό' => 'ο',
        'ύ' | 'ϋ' | 'ΰ' => 'υ',
        'ώ' => 'ω',
        // It is only written like this at the end.
        'ς' => 'σ',
        '’' => '\'',
        other => other,
    };
    (plain, None)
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
    use crate::keyboard::languages;

    fn words(language: &str) -> Words {
        languages::load(language, None).unwrap().words.unwrap()
    }

    fn found(words: &Words, typed: &str) -> Vec<String> {
        words.suggest(typed, 3).words
    }

    #[test]
    fn common_words_come_first() {
        let some = Words("the\nthat\nthis\nThomas\nthen\n".into());
        assert_eq!(found(&some, "th"), ["the", "that", "this"]);
        assert_eq!(found(&some, "tho")[0], "Thomas");
        // The word itself is there already.
        assert_eq!(found(&some, "the"), ["then"]);
        assert_eq!(found(&some, ""), Vec::<String>::new());
        assert_eq!(found(&some, "xyz"), Vec::<String>::new());
    }

    #[test]
    fn capitals_stay() {
        let some = Words("the\nthen\nLondon\n".into());
        assert_eq!(found(&some, "Th"), ["The", "Then"]);
        assert_eq!(found(&some, "TH"), ["THE", "THEN"]);
        assert_eq!(found(&some, "lon"), ["London"]);
        assert_eq!(found(&some, "london"), ["London"]);
        assert_eq!(found(&some, "London"), Vec::<String>::new());
    }

    #[test]
    fn accents_can_be_left_out() {
        let some = Words("schon\nfur\nfür\nschön\nStraße\ncœur\nl'ami\namis\n".into());
        assert_eq!(found(&some, "fü"), ["für", "fur"]);
        assert_eq!(found(&some, "schon"), ["schön"]);
        assert_eq!(found(&some, "strass"), ["Straße"]);
        assert_eq!(found(&some, "coe"), ["cœur"]);
        let dont = Words("don't\ndone\n".into());
        assert_eq!(found(&dont, "dont"), ["don't"]);
        // Only the part after it, if the whole is not known.
        let after = |typed, start, words: &[&str]| {
            let found = some.suggest(typed, 3);
            assert_eq!(
                (found.start, &found.words[..]),
                (
                    start,
                    &words.iter().map(|w| w.to_string()).collect::<Vec<_>>()[..]
                )
            );
        };
        after("l'am", 0, &["l'ami"]);
        after("d'ami", 2, &["amis", "l'ami"]);
        after("d’amis", "d’".len(), &[]);
        after("d’ami", "d’".len(), &["amis", "l'ami"]);
        after("d'", 0, &[]);
    }

    #[test]
    fn one_mistake_is_forgiven() {
        let some = Words("because\nreceive\nbeck\nthe\n".into());
        for typed in [
            "becuase", "becausse", "becase", "becayse", "necause", "becaus",
        ] {
            assert_eq!(found(&some, typed), ["because"], "{typed}");
        }
        assert_eq!(found(&some, "teh"), ["the"]);
        assert_eq!(found(&some, "bcuase"), Vec::<String>::new());
        let some = Words("held\nhelp\nhello\n".into());
        assert_eq!(found(&some, "helo")[0], "hello");
        // What is a word already has none, and short ones could be anything.
        assert_eq!(found(&some, "beck"), Vec::<String>::new());
        assert_eq!(found(&some, "bc"), Vec::<String>::new());
    }

    #[test]
    fn no_word_is_ruled_out_too_early() {
        let letters = ['a', 'b', 'c'];
        let mut all: Vec<Vec<char>> = vec![Vec::new()];
        for start in 0.. {
            let Some(word) = all.get(start).filter(|word| word.len() < 4).cloned() else {
                break;
            };
            all.extend(letters.map(|c| [&word[..], &[c]].concat()));
        }
        for typed in &all[1..] {
            for word in &all[1..] {
                let start = &word[..word.len().min(2)];
                if let Some((mistake, _)) = compare(typed, word) {
                    let mistakes = mistake > 0.0;
                    // Short words are only taken as they are.
                    if mistakes && typed.len() < LONG_ENOUGH {
                        continue;
                    }
                    assert!(can_match(typed, start, mistakes), "{typed:?} {word:?}");
                }
            }
        }
    }

    #[test]
    fn the_lists_have_what_people_write() {
        let english = words("en");
        assert!(found(&english, "keyb").contains(&"keyboard".into()));
        assert_eq!(found(&english, "i")[0], "I");
        assert_eq!(found(&english, "teh")[0], "the");
        assert_eq!(found(&english, "tomorow")[0], "tomorrow");
        assert!(found(&words("de"), "Hau").contains(&"Haus".into()));
        assert!(found(&words("fr"), "etr").contains(&"être".into()));
        assert!(found(&words("fr"), "c'es").contains(&"est".into()));
        assert!(found(&words("ru"), "прив").contains(&"привет".into()));
        assert!(found(&words("el"), "καλημ").contains(&"καλημέρα".into()));
    }
}
