//! What shows above a key that is held: other characters to slide to.

use crate::layout::{Area, Size};

/// How wide a character is as a part of the height of a key.
const WIDTH: f64 = 0.9;
/// A finger this far below the key, in logical pixels, takes none of them.
const BELOW: f64 = 12.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    /// Relative to the keyboard. It can reach above that.
    pub area: Area,
    /// From left to right.
    pub characters: Vec<char>,
    /// The one that is typed when the finger lifts.
    pub chosen: Option<usize>,
    /// The one above the key.
    nearest: usize,
    key: Area,
}

impl Menu {
    /// The first character goes above the key, and the others beside it in their order.
    pub fn new(key: Area, characters: &[char], size: Size) -> Self {
        let count = characters.len();
        let width = (key.height * WIDTH).min(size.width / count as f64);
        let whole = width * count as f64;
        let (center, _) = key.center();
        let middle = (count - 1) / 2;
        let x = center - (middle as f64 + 0.5) * width;
        let x = x.min(size.width - whole).max(0.0);
        // Not the middle if the edge of the screen is close.
        let nearest = (((center - x) / width) as usize).min(count - 1);
        let mut characters = characters.to_vec();
        characters[..=nearest].rotate_left(1);
        Self {
            area: Area {
                x,
                y: key.y - key.height,
                width: whole,
                height: key.height,
            },
            characters,
            chosen: Some(nearest),
            nearest,
            key,
        }
    }

    /// The finger is here now.
    pub fn choose(&mut self, (x, y): (f64, f64)) {
        let width = self.area.width / self.characters.len() as f64;
        self.chosen = if y > self.key.y + self.key.height + BELOW {
            None
        } else if self.key.contains(x, y) {
            Some(self.nearest)
        } else {
            let column = ((x - self.area.x) / width).max(0.0) as usize;
            Some(column.min(self.characters.len() - 1))
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size {
        width: 1000.0,
        height: 300.0,
        strip: 0.0,
        side_margin: 0.0,
        half: 0.0,
    };

    fn menu(x: f64, characters: &str) -> Menu {
        let key = Area {
            x,
            y: 100.0,
            width: 80.0,
            height: 50.0,
        };
        Menu::new(key, &characters.chars().collect::<Vec<_>>(), SIZE)
    }

    fn shown(menu: &Menu) -> (String, Option<char>) {
        let chosen = menu.chosen.map(|index| menu.characters[index]);
        (menu.characters.iter().collect(), chosen)
    }

    #[test]
    fn the_first_one_is_above_the_key() {
        assert_eq!(shown(&menu(400.0, "abcde")), ("bcade".into(), Some('a')));
        assert_eq!(shown(&menu(400.0, "a")), ("a".into(), Some('a')));
        // Near the edges, too, where all of them still fit on the screen.
        let left = menu(0.0, "abcde");
        assert_eq!((shown(&left).0, left.area.x), ("abcde".into(), 0.0));
        let right = menu(920.0, "abcde");
        assert_eq!(shown(&right), ("bcdea".into(), Some('a')));
        assert_eq!(right.area.x + right.area.width, 1000.0);
        let many = menu(400.0, &"x".repeat(50));
        assert_eq!((many.area.x, many.area.width), (0.0, 1000.0));
    }

    #[test]
    fn the_finger_chooses() {
        let mut menu = menu(400.0, "abcde");
        let mut at = |x, y| {
            menu.choose((x, y));
            shown(&menu).1
        };
        // All over the key it is the first.
        assert_eq!([at(401.0, 120.0), at(479.0, 120.0)], [Some('a'); 2]);
        assert_eq!(at(395.0, 120.0), Some('c'));
        // On the menu it is the one below the finger, and beyond its end the last.
        assert_eq!(at(440.0, 80.0), Some('a'));
        assert_eq!(at(470.0, 80.0), Some('d'));
        assert_eq!([at(900.0, 80.0), at(900.0, 0.0)], [Some('e'); 2]);
        assert_eq!(at(0.0, 80.0), Some('b'));
        // Sliding down is the way out, and back.
        assert_eq!(at(440.0, 170.0), None);
        assert_eq!(at(440.0, 140.0), Some('a'));
    }
}
