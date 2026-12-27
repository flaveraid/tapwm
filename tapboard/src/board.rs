//! What pressing and releasing keys does. No Wayland in here, so it can be
//! tested on its own.

use crate::{
    characters::{capital, Stroke},
    layout::{Action, Key, Layout, Layouts, Modifier, Page, Size},
    menu::Menu,
};

/// How far to slide on Space before the cursor moves, in logical pixels, and how far for each
/// character after that.
const SLIDE_START: f64 = 20.0;
const SLIDE_STEP: f64 = 12.0;
/// Key codes of the arrow keys.
const LEFT: u32 = 105;
const RIGHT: u32 = 106;

/// What to tell the compositor, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Modifiers(u32),
    Key {
        code: u32,
        pressed: bool,
    },
    /// Use the keymap of this language from here on. No key or modifier is pressed.
    Keymap(usize),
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
    doing: Doing,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Doing {
    /// It is not on a key that types, or that has typed already.
    Nothing,
    /// This key code is pressed.
    Typing(u32),
    /// The key types when the finger lifts, unless more comes of it.
    Waiting(Waiting),
    /// The finger is choosing from the menu.
    Choosing,
    /// It moves the cursor. It was here at the last step.
    Sliding { modifiers: u32, x: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Waiting {
    code: u32,
    /// As they were when the finger landed.
    modifiers: u32,
    /// Where it landed.
    x: f64,
}

/// The keyboard. `P` identifies a finger.
#[derive(Debug)]
pub struct Board<P> {
    /// By language.
    layouts: Vec<Layouts>,
    /// Apart from whether it is for a shortcut.
    page: Page,
    modifiers: [ModifierKey; 4],
    presses: Vec<Press<P>>,
    /// Above the key that this finger holds.
    menu: Option<(P, Menu)>,
    /// Keys have more to offer while they are held.
    holds: bool,
    /// Space moves the cursor.
    slides: bool,
    /// The mask the compositor was last told.
    sent: u32,
    hide: bool,
}

impl<P: Copy + PartialEq> Board<P> {
    /// There has to be at least one language.
    pub fn new(layouts: Vec<Layouts>, language: usize, split: bool) -> Self {
        Self {
            layouts,
            page: Page {
                language,
                split,
                ..Page::default()
            },
            modifiers: Default::default(),
            presses: Vec::new(),
            menu: None,
            holds: true,
            slides: true,
            sent: 0,
            hide: false,
        }
    }

    pub fn page(&self) -> Page {
        let others = [Modifier::Ctrl, Modifier::Alt, Modifier::Super];
        Page {
            shortcut: others.into_iter().any(|modifier| self.is_on(modifier)),
            ..self.page
        }
    }

    /// The language on show.
    pub fn language(&self) -> &Layouts {
        &self.layouts[self.page.language]
    }

    fn layout_of(&self, page: Page) -> &Layout {
        self.layouts[page.language].get(page)
    }

    pub fn set_split(&mut self, split: bool) {
        self.page.split = split;
    }

    /// Whether held keys offer more, and whether sliding on Space moves the cursor.
    pub fn set_extras(&mut self, holds: bool, slides: bool) {
        (self.holds, self.slides) = (holds, slides);
    }

    /// What a key offers while it is held.
    pub fn more<'a>(&self, key: &'a Key) -> &'a [char] {
        if self.holds {
            &key.more
        } else {
            &[]
        }
    }

    pub fn menu(&self) -> Option<&Menu> {
        self.menu.as_ref().map(|(_, menu)| menu)
    }

    /// Letters and symbols, of the halves if it is split.
    pub fn layouts(&self) -> [&Layout; 2] {
        let page = self.page();
        [false, true].map(|symbols| self.layout_of(Page { symbols, ..page }))
    }

    /// The keys on show.
    pub fn layout(&self) -> &Layout {
        self.layout_of(self.page())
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
            .any(|p| p.key == key && p.page == self.page())
    }

    /// A finger on the key moves the cursor.
    pub fn is_sliding(&self, key: usize) -> bool {
        self.presses.iter().any(|p| {
            p.key == key && p.page == self.page() && matches!(p.doing, Doing::Sliding { .. })
        })
    }

    /// Whether [`Board::hold`] will do something if this finger stays.
    pub fn can_hold(&self, by: P) -> bool {
        self.presses.iter().any(|p| {
            p.by == by && matches!(p.doing, Doing::Waiting(_)) && !self.more(self.key(p)).is_empty()
        })
    }

    fn key(&self, press: &Press<P>) -> &Key {
        &self.layout_of(press.page).keys[press.key]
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

    /// Press a key code, and release it if another finger has it, so that it types again.
    fn key_down(&mut self, code: u32, modifiers: u32, out: &mut Vec<Output>) {
        for other in &mut self.presses {
            if other.doing == Doing::Typing(code) {
                other.doing = Doing::Nothing;
                let pressed = false;
                out.push(Output::Key { code, pressed });
            }
        }
        self.send_modifiers(modifiers, out);
        let pressed = true;
        out.push(Output::Key { code, pressed });
    }

    fn tap(&mut self, code: u32, modifiers: u32, out: &mut Vec<Output>) {
        self.key_down(code, modifiers, out);
        let pressed = false;
        out.push(Output::Key { code, pressed });
    }

    /// The modifiers for the next key, which uses them up.
    fn use_modifiers(&mut self) -> u32 {
        let mask = self.mask();
        for modifier in &mut self.modifiers {
            if modifier.held {
                modifier.used = true;
            } else if modifier.latch == Latch::Once {
                modifier.latch = Latch::Off;
            }
        }
        mask
    }

    /// Type the keys that wait for their finger to lift, because something else comes after them.
    fn type_waiting(&mut self, out: &mut Vec<Output>) {
        for index in 0..self.presses.len() {
            if let Doing::Waiting(key) = self.presses[index].doing {
                self.presses[index].doing = Doing::Nothing;
                self.tap(key.code, key.modifiers, out);
            }
        }
    }

    /// A finger landed on the key with this index, `x` pixels from the left.
    pub fn press(&mut self, by: P, key: usize, x: f64) -> Vec<Output> {
        let mut out = self.release(by);
        let Some(pressed) = self.layout().keys.get(key) else {
            return out;
        };
        let action = pressed.action;
        let slides = self.slides && pressed.is_space();
        let has_more = !self.more(pressed).is_empty();
        self.type_waiting(&mut out);
        let mut press = Press {
            by,
            page: self.page(),
            key,
            doing: Doing::Nothing,
        };
        match action {
            Action::Character { .. } | Action::Key(_) => {
                let shift = Modifier::Shift.mask();
                let held = self.use_modifiers();
                let (code, modifiers) = match action {
                    Action::Key(code) => (code, held),
                    _ => match self.stroke(action, held & shift != 0) {
                        Some(stroke) => (stroke.code, held & !shift | stroke.modifiers),
                        None => return out,
                    },
                };
                // Shortcuts have no use for other characters.
                press.doing = if slides || (has_more && held & !shift == 0) {
                    Doing::Waiting(Waiting { code, modifiers, x })
                } else {
                    self.key_down(code, modifiers, &mut out);
                    Doing::Typing(code)
                };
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
            Action::NextLayout => self.next_layout(&mut out),
            Action::Hide => {}
        }
        self.presses.push(press);
        self.update_idle_modifiers(&mut out);
        out
    }

    /// How to type the character of a key.
    fn stroke(&self, action: Action, shift: bool) -> Option<Stroke> {
        let Action::Character { plain, shifted } = action else {
            return None;
        };
        let characters = &self.language().characters;
        characters.stroke(if shift { shifted } else { plain })
    }

    fn next_layout(&mut self, out: &mut Vec<Output>) {
        self.use_layout((self.page.language + 1) % self.layouts.len(), out);
    }

    /// Have other layouts, of which there has to be at least one, and show this one.
    pub fn set_layouts(&mut self, layouts: Vec<Layouts>, language: usize) -> Vec<Output> {
        // Fingers are on keys that may not be there anymore.
        let mut out = self.cancel();
        self.layouts = layouts;
        self.use_layout(language, &mut out);
        out
    }

    fn use_layout(&mut self, language: usize, out: &mut Vec<Output>) {
        // Keys mean something else afterwards, so none can stay pressed.
        self.menu = None;
        for press in &mut self.presses {
            if let Doing::Typing(code) = press.doing {
                let pressed = false;
                out.push(Output::Key { code, pressed });
            }
            press.doing = Doing::Nothing;
        }
        self.send_modifiers(0, out);
        self.page.language = language;
        out.push(Output::Keymap(language));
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
        match press.doing {
            Doing::Typing(code) => {
                let pressed = false;
                out.push(Output::Key { code, pressed });
            }
            Doing::Waiting(key) if on_purpose => self.tap(key.code, key.modifiers, &mut out),
            Doing::Choosing => {
                let menu = self.menu.take().filter(|_| on_purpose);
                let chosen = menu.and_then(|(_, menu)| Some(menu.characters[menu.chosen?]));
                let stroke = chosen.and_then(|c| self.language().characters.stroke(c));
                if let Some(stroke) = stroke {
                    self.tap(stroke.code, stroke.modifiers, &mut out);
                }
            }
            Doing::Nothing | Doing::Waiting(_) | Doing::Sliding { .. } => {}
        }
        match self.key(&press).action {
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

    /// A finger has stayed on its key for a while.
    pub fn hold(&mut self, by: P, size: Size) {
        // One menu is enough.
        if self.menu.is_some() || !self.can_hold(by) {
            return;
        }
        let Some(index) = self.presses.iter().position(|p| p.by == by) else {
            return;
        };
        let press = self.presses[index];
        let Doing::Waiting(waiting) = press.doing else {
            return;
        };
        let key = self.key(&press);
        let mut characters = key.more.clone();
        if waiting.modifiers & Modifier::Shift.mask() != 0 {
            characters.iter_mut().for_each(|c| *c = capital(*c));
        }
        self.menu = Some((by, Menu::new(key.area(size), &characters, size)));
        self.presses[index].doing = Doing::Choosing;
    }

    /// A finger that is down is here now.
    pub fn slide(&mut self, by: P, at: (f64, f64)) -> Vec<Output> {
        let mut out = Vec::new();
        let Some(index) = self.presses.iter().position(|p| p.by == by) else {
            return out;
        };
        let press = self.presses[index];
        let (modifiers, mut x) = match press.doing {
            Doing::Choosing => {
                if let Some((_, menu)) = &mut self.menu {
                    menu.choose(at);
                }
                return out;
            }
            Doing::Waiting(waiting) if self.slides && self.key(&press).is_space() => {
                let moved = at.0 - waiting.x;
                if moved.abs() < SLIDE_START {
                    return out;
                }
                // The first step is due now.
                (waiting.modifiers, at.0 - SLIDE_STEP.copysign(moved))
            }
            Doing::Sliding { modifiers, x } => (modifiers, x),
            _ => return out,
        };
        let steps = ((at.0 - x) / SLIDE_STEP).trunc();
        x += steps * SLIDE_STEP;
        let arrow = if steps < 0.0 { LEFT } else { RIGHT };
        for _ in 0..steps.abs() as usize {
            self.tap(arrow, modifiers, &mut out);
        }
        self.presses[index].doing = Doing::Sliding { modifiers, x };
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
        if self.presses.iter().all(|p| p.doing == Doing::Nothing) {
            self.send_modifiers(self.mask(), out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{characters::Characters, layout::Area};

    const SHIFT: u32 = 1;
    const CTRL: u32 = 4;

    fn board() -> Board<u32> {
        let parse = |rows: &str| Layout::parse(&[rows.to_string()]).unwrap();
        let mut letters = parse("a b 1 shift ctrl symbols split hide e space");
        let e = letters.keys.iter_mut().find(|key| key.name == "e");
        e.unwrap().more = vec!['é', '%', 'è'];
        let layouts = Layouts {
            id: "en".into(),
            letters,
            symbols: parse("{ [ symbols"),
            split_letters: parse("b split a"),
            split_symbols: parse("symbols"),
            shortcut_letters: None,
            characters: Characters::new(['é', 'è', 'É', 'È']),
            space_before: String::new(),
            words: None,
        };
        Board::new(vec![layouts], 0, false)
    }

    fn press(b: &mut Board<u32>, by: u32, name: &str) -> Vec<Output> {
        let key = b.layout().keys.iter().position(|k| k.name == name);
        b.press(by, key.unwrap(), 100.0)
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

    #[test]
    fn languages_take_turns() {
        let text = "layouts = ['en', 'ru', 'de']\nhold-keys = false";
        let config = crate::config::Config::parse(text).0;
        let mut b: Board<u32> = Board::new(config.layouts, 0, false);
        b.set_extras(false, false);
        tap(&mut b, "shift");
        press(&mut b, 0, "a");
        // The next one starts with nothing pressed, and has a keymap of its own.
        let out = press(&mut b, 1, "next-layout");
        assert_eq!(out, [up(30), Mods(0), Output::Keymap(1)]);
        assert_eq!((b.release(0), b.release(1)), (vec![], vec![]));

        let typed = |b: &Board<u32>, c| b.language().characters.stroke(c).unwrap();
        let (small, large) = (typed(&b, 'ж'), typed(&b, 'Ж'));
        let all = |stroke: Stroke| {
            let Stroke { code, modifiers } = stroke;
            [Mods(modifiers), down(code), up(code), Mods(0)]
        };
        assert_eq!(tap(&mut b, "ж"), all(small));
        tap(&mut b, "shift");
        let out = tap(&mut b, "ж");
        assert!(out.contains(&down(large.code)));
        assert!(out.contains(&Mods(large.modifiers)));

        // Ctrl+C is on the letter c.
        tap(&mut b, "ctrl");
        assert!(b.layout().find("ж").is_none());
        assert_eq!(tap(&mut b, "c"), [down(46), up(46), Mods(0)]);
        assert!(b.layout().find("ж").is_some());

        tap(&mut b, "next-layout");
        assert_eq!(tap(&mut b, "next-layout").last(), Some(&Output::Keymap(0)));
    }

    #[test]
    fn languages_can_change_while_typing() {
        let layouts = |text| crate::config::Config::parse(text).0.layouts;
        let mut b: Board<u32> = Board::new(layouts(""), 0, false);
        b.set_extras(false, false);
        press(&mut b, 0, "shift");
        press(&mut b, 1, "a");
        let out = b.set_layouts(layouts("layouts = ['en', 'ru']"), 1);
        assert!(out.contains(&up(30)));
        assert_eq!(out[out.len() - 2..], [Mods(0), Output::Keymap(1)]);
        assert_eq!((b.release(0), b.release(1)), (vec![], vec![]));
        assert_eq!(b.language().id, "ru");
    }

    const E: u32 = 18;
    const SPACE: u32 = 57;
    const SIZE: Size = Size {
        width: 1000.0,
        height: 48.0,
        strip: 0.0,
        side_margin: 0.0,
        half: 0.0,
    };

    fn stroke(b: &Board<u32>, character: char) -> (u32, u32) {
        let stroke = b.language().characters.stroke(character).unwrap();
        (stroke.code, stroke.modifiers)
    }

    /// Hold a key and slide to this column of its menu.
    fn choose(b: &mut Board<u32>, name: &str, column: usize) -> Vec<Output> {
        let mut out = press(b, 0, name);
        b.hold(0, SIZE);
        let menu = b.menu().unwrap();
        let Area { x, y, width, .. } = menu.area;
        let width = width / menu.characters.len() as f64;
        out.extend(b.slide(0, (x + (column as f64 + 0.5) * width, y + 1.0)));
        out.extend(b.release(0));
        assert!(b.menu().is_none());
        out
    }

    #[test]
    fn a_key_that_has_more_types_when_let_go() {
        let mut b = board();
        assert_eq!(press(&mut b, 0, "e"), []);
        assert!(b.is_pressed(b.presses[0].key) && b.can_hold(0));
        assert_eq!(b.release(0), [down(E), up(E)]);
        // The next key comes after it, whichever finger lifts first.
        press(&mut b, 0, "e");
        assert_eq!(press(&mut b, 1, "a"), [down(E), up(E), down(30)]);
        assert!(!b.can_hold(0) && !b.can_hold(1));
        assert_eq!(b.release(1), [up(30)]);
        assert_eq!(b.release(0), []);
        // Shift counts as it was when the finger landed.
        press(&mut b, 1, "shift");
        press(&mut b, 0, "e");
        assert_eq!(b.release(1), []);
        assert_eq!(b.release(0), [down(E), up(E), Mods(0)]);
        // A gesture of several fingers types nothing.
        press(&mut b, 0, "e");
        assert_eq!(b.cancel(), []);
    }

    #[test]
    fn holding_offers_more() {
        let mut b = board();
        let (code, mods) = stroke(&b, 'é');
        let typed = [Mods(mods), down(code), up(code), Mods(0)];
        assert_eq!(choose(&mut b, "e", 1), typed);
        // What is on the US keyboard is typed there.
        assert_eq!(
            choose(&mut b, "e", 0),
            [Mods(SHIFT), down(6), up(6), Mods(0)]
        );
        tap(&mut b, "shift");
        let (code, mods) = stroke(&b, 'È');
        let out = choose(&mut b, "e", 2);
        assert_eq!(out, [Mods(mods), down(code), up(code), Mods(0)]);

        // Sliding down is the way out.
        press(&mut b, 0, "e");
        b.hold(0, SIZE);
        b.slide(0, (500.0, 2000.0));
        assert_eq!(b.release(0), []);
        // Another key can be typed meanwhile.
        press(&mut b, 0, "e");
        b.hold(0, SIZE);
        assert_eq!(tap(&mut b, "a"), [down(30), up(30)]);
        assert!(b.menu().is_some());
        assert_eq!(b.cancel(), []);
        assert!(b.menu().is_none());
    }

    #[test]
    fn shortcuts_and_repeating_keys_do_not_wait() {
        let mut b = board();
        tap(&mut b, "ctrl");
        assert_eq!(press(&mut b, 0, "e"), [down(E)]);
        b.hold(0, SIZE);
        assert!(b.menu().is_none());
        b.release(0);
        b.set_extras(false, false);
        assert_eq!(press(&mut b, 0, "e"), [down(E)]);
        assert_eq!(press(&mut b, 1, "space"), [down(SPACE)]);
        assert_eq!(b.slide(1, (900.0, 0.0)), []);
    }

    #[test]
    fn sliding_on_space_moves_the_cursor() {
        let step = |code| [down(code), up(code)];
        let mut b = board();
        assert_eq!(press(&mut b, 0, "space"), []);
        // Fingers are never quite still.
        assert_eq!(b.slide(0, (110.0, 5.0)), []);
        assert_eq!(b.release(0), step(SPACE));

        press(&mut b, 0, "space");
        assert_eq!(b.slide(0, (120.0, 5.0)), step(RIGHT));
        assert!(b.is_sliding(b.presses[0].key));
        assert_eq!(b.slide(0, (131.0, 5.0)), []);
        assert_eq!(b.slide(0, (145.0, 5.0)), step(RIGHT).repeat(2));
        // Back takes a full step as well, so that it does not tremble.
        assert_eq!(b.slide(0, (133.0, 5.0)), []);
        assert_eq!(b.slide(0, (131.0, 5.0)), step(LEFT));
        assert_eq!(b.release(0), []);

        // With Shift it selects, all the way.
        tap(&mut b, "shift");
        press(&mut b, 0, "space");
        assert_eq!(b.slide(0, (80.0, 5.0)), step(LEFT));
        assert_eq!(b.slide(0, (68.0, 5.0)), step(LEFT));
        assert_eq!(b.release(0), [Mods(0)]);
    }
}
