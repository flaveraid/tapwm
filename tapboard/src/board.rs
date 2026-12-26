//! What pressing and releasing keys does. No Wayland in here, so it can be
//! tested on its own.

use crate::layout::{Action, Layout, Layouts, Modifier, Page};

/// What to tell the compositor, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Modifiers(u32),
    Key { code: u32, pressed: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Latch {
    #[default]
    Off,
    /// Applies to the next key only.
    Once,
    /// Stays on until tapped again. Only Shift does this.
    Locked,
}

#[derive(Debug, Clone, Copy, Default)]
struct ModifierKey {
    latch: Latch,
    /// A finger is on it.
    held: bool,
    /// A key was typed while it was held, so it turns off when let go.
    used: bool,
}

/// A finger, or the mouse, on a key.
#[derive(Debug, Clone, Copy)]
struct Press<P> {
    by: P,
    page: Page,
    key: usize,
    /// The key code to release. Not set if another finger took the key over.
    code: Option<u32>,
}

/// The keyboard. `P` identifies a finger.
#[derive(Debug)]
pub struct Board<P> {
    layouts: Layouts,
    page: Page,
    modifiers: [ModifierKey; 4],
    presses: Vec<Press<P>>,
    /// The mask the compositor was last told.
    sent: u32,
    hide: bool,
}

impl<P: Copy + PartialEq> Board<P> {
    pub fn new(layouts: Layouts, split: bool) -> Self {
        Self {
            layouts,
            page: Page {
                split,
                symbols: false,
            },
            modifiers: Default::default(),
            presses: Vec::new(),
            sent: 0,
            hide: false,
        }
    }

    pub fn page(&self) -> Page {
        self.page
    }

    pub fn set_split(&mut self, split: bool) {
        self.page.split = split;
    }

    /// Letters and symbols, of the halves if it is split.
    pub fn layouts(&self) -> [&Layout; 2] {
        let split = self.page.split;
        [false, true].map(|symbols| self.layouts.get(Page { split, symbols }))
    }

    /// The keys on show.
    pub fn layout(&self) -> &Layout {
        self.layouts.get(self.page)
    }

    pub fn is_on(&self, modifier: Modifier) -> bool {
        self.modifiers[modifier as usize].latch != Latch::Off
    }

    pub fn is_locked(&self, modifier: Modifier) -> bool {
        self.modifiers[modifier as usize].latch == Latch::Locked
    }

    pub fn is_pressed(&self, key: usize) -> bool {
        self.presses
            .iter()
            .any(|p| p.key == key && p.page == self.page)
    }

    /// The hide key was pressed and let go.
    pub fn wants_to_hide(&self) -> bool {
        self.hide
    }

    fn mask(&self) -> u32 {
        Modifier::ALL
            .into_iter()
            .filter(|m| self.is_on(*m))
            .map(Modifier::mask)
            .sum()
    }

    fn send_modifiers(&mut self, mask: u32, out: &mut Vec<Output>) {
        if self.sent != mask {
            self.sent = mask;
            out.push(Output::Modifiers(mask));
        }
    }

    /// A finger landed on the key with this index.
    pub fn press(&mut self, by: P, key: usize) -> Vec<Output> {
        let mut out = self.release(by);
        let Some(action) = self.layout().keys.get(key).map(|key| key.action) else {
            return out;
        };
        let mut press = Press {
            by,
            page: self.page,
            key,
            code: None,
        };
        match action {
            Action::Type { code, shifted } => {
                // A second finger on the same key types it again.
                for other in &mut self.presses {
                    if other.code == Some(code) {
                        other.code = None;
                        out.push(Output::Key {
                            code,
                            pressed: false,
                        });
                    }
                }
                let shift = if shifted { Modifier::Shift.mask() } else { 0 };
                self.send_modifiers(self.mask() | shift, &mut out);
                out.push(Output::Key {
                    code,
                    pressed: true,
                });
                press.code = Some(code);
                for modifier in &mut self.modifiers {
                    if modifier.held {
                        modifier.used = true;
                    } else if modifier.latch == Latch::Once {
                        modifier.latch = Latch::Off;
                    }
                }
            }
            Action::Modifier(which) => {
                let modifier = &mut self.modifiers[which as usize];
                modifier.latch = match modifier.latch {
                    Latch::Off => Latch::Once,
                    Latch::Once if which == Modifier::Shift => Latch::Locked,
                    _ => Latch::Off,
                };
                modifier.held = true;
                modifier.used = false;
            }
            Action::Symbols => self.page.symbols = !self.page.symbols,
            Action::Split => self.page.split = !self.page.split,
            Action::Hide => {}
        }
        self.presses.push(press);
        self.update_idle_modifiers(&mut out);
        out
    }

    /// A finger lifted.
    pub fn release(&mut self, by: P) -> Vec<Output> {
        self.lift(by, true)
    }

    fn lift(&mut self, by: P, on_purpose: bool) -> Vec<Output> {
        let mut out = Vec::new();
        let Some(index) = self.presses.iter().position(|p| p.by == by) else {
            return out;
        };
        let press = self.presses.remove(index);
        if let Some(code) = press.code {
            out.push(Output::Key {
                code,
                pressed: false,
            });
        }
        match self.layouts.get(press.page).keys[press.key].action {
            Action::Modifier(which) => {
                let modifier = &mut self.modifiers[which as usize];
                modifier.held = false;
                if modifier.used {
                    modifier.latch = Latch::Off;
                }
            }
            Action::Hide if on_purpose => self.hide = true,
            _ => {}
        }
        self.update_idle_modifiers(&mut out);
        out
    }

    /// The compositor took the fingers away, so none of them count as a tap.
    pub fn cancel(&mut self) -> Vec<Output> {
        let fingers: Vec<_> = self.presses.iter().map(|p| p.by).collect();
        fingers
            .into_iter()
            .flat_map(|by| self.lift(by, false))
            .collect()
    }

    /// Between keys, apps see the modifiers as they are on the keyboard, for
    /// example to open a link with Ctrl and a tap. While a key is down they
    /// have to stay as they were, or a repeating key would change.
    fn update_idle_modifiers(&mut self, out: &mut Vec<Output>) {
        if self.presses.iter().all(|p| p.code.is_none()) {
            self.send_modifiers(self.mask(), out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIFT: u32 = 1;
    const CTRL: u32 = 4;

    fn board() -> Board<u32> {
        let parse = |rows: &str| Layout::parse(&[rows.to_string()]).unwrap();
        let layouts = Layouts {
            letters: parse("a b 1 shift ctrl symbols split hide"),
            symbols: parse("{ [ symbols"),
            split_letters: parse("b split a"),
            split_symbols: parse("symbols"),
        };
        Board::new(layouts, false)
    }

    fn press(b: &mut Board<u32>, by: u32, name: &str) -> Vec<Output> {
        let key = b.layout().keys.iter().position(|k| k.name == name);
        b.press(by, key.unwrap())
    }

    fn tap(b: &mut Board<u32>, name: &str) -> Vec<Output> {
        let mut out = press(b, 9, name);
        out.extend(b.release(9));
        out
    }

    fn down(code: u32) -> Output {
        let pressed = true;
        Output::Key { code, pressed }
    }

    fn up(code: u32) -> Output {
        let pressed = false;
        Output::Key { code, pressed }
    }

    use Output::Modifiers as Mods;

    #[test]
    fn fast_typing_overlaps() {
        let mut b = board();
        assert_eq!(press(&mut b, 0, "a"), [down(30)]);
        assert_eq!(press(&mut b, 1, "b"), [down(48)]);
        assert_eq!(b.release(0), [up(30)]);
        assert_eq!(b.release(1), [up(48)]);
        assert_eq!(b.release(1), []);
    }

    #[test]
    fn same_key_with_two_fingers_types_twice() {
        let mut b = board();
        press(&mut b, 0, "a");
        assert_eq!(press(&mut b, 1, "a"), [up(30), down(30)]);
        assert_eq!(b.release(0), []);
        assert_eq!(b.release(1), [up(30)]);
    }

    #[test]
    fn shift_applies_once_or_locks() {
        let mut b = board();
        assert_eq!(tap(&mut b, "shift"), [Mods(SHIFT)]);
        assert_eq!(tap(&mut b, "a"), [down(30), up(30), Mods(0)]);
        assert_eq!(tap(&mut b, "a"), [down(30), up(30)]);

        tap(&mut b, "shift");
        tap(&mut b, "shift");
        assert!(b.is_locked(Modifier::Shift));
        assert_eq!(tap(&mut b, "a"), [down(30), up(30)]);
        assert_eq!(tap(&mut b, "a"), [down(30), up(30)]);
        assert_eq!(tap(&mut b, "shift"), [Mods(0)]);
    }

    #[test]
    fn shift_held_like_on_a_real_keyboard() {
        let mut b = board();
        press(&mut b, 0, "shift");
        assert_eq!(tap(&mut b, "a"), [down(30), up(30)]);
        assert_eq!(tap(&mut b, "1"), [down(2), up(2)]);
        assert_eq!(b.release(0), [Mods(0)]);
        assert!(!b.is_on(Modifier::Shift));
    }

    #[test]
    fn modifiers_combine_and_a_second_tap_turns_them_off() {
        let mut b = board();
        tap(&mut b, "ctrl");
        assert_eq!(tap(&mut b, "shift"), [Mods(CTRL + SHIFT)]);
        assert_eq!(tap(&mut b, "b"), [down(48), up(48), Mods(0)]);
        tap(&mut b, "ctrl");
        assert_eq!(tap(&mut b, "ctrl"), [Mods(0)]);
    }

    #[test]
    fn symbols_bring_their_own_shift() {
        let mut b = board();
        tap(&mut b, "symbols");
        assert_eq!(tap(&mut b, "{"), [Mods(SHIFT), down(26), up(26), Mods(0)]);
        // Rolling from one that needs Shift to one that does not.
        press(&mut b, 0, "{");
        assert_eq!(press(&mut b, 1, "["), [up(26), Mods(0), down(26)]);
        b.release(0);
        b.release(1);
        tap(&mut b, "symbols");
        assert!(b.layout().find("a").is_some());
    }

    #[test]
    fn splitting_leaves_no_key_pressed() {
        let mut b = board();
        press(&mut b, 0, "a");
        tap(&mut b, "split");
        assert!(b.page().split);
        assert!(!b.is_pressed(0));
        assert_eq!(b.release(0), [up(30)]);
        assert_eq!(tap(&mut b, "a"), [down(30), up(30)]);
        tap(&mut b, "split");
        assert!(!b.page().split);
    }

    #[test]
    fn hiding_takes_a_full_tap() {
        let mut b = board();
        press(&mut b, 0, "hide");
        press(&mut b, 1, "a");
        assert_eq!(b.cancel(), [up(30)]);
        assert!(!b.wants_to_hide());
        tap(&mut b, "hide");
        assert!(b.wants_to_hide());
    }
}
