//! The letters and words of each language. Some are built in, and people can have files of their
//! own.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::Path,
};

use serde::Deserialize;

use super::words::Words;

macro_rules! built_in {
    ($($id:literal)*) => {
        /// The files of layouts, by the name that the settings have for the language.
        const LAYOUTS: &[(&str, &str)] =
            &[$(($id, include_str!(concat!("../../assets/layouts/", $id, ".toml")))),*];
        /// Apart from the layouts, so that a program that needs no words does not contain them.
        const WORDS: &[(&str, &str)] =
            &[$(($id, include_str!(concat!("../../assets/words/", $id, ".txt")))),*];
    };
}

built_in!("cs" "da" "de" "el" "en" "es" "fi" "fr" "it" "nb" "nl" "pl" "pt" "ru" "sv" "uk");

/// The one that the layout in the settings file is for if it names all of its keys.
pub const ENGLISH: &str = "en";

/// How many rows of letters there are.
pub const ROWS: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub struct Language {
    pub id: String,
    /// How it calls itself.
    pub name: String,
    /// Rows of keys, with a gap where they split.
    pub rows: [String; ROWS],
    /// What held keys offer before anything else.
    pub hold: BTreeMap<String, String>,
    /// Punctuation marks with a space before them.
    pub space_before: String,
    pub words: Option<Words>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct File {
    name: String,
    rows: [String; ROWS],
    #[serde(default)]
    hold: BTreeMap<String, String>,
    #[serde(default)]
    space_before: String,
    /// The language with the words. The one with the same name if there is nothing here.
    words: Option<String>,
}

/// The name in the settings and the title of each language there is, sorted by title.
pub fn all(folder: Option<&Path>) -> Vec<(String, String)> {
    let files = folder.and_then(|folder| fs::read_dir(folder).ok());
    let files = files.into_iter().flatten().flatten();
    let own = files.filter_map(|file| {
        let name = file.file_name().into_string().ok()?;
        Some(name.strip_suffix(".toml")?.to_string())
    });
    let built_in = LAYOUTS.iter().map(|(id, _)| id.to_string());
    let ids: BTreeSet<_> = own.chain(built_in).collect();
    // Those with mistakes cannot be used.
    let titles = ids.into_iter().filter_map(|id| {
        let title = keys(&id, folder).ok()?.name;
        Some((id, title))
    });
    let mut all: Vec<_> = titles.collect();
    all.sort_by_key(|(_, title)| title.to_lowercase());
    all
}

fn find(id: &str, among: &[(&'static str, &'static str)]) -> Option<Cow<'static, str>> {
    let found = among.iter().find(|(known, _)| *known == id);
    found.map(|(_, text)| Cow::Borrowed(*text))
}

/// A file of one's own for a language.
fn own(id: &str, ending: &str, folder: Option<&Path>) -> Result<Option<String>, String> {
    // It is also the name of a file, so it must not lead elsewhere.
    if id.is_empty() || id.contains(['/', '.']) {
        return Err(format!("{id:?} is not the name of a layout"));
    }
    let Some(path) = folder.map(|folder| folder.join(format!("{id}.{ending}"))) else {
        return Ok(None);
    };
    match fs::read_to_string(&path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("{}: {err}", path.display())),
    }
}

fn keys(id: &str, folder: Option<&Path>) -> Result<File, String> {
    let own = own(id, "toml", folder)?.map(Cow::Owned);
    let text = own.or_else(|| find(id, LAYOUTS));
    let text = text.ok_or_else(|| format!("there is no layout called {id:?}"))?;
    toml::from_str(&text).map_err(|err| format!("layout {id:?}: {}", err.to_string().trim_end()))
}

/// Find a language. Files in this folder go before those that are built in.
pub fn load(id: &str, folder: Option<&Path>) -> Result<Language, String> {
    let file = keys(id, folder)?;
    let own = own(id, "txt", folder)?.map(Cow::Owned);
    let words = own.or_else(|| find(file.words.as_deref().unwrap_or(id), WORDS));
    Ok(Language {
        id: id.into(),
        name: file.name,
        rows: file.rows,
        hold: file.hold,
        space_before: file.space_before,
        words: words.map(Words),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_can_have_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| fs::write(dir.path().join(name), text).unwrap();
        let folder = Some(dir.path());
        write(
            "dvorak.toml",
            "name = 'Dvorak'\nrows = ['p y', 'a o', 'q j']\nwords = 'en'",
        );
        let dvorak = load("dvorak", folder).unwrap();
        assert_eq!(
            (dvorak.name.as_str(), dvorak.rows[1].as_str()),
            ("Dvorak", "a o")
        );
        assert_eq!(dvorak.words, load("en", folder).unwrap().words);
        write("dvorak.txt", "word\n");
        assert_eq!(
            load("dvorak", folder).unwrap().words,
            Some(Words("word\n".into()))
        );

        write("bad.toml", "name = 'Bad'\nrows = ['a']");
        for wrong in ["bad", "nothing", "../en", ""] {
            assert!(load(wrong, folder).is_err(), "{wrong}");
        }
        let all = all(folder);
        let titles: Vec<_> = all.iter().map(|(_, title)| title.as_str()).collect();
        assert_eq!(titles[..3], ["Dansk", "Deutsch", "Dvorak"]);
        assert_eq!(all.len(), LAYOUTS.len() + 1);
    }

    #[test]
    fn the_lists_are_tidy() {
        for (id, _) in LAYOUTS {
            let words = load(id, None).unwrap().words.unwrap().0;
            assert!(words.lines().count() > 10_000, "{id}");
            let is_word = |word: &str| {
                let mut characters = word.chars();
                !word.is_empty() && characters.all(|c| c.is_alphabetic() || c == '\'')
            };
            assert!(words.lines().all(is_word), "{id}");
        }
    }
}
