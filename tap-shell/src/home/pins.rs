//! What is pinned to Home, and the file that remembers it.

use std::{io::ErrorKind, path::PathBuf, rc::Rc};

use serde::{Deserialize, Serialize};

use super::Category;
use crate::launch;

/// Apps are known by the names of their files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Pin {
    App(String),
    /// Two that open side by side.
    Pair([String; 2]),
    Group {
        name: String,
        apps: Vec<String>,
    },
    /// All apps of a kind, also those that are installed later.
    Category(Category),
}

/// Where something that is dragged was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    /// Not among the pins.
    Elsewhere,
    Pin(usize),
    /// In a group, with the place in there.
    Member(usize, usize),
}

/// What happens to it when the finger lets go. The numbers are places among the pins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop {
    /// It goes before this one.
    At(usize),
    /// Into a group.
    Into(usize),
    /// It becomes a group with this app.
    Group(usize),
    /// Both get a pair, and stay as they are.
    Pair(usize),
    Unpin,
}

/// Do that. `name` is for a new group.
pub fn dropped(pins: &[Pin], (pin, from): (&Pin, From), drop: Drop, name: &str) -> Vec<Pin> {
    let mut all: Vec<Option<Pin>> = pins.iter().cloned().map(Some).collect();
    let take = |all: &mut Vec<Option<Pin>>| match from {
        From::Elsewhere => {}
        From::Pin(index) => all[index] = None,
        From::Member(group, index) => {
            if let Some(Some(Pin::Group { apps, .. })) = all.get_mut(group) {
                apps.remove(index);
            }
        }
    };
    let app = |pin: &Option<Pin>| match pin {
        Some(Pin::App(app)) => Some(app.clone()),
        _ => None,
    };
    let own = app(&Some(pin.clone()));
    match drop {
        Drop::At(index) => {
            take(&mut all);
            // Nothing is there twice.
            all.iter_mut()
                .filter(|known| known.as_ref() == Some(pin))
                .for_each(|known| *known = None);
            all.insert(index.min(all.len()), Some(pin.clone()));
        }
        Drop::Into(index) => {
            take(&mut all);
            if let (Some(Some(Pin::Group { apps, .. })), Some(own)) = (all.get_mut(index), own) {
                if !apps.contains(&own) {
                    apps.push(own);
                }
            }
        }
        Drop::Group(index) => {
            if let (Some(other), Some(own)) = (all.get(index).and_then(app), own) {
                take(&mut all);
                all[index] = Some(Pin::Group {
                    name: name.into(),
                    apps: vec![other, own],
                });
            }
        }
        Drop::Pair(index) => {
            if let (Some(other), Some(own)) = (all.get(index).and_then(app), own) {
                all.insert(index + 1, Some(Pin::Pair([other, own])));
            }
        }
        Drop::Unpin => take(&mut all),
    }
    all.into_iter().flatten().filter_map(tidied).collect()
}

/// Put others in the place of a pin.
pub fn replaced(pins: &[Pin], index: usize, others: impl IntoIterator<Item = Pin>) -> Vec<Pin> {
    let mut all = pins.to_vec();
    if index < all.len() {
        all.splice(index..=index, others);
    }
    all.into_iter().filter_map(tidied).collect()
}

/// A group of one is only an app, and one of none is nothing.
fn tidied(pin: Pin) -> Option<Pin> {
    match pin {
        Pin::Group { mut apps, .. } if apps.len() < 2 => apps.pop().map(Pin::App),
        pin => Some(pin),
    }
}

/// The pins of all screens.
#[derive(Debug, Default)]
pub struct Pins {
    path: Option<PathBuf>,
    pub all: Rc<Vec<Pin>>,
}

#[derive(Default, Serialize, Deserialize)]
struct Contents {
    #[serde(default)]
    pin: Vec<Pin>,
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
        Self {
            path,
            all: Rc::new(contents.pin),
        }
    }

    pub fn set(&mut self, pins: Vec<Pin>) {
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
        let pin = self.all.to_vec();
        let text = toml::to_string(&Contents { pin });
        let text = text.map_err(|err| std::io::Error::new(ErrorKind::InvalidData, err))?;
        launch::write_whole(path, &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> Pin {
        Pin::App(name.into())
    }

    fn group(apps: &[&str]) -> Pin {
        Pin::Group {
            name: "G".into(),
            apps: apps.iter().map(ToString::to_string).collect(),
        }
    }

    fn pair(a: &str, b: &str) -> Pin {
        Pin::Pair([a.into(), b.into()])
    }

    #[test]
    fn dragging_moves_groups_and_pairs() {
        let pins = [app("a"), app("b"), app("c"), group(&["x", "y"])];
        let drop = |pin: Pin, from, to| dropped(&pins, (&pin, from), to, "G");
        let g = || group(&["x", "y"]);
        use super::Drop::{At, Group, Into, Pair, Unpin};
        for (pin, from, to, wanted) in [
            // To another place, or a new one.
            (
                app("a"),
                From::Pin(0),
                At(3),
                vec![app("b"), app("c"), app("a"), g()],
            ),
            (
                app("c"),
                From::Pin(2),
                At(0),
                vec![app("c"), app("a"), app("b"), g()],
            ),
            (app("a"), From::Pin(0), At(1), pins.to_vec()),
            (
                app("n"),
                From::Elsewhere,
                At(1),
                vec![app("a"), app("n"), app("b"), app("c"), g()],
            ),
            (
                app("b"),
                From::Elsewhere,
                At(4),
                vec![app("a"), app("c"), g(), app("b")],
            ),
            // Onto another app.
            (
                app("a"),
                From::Pin(0),
                Group(1),
                vec![group(&["b", "a"]), app("c"), g()],
            ),
            (
                app("n"),
                From::Elsewhere,
                Pair(0),
                [&[app("a"), pair("a", "n")], &pins[1..]].concat(),
            ),
            (
                app("b"),
                From::Pin(1),
                Pair(0),
                [&[app("a"), pair("a", "b")], &pins[1..]].concat(),
            ),
            // Into a group, which does not have it twice, and out of it.
            (
                app("c"),
                From::Pin(2),
                Into(3),
                vec![app("a"), app("b"), group(&["x", "y", "c"])],
            ),
            (app("x"), From::Elsewhere, Into(3), pins.to_vec()),
            (
                app("x"),
                From::Member(3, 0),
                At(0),
                [&[app("x")], &pins[..3], &[app("y")]].concat(),
            ),
            (app("b"), From::Pin(1), Unpin, vec![app("a"), app("c"), g()]),
        ] {
            assert_eq!(drop(pin.clone(), from, to), wanted, "{pin:?} {to:?}");
        }
        assert_eq!(replaced(&pins, 3, [app("x"), app("y")]).len(), 5);
        assert_eq!(replaced(&pins, 9, []), pins);
    }

    #[test]
    fn pins_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new/pinned.toml");
        let mut pins = Pins::load(Some(path.clone()));
        assert!(pins.all.is_empty());
        let all = vec![
            app("a"),
            pair("a", "b"),
            group(&["c \"d\"", "e"]),
            Pin::Category(Category::Games),
        ];
        pins.set(all.clone());
        assert_eq!(*Pins::load(Some(path.clone())).all, all);
        // Nobody loses a file for a mistake in it.
        std::fs::write(&path, "[[pin]]\nap = 'x'").unwrap();
        assert!(Pins::load(Some(path.clone())).all.is_empty());
        assert!(path.with_extension("toml.broken").exists());
        Pins::load(None).set(all);
    }
}
