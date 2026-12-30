//! The menu of a window, and what fingers and the mouse do there. All that it can do is close
//! the window.
//!
//! This knows nothing about Wayland. Lengths are in logical pixels, from the corner of the
//! menu.

use tap_gesture::DragGate;

/// What the menu offers.
pub const LABEL: &str = "Close window";
/// Space above and below the row, and at the sides of the light behind it.
pub const PADDING: f64 = 8.0;
pub const ROW: f64 = 34.0;
pub const HEIGHT: f64 = ROW + 2.0 * PADDING;

/// What the menu wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    CloseWindow,
    Redraw,
}

/// An open menu.
#[derive(Debug, Default)]
pub struct Sheet {
    finger: Option<(i32, DragGate)>,
    /// There is a light behind the row.
    pub is_lit: bool,
}

impl Sheet {
    fn light(&mut self, is_lit: bool) -> Option<Act> {
        (std::mem::replace(&mut self.is_lit, is_lit) != is_lit).then_some(Act::Redraw)
    }

    fn is_on_row(y: f64) -> bool {
        (PADDING..PADDING + ROW).contains(&y)
    }

    pub fn down(&mut self, id: i32, y: f64) -> Option<Act> {
        if self.finger.is_some() {
            return None;
        }
        self.finger = Some((id, DragGate::standard((0.0, y))));
        self.light(Self::is_on_row(y))
    }

    pub fn motion(&mut self, id: i32, y: f64) -> Option<Act> {
        let (_, gate) = self.finger.as_mut().filter(|(finger, _)| *finger == id)?;
        gate.update((0.0, y))?;
        self.light(false)
    }

    pub fn up(&mut self, id: i32) -> Option<Act> {
        self.finger.take_if(|(finger, _)| *finger == id)?;
        if self.is_lit {
            Some(Act::CloseWindow)
        } else {
            None
        }
    }

    pub fn cancel(&mut self) -> Option<Act> {
        self.finger = None;
        self.light(false)
    }

    /// The mouse is here, or gone.
    pub fn point(&mut self, y: Option<f64>) -> Option<Act> {
        if self.finger.is_some() {
            return None;
        }
        self.light(y.is_some_and(Self::is_on_row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_tap_on_the_row_closes_the_window() {
        let middle = HEIGHT / 2.0;
        let mut sheet = Sheet::default();
        assert_eq!(sheet.down(0, middle), Some(Act::Redraw));
        assert_eq!(sheet.up(1), None);
        assert_eq!(sheet.up(0), Some(Act::CloseWindow));

        let mut sheet = Sheet::default();
        sheet.down(0, middle);
        // That is no tap.
        assert_eq!(sheet.motion(0, middle + 100.0), Some(Act::Redraw));
        assert_eq!(sheet.up(0), None);
        sheet.down(0, PADDING / 2.0);
        assert_eq!(sheet.up(0), None);
    }
}
