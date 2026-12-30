//! The buttons below the windows in the overview: to have two windows share the screen, to give
//! each its own again, and to pin both to Home.

use smithay::{
    desktop::Window,
    utils::{Logical, Point, Rectangle},
};

use crate::{
    labels::{Named, GAP},
    state::App,
};

type Rect = Rectangle<f64, Logical>;

/// In logical pixels. This is enough for a finger.
pub const HEIGHT: f64 = 44.0;
/// The room that they take.
pub const ROOM: f64 = HEIGHT + 2.0 * GAP;
/// Space at the ends of a button.
pub const ENDS: f64 = 18.0;
/// The size of the text.
pub const TEXT: u32 = 15;
/// Space between two buttons.
const BETWEEN: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Button {
    PairWithNext,
    SplitApart,
    PinPair,
    UnpinPair,
}

impl Button {
    pub const ALL: [Self; 4] = [
        Self::PairWithNext,
        Self::SplitApart,
        Self::PinPair,
        Self::UnpinPair,
    ];

    pub fn text(self) -> &'static str {
        match self {
            Self::PairWithNext => "Pair with next",
            Self::SplitApart => "Split apart",
            Self::PinPair => "Pin pair",
            Self::UnpinPair => "Unpin pair",
        }
    }
}

/// A button on the screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub button: Button,
    /// The windows that it is about, from the left or the top.
    pub windows: [Window; 2],
    pub place: Rect,
    /// Only what is in here shows.
    pub clip: Rect,
}

impl App {
    /// The buttons in the overview of this screen. Those whose text is not painted yet are not
    /// there.
    pub fn overview_buttons(&self) -> Vec<Shown> {
        let mut shown = Vec::new();
        if !self.config.overview.buttons || !self.monitor.overview.is_showing() {
            return shown;
        }
        let pages = self.monitor.strip.pages();
        let pages = pages.iter().map(|page| {
            let windows: Vec<_> = page.iter().map(|placed| placed.item).collect();
            let is_closing = windows
                .iter()
                .any(|w| self.monitor.overview.is_dismissed(w));
            if is_closing {
                Vec::new()
            } else {
                windows
            }
        });
        let pages: Vec<_> = pages.collect();
        for (index, windows) in pages.iter().enumerate() {
            let next = pages.get(index + 1).map(Vec::as_slice);
            let (windows, buttons) = match (windows.as_slice(), next) {
                ([first, second], _) => {
                    let pin = self.monitor.bar.pin_of(first, second).map(|is_pinned| {
                        if is_pinned {
                            Button::UnpinPair
                        } else {
                            Button::PinPair
                        }
                    });
                    ([*first, *second], [Some(Button::SplitApart), pin])
                }
                ([window], Some([next])) => ([*window, *next], [Some(Button::PairWithNext), None]),
                _ => continue,
            };
            let Some((page, clip)) = self.monitor.overview.place_in_row(index) else {
                continue;
            };
            let sizes = buttons.into_iter().flatten().filter_map(|button| {
                let label = self.labels.get(&Named::Button(button))?;
                Some((button, label.size.to_f64()))
            });
            let sizes: Vec<_> = sizes.collect();
            let gaps = BETWEEN * sizes.len().saturating_sub(1) as f64;
            let width = sizes.iter().map(|(_, size)| size.w).sum::<f64>() + gaps;
            let mut corner = page.loc;
            corner.x += (page.size.w - width) / 2.0;
            corner.y += page.size.h + self.config.overview.room() + GAP;
            for (button, size) in sizes {
                shown.push(Shown {
                    button,
                    windows: windows.map(Window::clone),
                    place: Rectangle::new(corner, size),
                    clip,
                });
                corner.x += size.w + BETWEEN;
            }
        }
        shown
    }

    /// Do what the button at this point is for. Returns false if there is none.
    pub fn tap_overview_button(&mut self, point: Point<f64, Logical>) -> bool {
        let mut buttons = self.overview_buttons().into_iter();
        let tapped = buttons.find(|b| b.place.contains(point) && b.clip.contains(point));
        let Some(Shown {
            button,
            windows: [first, second],
            ..
        }) = tapped
        else {
            return false;
        };
        let now = self.now();
        match button {
            Button::PairWithNext => {
                self.monitor.strip.pair(&first, &second, now);
            }
            Button::SplitApart => {
                // The first one stays where it is.
                self.monitor.strip.focus(&first, now);
                self.monitor.strip.toggle_split(now);
            }
            Button::PinPair => self.monitor.bar.pin(&first, &second, true),
            Button::UnpinPair => self.monitor.bar.pin(&first, &second, false),
        }
        self.monitor.needs_redraw = true;
        true
    }
}
