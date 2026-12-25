//! The surface with the apps to start: on the empty screen after the last window, or over the
//! windows.

use std::{error::Error, time::Duration};

use wayland_client::{protocol::wl_output::WlOutput, QueueHandle};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor as Edge, KeyboardInteractivity},
};

use crate::{
    card::Card,
    draw::{Canvas, Labels},
    finder::Finder,
    view::Part,
    wayland::{Globals, State},
};

/// Space below it.
const BELOW: f64 = 12.0;

pub struct Page {
    /// The screen that it is on.
    pub view: u32,
    pub scale: u32,
    pub finder: Finder,
    pub card: Card,
    ticked: Duration,
}

impl Page {
    pub fn new(
        (view, output, scale): (u32, &WlOutput, u32),
        finder: Finder,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Self {
        // tapwm knows the first one by its name, and gives it the keyboard.
        let (about, keyboard) = if finder.is_over {
            let about = (Layer::Top, "tap-shell-search", Part::Finder);
            (about, KeyboardInteractivity::Exclusive)
        } else {
            let about = (Layer::Bottom, "tap-shell-new", Part::New);
            (about, KeyboardInteractivity::OnDemand)
        };
        let edges = Edge::Bottom | Edge::Left;
        let card = Card::new(about, (output, view), edges, globals, qh);
        card.layer.set_keyboard_interactivity(keyboard);
        // tapwm says how much space there is, with the on-screen keyboard as well.
        card.layer.set_exclusive_zone(-1);
        Self {
            view,
            scale,
            finder,
            card,
            ticked: Duration::ZERO,
        }
    }

    pub fn part(&self) -> Part {
        if self.finder.is_over {
            Part::Finder
        } else {
            Part::New
        }
    }

    /// `middle` is where that of the page is on the screen, and `lift` how far its
    /// end is from that of the screen.
    pub fn place(&mut self, middle: f64, lift: f64) {
        let (width, height) = (self.finder.width(), self.finder.height());
        let left = (middle - width / 2.0).round() as i32;
        let bottom = (BELOW + lift).round() as i32;
        self.card.place((width, height), [0, 0, bottom, left]);
    }

    pub fn is_moving(&self) -> bool {
        self.finder.is_coasting()
    }

    pub fn draw(
        &mut self,
        now: Duration,
        labels: &mut Labels,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        if self.finder.is_coasting() && self.card.is_ready() {
            self.finder.coast(now.saturating_sub(self.ticked));
            self.card.needs_draw = true;
        }
        self.ticked = now;
        let finder = &self.finder;
        let mut is_whole = true;
        let paint = |canvas: &mut Canvas| {
            let (rows, is_done) = canvas.finder(labels, finder, &finder.places());
            is_whole = is_done;
            rows
        };
        self.card.draw(self.scale, globals, qh, paint)?;
        // The rest of the icons comes with the next frame.
        self.card.needs_draw |= !is_whole;
        Ok(())
    }

    pub fn destroy(&self) {
        self.card.destroy();
    }
}
