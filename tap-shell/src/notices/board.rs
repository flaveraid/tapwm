//! Keeps the notifications that nobody has dealt with yet.

use std::{rc::Rc, time::Duration};

use super::{Note, Urgency};
use crate::map::Window;

/// Older ones make room for new ones.
const MOST: usize = 50;

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub note: Rc<Note>,
    pub at: Duration,
    /// Nobody has been at a window of its app since.
    pub is_new: bool,
}

impl Entry {
    /// How long ago it came.
    pub fn age(&self, now: Duration) -> String {
        let minutes = now.saturating_sub(self.at).as_secs() / 60;
        match minutes {
            0 => "now".into(),
            1..60 => format!("{minutes} min"),
            60..1440 => format!("{} h", minutes / 60),
            _ => format!("{} d", minutes / 1440),
        }
    }
}

#[derive(Debug, Default)]
pub struct Board {
    /// The newest first.
    pub entries: Vec<Entry>,
    /// Do not disturb.
    pub is_quiet: bool,
    /// Apps send their notifications here.
    pub is_own: bool,
}

impl Board {
    /// Returns whether it may pop up, and the number of one that had to go for it.
    pub fn add(&mut self, note: impl Into<Rc<Note>>, now: Duration) -> (bool, Option<u32>) {
        let note = note.into();
        let shows = !self.is_quiet || note.urgency == Urgency::Critical;
        self.entries.retain(|entry| entry.note.id != note.id);
        let entry = Entry {
            note,
            at: now,
            is_new: true,
        };
        self.entries.insert(0, entry);
        let gone = (self.entries.len() > MOST).then(|| self.entries.pop());
        (shows, gone.flatten().map(|entry| entry.note.id))
    }

    pub fn get(&self, id: u32) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.note.id == id)
    }

    /// Returns whether it was there.
    pub fn remove(&mut self, id: u32) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.note.id != id);
        self.entries.len() < before
    }

    /// Someone is at this window. Returns whether that makes a difference.
    pub fn visited(&mut self, window: &Window) -> bool {
        let mut any = false;
        for entry in &mut self.entries {
            if entry.is_new && is_from(&entry.note, window) {
                entry.is_new = false;
                any = true;
            }
        }
        any
    }

    /// Whether there is something new from the app of a window.
    pub fn has_new(&self, window: &Window) -> bool {
        let mut new = self.entries.iter().filter(|entry| entry.is_new);
        new.any(|entry| is_from(&entry.note, window))
    }
}

pub fn is_from(note: &Note, window: &Window) -> bool {
    note.owner.has_window(&window.app_id, window.process)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notices::Owner;

    fn note(id: u32, app: &str) -> Note {
        Note {
            id,
            owner: Owner {
                id: app.into(),
                ..Owner::default()
            },
            ..Note::default()
        }
    }

    const START: Duration = Duration::ZERO;

    #[test]
    fn a_window_has_news_until_someone_is_there() {
        let mut board = Board::default();
        let window = |app: &str| Window {
            app_id: app.into(),
            ..Window::default()
        };
        assert_eq!(board.add(note(1, "chat"), START), (true, None));
        assert!(board.has_new(&window("org.example.Chat")));
        assert!(!board.has_new(&window("mail")));
        assert!(!board.visited(&window("mail")));
        assert!(board.visited(&window("chat")));
        assert!(!board.has_new(&window("chat")));
        // It is still there to read.
        assert_eq!(board.entries.len(), 1);
        board.add(note(1, "chat"), START);
        assert!(board.has_new(&window("chat")));
        assert_eq!(board.entries.len(), 1);
        assert!(board.remove(1) && !board.remove(1));
    }

    #[test]
    fn only_what_is_critical_disturbs() {
        let mut board = Board {
            is_quiet: true,
            ..Board::default()
        };
        assert!(!board.add(note(1, "chat"), START).0);
        let urgent = Note {
            urgency: Urgency::Critical,
            ..note(2, "battery")
        };
        assert!(board.add(urgent, START).0);
        assert_eq!(board.entries[0].note.id, 2);
    }

    #[test]
    fn old_ones_go() {
        let mut board = Board::default();
        for id in 1..=MOST as u32 {
            assert_eq!(board.add(note(id, "chat"), START).1, None);
        }
        assert_eq!(board.add(note(99, "chat"), START).1, Some(1));
        let age = |minutes: u64| board.entries[0].age(Duration::from_secs(60 * minutes));
        assert_eq!([0, 5, 130, 3000].map(age), ["now", "5 min", "2 h", "2 d"]);
    }
}
