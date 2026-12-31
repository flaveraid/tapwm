//! The buttons below the windows in the overview: to have two windows share the screen, or to give
//! each its own again.

use smithay::{
    desktop::Window,
    utils::{Logical, Point, Rectangle},
};

use crate::{
    labels::{Labels, Named, Style, GAP},
    monitors::{Monitor, MonitorId},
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Button {
    PairWithNext,
    SplitApart,
}

impl Button {
    pub const ALL: [Self; 2] = [Self::PairWithNext, Self::SplitApart];

    pub fn text(self) -> &'static str {
        match self {
            Self::PairWithNext => "Pair with next",
            Self::SplitApart => "Split apart",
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

impl Monitor {
    /// The buttons in the overview of this screen. Those whose text is not painted yet are not
    /// there.
    pub fn overview_buttons(&self, style: &Style, labels: &Labels) -> Vec<Shown> {
        let mut shown = Vec::new();
        if !style.buttons || !self.overview.is_showing() {
            return shown;
        }
        let pages = self.strip.pages();
        let pages = pages.iter().map(|page| {
            let windows: Vec<_> = page.iter().map(|placed| placed.item).collect();
            let is_closing = windows.iter().any(|w| self.overview.is_dismissed(w));
            if is_closing {
                Vec::new()
            } else {
                windows
            }
        });
        let pages: Vec<_> = pages.collect();
        for (index, windows) in pages.iter().enumerate() {
            let next = pages.get(index + 1).map(Vec::as_slice);
            let (windows, button) = match (windows.as_slice(), next) {
                ([first, second], _) => ([*first, *second], Button::SplitApart),
                ([window], Some([next])) => ([*window, *next], Button::PairWithNext),
                _ => continue,
            };
            let Some((page, clip)) = self.overview.place_in_row(index) else {
                continue;
            };
            let Some(label) = labels.get(&Named::Button(button)) else {
                continue;
            };
            let size = label.size.to_f64();
            let mut corner = page.loc;
            corner.x += (page.size.w - size.w) / 2.0;
            corner.y += page.size.h + style.room() + GAP;
            shown.push(Shown {
                button,
                windows: windows.map(Window::clone),
                place: Rectangle::new(corner, size),
                clip,
            });
        }
        shown
    }
}

impl App {
    /// Do what the button at this point of a screen is for. Returns false if there is none.
    pub fn tap_overview_button(&mut self, id: MonitorId, point: Point<f64, Logical>) -> bool {
        let now = self.now();
        let Some(monitor) = self.monitors.get_mut(id) else {
            return false;
        };
        let buttons = monitor.overview_buttons(&self.settings.config.overview, &self.labels);
        let mut buttons = buttons.into_iter();
        let tapped = buttons.find(|b| b.place.contains(point) && b.clip.contains(point));
        let Some(Shown {
            button,
            windows: [first, second],
            ..
        }) = tapped
        else {
            return false;
        };
        match button {
            Button::PairWithNext => {
                monitor.strip.pair(&first, &second, now);
            }
            Button::SplitApart => {
                // The first one stays where it is.
                monitor.strip.focus(&first, now);
                monitor.strip.toggle_split(now);
            }
        }
        monitor.needs_redraw = true;
        true
    }
}
