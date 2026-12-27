//! Which tray icons are on the bar, and the file that remembers it.

use std::path::PathBuf;

use super::{Item, Status};
use crate::launch;

/// The names of apps, in the order in which they were pinned.
#[derive(Debug, Default)]
pub struct Pins {
    path: Option<PathBuf>,
    names: Vec<String>,
}

impl Pins {
    pub fn load(path: Option<PathBuf>) -> Self {
        let text = path.as_ref().map(std::fs::read_to_string);
        let text = text.and_then(Result::ok).unwrap_or_default();
        let names = text.lines().filter(|line| !line.is_empty());
        Self {
            names: names.map(Into::into).collect(),
            path,
        }
    }

    pub fn has(&self, item: &Item) -> bool {
        self.names.iter().any(|name| name == item.owner.name())
    }

    /// Pin an icon, or unpin it.
    pub fn flip(&mut self, item: &Item) {
        let name = item.owner.name();
        if self.has(item) {
            self.names.retain(|known| known != name);
        } else if !name.is_empty() {
            self.names.push(name.into());
        }
        let Some(path) = &self.path else { return };
        let text: String = self.names.iter().map(|name| format!("{name}\n")).collect();
        if let Err(err) = launch::write_whole(path, &text) {
            eprintln!("tap-shell: cannot remember the tray icons on the bar: {err}");
        }
    }

    /// The icons for the bar. Apps that hide theirs, or do not run, keep their place for later.
    pub fn shown(&self, items: &[Item]) -> Vec<Item> {
        let shown = |item: &&Item| item.status != Status::Passive;
        let own = |name| {
            let is_own = move |item: &&Item| item.owner.name() == name;
            items.iter().filter(shown).filter(is_own)
        };
        self.names.iter().flat_map(own).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray::Owner;

    fn item(id: &str, program: &str) -> Item {
        Item {
            key: id.into(),
            owner: Owner {
                id: id.into(),
                program: Some(program.into()),
                ..Owner::default()
            },
            ..Item::default()
        }
    }

    #[test]
    fn pins_stay_in_order_and_for_the_next_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = Some(dir.path().join("state/tray"));
        let (steam, mut chat) = (
            item("steam", "steam"),
            item("chrome_status_icon_1", "signal"),
        );
        let mut pins = Pins::load(path.clone());
        pins.flip(&chat);
        pins.flip(&steam);
        // The number of such an icon is another one each time.
        chat.owner.id = "chrome_status_icon_2".into();
        let all = [steam.clone(), chat.clone()];
        let mut pins = Pins::load(path.clone());
        assert_eq!(pins.shown(&all), [chat.clone(), steam.clone()]);
        assert_eq!(pins.shown(&all[..1]), std::slice::from_ref(&steam));
        chat.status = Status::Passive;
        assert_eq!(pins.shown(std::slice::from_ref(&chat)), []);

        pins.flip(&chat);
        assert!(!Pins::load(path.clone()).has(&chat) && Pins::load(path).has(&steam));
    }
}
