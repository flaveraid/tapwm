//! The surface with the apps to start: Home after the last window, or the search over the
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
    finder::{Act, Finder, Key},
    home::Home,
    view::Part,
    wayland::{Globals, State},
};

/// Space below it.
pub const BELOW: f64 = 12.0;

pub struct Page {
    /// The screen that it is on.
    pub view: u32,
    pub scale: u32,
    /// The search.
    pub finder: Finder,
    /// What shows as long as nobody searches there.
    pub home: Option<Home>,
    is_search: bool,
    pub card: Card,
    ticked: Duration,
}

impl Page {
    pub fn new(
        (view, output, scale): (u32, &WlOutput, u32),
        (finder, home): (Finder, Option<Home>),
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
            home,
            is_search: false,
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
        let (width, height) = match self.shown() {
            Some(home) => home.size(),
            None => (self.finder.width(), self.finder.height()),
        };
        let left = (middle - width / 2.0).round() as i32;
        let bottom = (BELOW + lift).round() as i32;
        self.card.place((width, height), [0, 0, bottom, left]);
    }

    pub fn is_moving(&self) -> bool {
        let is_coasting = self.shown().map(Home::is_coasting);
        is_coasting.unwrap_or(self.finder.is_coasting())
    }

    // ---- Home or the search ----

    fn shown(&self) -> Option<&Home> {
        self.home.as_ref().filter(|_| !self.is_search)
    }

    fn shown_mut(&mut self) -> Option<&mut Home> {
        self.home.as_mut().filter(|_| !self.is_search)
    }

    /// Show the search instead of Home.
    pub fn search(&mut self) {
        self.is_search = true;
        self.card.needs_draw = true;
    }

    /// Something was chosen, or the search is over.
    pub fn start_over(&mut self, recent: Vec<String>) {
        self.finder.start_over(recent);
        self.is_search = false;
    }

    /// The sizes of the icons in the lists.
    pub fn icon_sizes(&self) -> Vec<f64> {
        let home = self.home.as_ref().map(|home| home.sizes().icon);
        home.into_iter().chain([self.finder.sizes().icon]).collect()
    }

    pub fn down(&mut self, id: i32, pos: (f64, f64), at: f64, now: Duration) -> Vec<Act> {
        match self.shown_mut() {
            Some(home) => home.down(id, pos, at, now),
            None => self.finder.down(id, pos, at),
        }
    }

    pub fn motion(&mut self, id: i32, pos: (f64, f64), at: f64) -> Vec<Act> {
        match self.shown_mut() {
            Some(home) => home.motion(id, pos, at),
            None => self.finder.motion(id, pos, at),
        }
    }

    pub fn up(&mut self, id: i32, at: f64) -> Vec<Act> {
        match self.shown_mut() {
            Some(home) => home.up(id, at),
            None => self.finder.up(id, at),
        }
    }

    pub fn cancel(&mut self) -> Vec<Act> {
        match self.shown_mut() {
            Some(home) => home.cancel(),
            None => self.finder.cancel(),
        }
    }

    pub fn point(&mut self, pos: Option<(f64, f64)>) -> Vec<Act> {
        match self.shown_mut() {
            Some(home) => home.point(pos),
            None => self.finder.point(pos),
        }
    }

    pub fn second_button(&mut self, pos: (f64, f64)) -> Vec<Act> {
        let home = self.shown_mut();
        home.map(|home| home.second_button(pos)).unwrap_or_default()
    }

    pub fn wheel(&mut self, way: f64, pos: (f64, f64)) -> Vec<Act> {
        match self.shown_mut() {
            Some(home) => home.wheel(way, pos),
            None => self.finder.wheel(way),
        }
    }

    pub fn key(&mut self, key: Key) -> Vec<Act> {
        if let Some(home) = self.shown_mut() {
            if home.popup().is_some() {
                return home.key(key);
            }
            if key == Key::Escape {
                return Vec::new();
            }
            // Whoever types is looking for something.
            self.search();
        }
        self.finder.key(key)
    }

    /// What an input method has not decided on yet.
    pub fn draft(&mut self, text: &str) {
        let is_naming = self.shown().is_some_and(Home::is_naming);
        if !text.is_empty() && !is_naming {
            self.is_search = true;
        }
        self.finder.draft = text.into();
    }

    /// When something happens by itself.
    pub fn deadline(&self) -> Option<Duration> {
        self.shown()?.deadline()
    }

    pub fn draw(
        &mut self,
        now: Duration,
        labels: &mut Labels,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        if self.is_moving() && self.card.is_ready() {
            let passed = now.saturating_sub(self.ticked);
            match self.shown_mut() {
                Some(home) => home.coast(passed),
                None => self.finder.coast(passed),
            }
            self.card.needs_draw = true;
        }
        self.ticked = now;
        let finder = &self.finder;
        let home = self.home.as_ref().filter(|_| !self.is_search);
        let mut is_whole = true;
        let paint = |canvas: &mut Canvas| {
            let (rows, is_done) = match home {
                Some(home) => canvas.home(labels, home, &home.places()),
                None => canvas.finder(labels, finder, &finder.places()),
            };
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
