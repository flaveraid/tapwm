//! What is in the menu of a window, and what fingers and the mouse do there.
//!
//! This knows nothing about Wayland. Lengths are in logical pixels, from the corner of the
//! menu.

use crate::tray::{Entry, Mark};

/// Movement before a finger scrolls.
const SLOP: f64 = 10.0;
/// Space above the first row and below the last one, and at the sides of the light behind one.
pub const PADDING: f64 = 8.0;
pub const LINE: f64 = 9.0;
/// The height of a row for fingers, and for the mouse.
const ROWS: (f64, f64) = (46.0, 34.0);

/// What a row does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Choose this entry of the tray icon's menu.
    Choose(i32),
    /// Show the entries below this one.
    Into(i32),
    Back,
    CloseWindow,
    /// Pin this window and the one beside it.
    PinPair,
    /// Put the tray icon on the bar, or take it away from there.
    PinTray,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Row {
    pub label: String,
    /// `None` for lines and for what cannot be chosen now.
    pub action: Option<Action>,
    pub mark: Mark,
    pub line: bool,
}

/// What the menu wants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Choose(i32),
    /// The app may have to fill this part of the menu first.
    Prepare(i32),
    CloseWindow,
    /// Pin this window and the one beside it.
    PinPair,
    PinTray,
    /// It shows something else now, perhaps with another size.
    Changed,
    Redraw,
}

#[derive(Debug, Clone, Copy)]
struct Finger {
    id: i32,
    y: f64,
    scroll: f64,
    moved: bool,
}

/// An open menu.
#[derive(Debug, Default)]
pub struct Sheet {
    entries: Vec<Entry>,
    /// The entries that were opened to get here.
    path: Vec<i32>,
    pub rows: Vec<Row>,
    mouse: bool,
    /// There is a window to close.
    has_window: bool,
    /// It shares its page with another one, and there is a Home to pin them to.
    has_pair: bool,
    /// Whether the tray icon is on the bar, if there is one.
    tray: Option<bool>,
    /// The most that fits on the screen.
    room: f64,
    pub scroll: f64,
    finger: Option<Finger>,
    /// The row with a light behind it.
    pub lit: Option<usize>,
}

impl Sheet {
    /// `mouse` makes it smaller. `room` is the height that it can have.
    pub fn new(entries: Vec<Entry>, has_window: bool, mouse: bool, room: f64) -> Self {
        let mut sheet = Self {
            has_window,
            mouse,
            room,
            ..Self::default()
        };
        sheet.set_entries(entries);
        sheet
    }

    pub fn offer_pair(&mut self) {
        self.has_pair = true;
        self.arrange();
    }

    /// `is_pinned` is whether the tray icon is on the bar already.
    pub fn offer_tray(&mut self, is_pinned: bool) {
        self.tray = Some(is_pinned);
        self.arrange();
    }

    /// The app has changed its menu.
    pub fn set_entries(&mut self, entries: Vec<Entry>) {
        self.entries = entries;
        self.arrange();
    }

    fn arrange(&mut self) {
        let mut entries = &self.entries;
        let mut title = String::new();
        let mut depth = 0;
        for id in &self.path {
            let Some(entry) = entries.iter().find(|entry| entry.id == *id) else {
                break;
            };
            (entries, title) = (&entry.entries, entry.label.clone());
            depth += 1;
        }
        let rows = entries.iter().map(|entry| Row {
            label: entry.label.clone(),
            action: match entry {
                Entry {
                    separator: true, ..
                }
                | Entry { enabled: false, .. } => None,
                Entry { submenu: true, .. } => Some(Action::Into(entry.id)),
                _ => Some(Action::Choose(entry.id)),
            },
            mark: entry.mark,
            line: entry.separator,
        });
        let line = Row {
            line: true,
            ..Row::default()
        };
        let mut all = Vec::new();
        if depth > 0 {
            all.push(Row {
                label: title,
                action: Some(Action::Back),
                ..Row::default()
            });
            all.push(line);
            all.extend(rows);
        } else {
            all.extend(rows);
            let own = [
                self.tray.map(|is_pinned| {
                    let label = if is_pinned {
                        "Unpin tray icon from bar"
                    } else {
                        "Pin tray icon to bar"
                    };
                    (label, Action::PinTray)
                }),
                (self.has_window && self.has_pair).then_some(("Pin pair to Home", Action::PinPair)),
                self.has_window
                    .then_some(("Close window", Action::CloseWindow)),
            ];
            let own = own.into_iter().flatten().map(|(label, action)| Row {
                label: label.into(),
                action: Some(action),
                ..Row::default()
            });
            let own: Vec<_> = own.collect();
            if !all.is_empty() && !own.is_empty() {
                all.push(line);
            }
            all.extend(own);
            if all.is_empty() {
                all.push(Row {
                    label: "Nothing here".into(),
                    ..Row::default()
                });
            }
        }
        // What was open can be gone.
        self.path.truncate(depth);
        self.rows = all;
        self.lit = None;
        self.finger = None;
        self.scroll_to(self.scroll);
    }

    pub fn row_height(&self) -> f64 {
        if self.mouse {
            ROWS.1
        } else {
            ROWS.0
        }
    }

    fn whole(&self) -> f64 {
        let height = |row: &Row| if row.line { LINE } else { self.row_height() };
        self.rows.iter().map(height).sum::<f64>() + 2.0 * PADDING
    }

    pub fn height(&self) -> f64 {
        self.whole().min(self.room).max(1.0)
    }

    /// The top and height of each row, as it is scrolled now.
    pub fn places(&self) -> Vec<(f64, f64)> {
        let mut y = PADDING - self.scroll;
        let place = |row: &Row| {
            let height = if row.line { LINE } else { self.row_height() };
            y += height;
            (y - height, height)
        };
        self.rows.iter().map(place).collect()
    }

    fn row_at(&self, y: f64) -> Option<usize> {
        if !(0.0..self.height()).contains(&y) {
            return None;
        }
        let places = self.places();
        let hit = places
            .iter()
            .position(|(top, h)| (*top..top + h).contains(&y))?;
        self.rows[hit].action.is_some().then_some(hit)
    }

    fn scroll_to(&mut self, to: f64) {
        self.scroll = to.clamp(0.0, (self.whole() - self.height()).max(0.0));
    }

    fn light(&mut self, row: Option<usize>) -> Option<Act> {
        (std::mem::replace(&mut self.lit, row) != row).then_some(Act::Redraw)
    }

    pub fn down(&mut self, id: i32, y: f64) -> Option<Act> {
        if self.finger.is_some() {
            return None;
        }
        self.finger = Some(Finger {
            id,
            y,
            scroll: self.scroll,
            moved: false,
        });
        self.light(self.row_at(y))
    }

    pub fn motion(&mut self, id: i32, y: f64) -> Option<Act> {
        let finger = self.finger.as_mut().filter(|finger| finger.id == id)?;
        finger.moved |= (y - finger.y).abs() > SLOP;
        if !finger.moved {
            return None;
        }
        let to = finger.scroll + finger.y - y;
        self.scroll_to(to);
        self.lit = None;
        Some(Act::Redraw)
    }

    pub fn up(&mut self, id: i32) -> Option<Act> {
        let finger = self.finger.filter(|finger| finger.id == id)?;
        self.finger = None;
        let lit = self.lit.filter(|_| !finger.moved);
        let Some(action) = lit.and_then(|lit| self.rows[lit].action.clone()) else {
            return self.light(None);
        };
        match action {
            Action::Choose(id) => return Some(Act::Choose(id)),
            Action::CloseWindow => return Some(Act::CloseWindow),
            Action::PinPair => return Some(Act::PinPair),
            Action::PinTray => return Some(Act::PinTray),
            Action::Into(id) => self.path.push(id),
            Action::Back => {
                self.path.pop();
            }
        }
        self.scroll = 0.0;
        let into = self.path.last().copied();
        let into = into.filter(|into| action == Action::Into(*into));
        self.arrange();
        Some(into.map_or(Act::Changed, Act::Prepare))
    }

    pub fn cancel(&mut self) -> Option<Act> {
        self.finger = None;
        self.light(None)
    }

    /// The mouse is here, or gone.
    pub fn point(&mut self, y: Option<f64>) -> Option<Act> {
        if self.finger.is_some() {
            return None;
        }
        self.light(y.and_then(|y| self.row_at(y)))
    }

    pub fn wheel(&mut self, way: f64) -> Option<Act> {
        self.scroll_to(self.scroll + way * 3.0);
        self.lit = None;
        Some(Act::Redraw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: i32) -> Entry {
        Entry {
            id,
            label: format!("entry {id}"),
            enabled: true,
            ..Entry::default()
        }
    }

    fn tap(sheet: &mut Sheet, row: usize) -> Option<Act> {
        let (top, height) = sheet.places()[row];
        sheet.down(0, top + height / 2.0);
        sheet.up(0)
    }

    #[test]
    fn a_window_can_always_be_closed() {
        let mut sheet = Sheet::new(Vec::new(), true, true, 500.0);
        assert_eq!(sheet.rows.len(), 1);
        assert_eq!(tap(&mut sheet, 0), Some(Act::CloseWindow));
        sheet.offer_pair();
        assert_eq!(tap(&mut sheet, 0), Some(Act::PinPair));
        assert_eq!(tap(&mut sheet, 1), Some(Act::CloseWindow));
        sheet.offer_tray(true);
        assert_eq!(sheet.rows[0].label, "Unpin tray icon from bar");
        assert_eq!(tap(&mut sheet, 0), Some(Act::PinTray));
        assert_eq!(tap(&mut sheet, 2), Some(Act::CloseWindow));

        // An app without a window or a menu has only this.
        let mut sheet = Sheet::new(Vec::new(), false, true, 500.0);
        assert_eq!(tap(&mut sheet, 0), None);
        sheet.offer_tray(false);
        assert_eq!(sheet.rows.len(), 1);
        assert_eq!(tap(&mut sheet, 0), Some(Act::PinTray));
    }

    #[test]
    fn rows_do_what_they_say() {
        let mut off = entry(2);
        off.enabled = false;
        let mut more = entry(3);
        (more.submenu, more.entries) = (true, vec![entry(4)]);
        let all = vec![entry(1), off, more];
        let mut sheet = Sheet::new(all.clone(), true, false, 500.0);
        assert_eq!(tap(&mut sheet, 0), Some(Act::Choose(1)));
        assert_eq!(tap(&mut sheet, 1), None);
        assert_eq!(tap(&mut sheet, 2), Some(Act::Prepare(3)));
        // The way back, a line, and what is in there.
        assert_eq!(sheet.rows.len(), 3);
        assert_eq!(tap(&mut sheet, 2), Some(Act::Choose(4)));
        assert_eq!(tap(&mut sheet, 0), Some(Act::Changed));
        assert_eq!(tap(&mut sheet, 0), Some(Act::Choose(1)));

        // The part that is open can go away.
        tap(&mut sheet, 2);
        sheet.set_entries(all[..1].to_vec());
        assert_eq!(sheet.rows[0].label, "entry 1");
    }

    #[test]
    fn long_menus_scroll() {
        let mut sheet = Sheet::new((0..50).map(entry).collect(), true, false, 300.0);
        assert_eq!(sheet.height(), 300.0);
        sheet.down(0, 250.0);
        assert!(sheet.lit.is_some());
        sheet.motion(0, 50.0);
        assert_eq!((sheet.scroll, sheet.lit), (200.0, None));
        // That was no tap.
        assert_eq!(sheet.up(0), None);
        sheet.wheel(10_000.0);
        let (top, height) = *sheet.places().last().unwrap();
        assert_eq!(top + height + PADDING, 300.0);
        let last = sheet.rows.len() - 1;
        assert_eq!(tap(&mut sheet, last), Some(Act::CloseWindow));
        sheet.wheel(-10_000.0);
        assert_eq!(sheet.scroll, 0.0);
    }
}
