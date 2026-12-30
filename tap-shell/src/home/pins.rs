//! App IDs pinned to Home, and the file that remembers them.

use std::{io::ErrorKind, path::PathBuf, rc::Rc};

use serde::{Deserialize, Serialize};

use crate::launch;

/// The pinned app IDs shared by all screens.
#[derive(Debug, Default)]
pub struct Pins {
    path: Option<PathBuf>,
    pub all: Rc<Vec<String>>,
}

#[derive(Default, Serialize, Deserialize)]
struct Contents {
    #[serde(default)]
    pin: Vec<StoredPin>,
}

/// Keeps compatibility with older `pinned.toml` files that had pairs, groups, or categories.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum StoredPin {
    App { app: String },
    Other(toml::Value),
}

impl Pins {
    pub fn load(path: Option<PathBuf>) -> Self {
        let text = path.as_ref().map(std::fs::read_to_string);
        let text = text.and_then(Result::ok).unwrap_or_default();
        let contents: Contents = toml::from_str(&text).unwrap_or_else(|err| {
            eprintln!("tap-shell: cannot read what is pinned: {err}");
            // The next change would write over it.
            if let Some(path) = &path {
                let _ = std::fs::rename(path, path.with_extension("toml.broken"));
            }
            Contents::default()
        });
        let all = contents
            .pin
            .into_iter()
            .filter_map(|pin| match pin {
                StoredPin::App { app } => Some(app),
                StoredPin::Other(_) => None,
            })
            .collect();
        Self {
            path,
            all: Rc::new(all),
        }
    }

    pub fn set(&mut self, pins: Vec<String>) {
        if *self.all == pins {
            return;
        }
        self.all = Rc::new(pins);
        if let Err(err) = self.save() {
            eprintln!("tap-shell: cannot remember what is pinned: {err}");
        }
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let pin = self
            .all
            .iter()
            .cloned()
            .map(|app| StoredPin::App { app })
            .collect();
        let text = toml::to_string(&Contents { pin });
        let text = text.map_err(|err| std::io::Error::new(ErrorKind::InvalidData, err))?;
        launch::write_whole(path, &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new/pinned.toml");
        let mut pins = Pins::load(Some(path.clone()));
        assert!(pins.all.is_empty());
        let all = vec!["a".into(), "b \"c\"".into()];
        pins.set(all.clone());
        assert_eq!(*Pins::load(Some(path.clone())).all, all);

        // Older pair/group/category entries are ignored without breaking the file.
        let legacy = "[[pin]]\napp = 'keep'\n\n[[pin]]\npair = ['x', 'y']\n";
        std::fs::write(&path, legacy).unwrap();
        assert_eq!(*Pins::load(Some(path.clone())).all, ["keep"]);

        // Nobody loses a file for a syntax mistake in it.
        std::fs::write(&path, "[[pin]]\napp = [").unwrap();
        assert!(Pins::load(Some(path.clone())).all.is_empty());
        assert!(path.with_extension("toml.broken").exists());
        Pins::load(None).set(all);
    }
}
