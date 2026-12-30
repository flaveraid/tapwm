//! The surface with the apps to start: Home after the last window, or the search over the
//! windows.

use std::{error::Error, time::Duration};

use wayland_client::{
    protocol::{wl_buffer::WlBuffer, wl_output::WlOutput},
    QueueHandle,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor as Edge, KeyboardInteractivity},
};

use crate::{
    card::Card,
    draw::{Canvas, Labels, PATIENCE},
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
    /// Something of it can be seen.
    pub is_in_sight: bool,
    /// Nobody waits for the icons, but they are not all there yet.
    is_preparing: bool,
    ticked: Duration,
}

impl Page {
    pub fn new(
        (view, output, scale): (u32, &WlOutput, u32),
        (finder, home): (Finder, Option<Home>),
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Self {
        // tapwm marks the empty-page surface via set_surface_role and gives it the keyboard.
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
            is_in_sight: true,
            is_preparing: false,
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

    /// It goes to the middle of a screen of this width. tapwm moves Home along with the windows.
    pub fn place(&mut self, screen: f64, below: f64) {
        let (width, height) = match self.shown() {
            Some(home) => home.size(),
            None => (self.finder.width(), self.finder.height()),
        };
        let left = ((screen - width) / 2.0).round() as i32;
        let bottom = (BELOW + below).round() as i32;
        self.card.place((width, height), [0, 0, bottom, left]);
    }

    pub fn restyle(&mut self) {
        self.card.needs_draw = true;
    }

    pub fn has_canvas(&self) -> bool {
        self.card.has_canvas()
    }

    pub fn rest(&mut self) {
        self.card.rest();
    }

    pub fn buffer_released(&mut self, buffer: &WlBuffer) {
        self.card.buffer_released(buffer);
    }

    pub fn is_touched(&self) -> bool {
        self.finder.is_touched() || self.home.as_ref().is_some_and(Home::is_touched)
    }

    /// Nobody sees Home any more.
    pub fn left(&mut self, recent: Vec<String>) {
        self.start_over(recent);
        if let Some(home) = &mut self.home {
            home.start_over();
        }
        self.card.needs_draw = true;
    }

    pub fn is_moving(&self) -> bool {
        self.shown()
            .map_or(self.finder.is_coasting(), Home::is_coasting)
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
        self.shown_mut()
            .map(|home| home.second_button(pos))
            .unwrap_or_default()
    }

    pub fn wheel(&mut self, way: f64) -> Vec<Act> {
        match self.shown_mut() {
            Some(home) => home.wheel(way),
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
        if !text.is_empty() {
            self.is_search = true;
        }
        self.finder.draft = text.into();
    }

    /// When something happens by itself.
    pub fn deadline(&self) -> Option<Duration> {
        if self.is_preparing {
            return Some(Duration::ZERO);
        }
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
            // Also after a step that is too small to see.
            self.card.go_on();
        }
        self.ticked = now;
        self.is_preparing = !self.is_in_sight && !self.has_icons(labels);
        if self.is_preparing || !self.card.is_configured() {
            self.card.prepare();
            return Ok(());
        }
        if !self.card.is_ready() {
            return Ok(());
        }
        if self.card.needs_draw {
            let mut is_partial = false;
            let painted = if let Some(home) = &self.home.as_ref().filter(|_| !self.is_search) {
                let places = home.places();
                let draw = |canvas: &mut Canvas| is_partial = !canvas.home(labels, home, &places);
                self.card.describe(self.scale, globals, qh, draw)?
            } else {
                let finder = &self.finder;
                let places = finder.places();
                let draw =
                    |canvas: &mut Canvas| is_partial = !canvas.finder(labels, finder, &places);
                self.card.describe(self.scale, globals, qh, draw)?
            };
            if !painted {
                return Ok(());
            }
            if is_partial {
                self.card.go_on();
            }
            self.card.needs_draw = is_partial;
            self.card.show(globals, qh)?;
        }
        self.card.follow(qh);
        Ok(())
    }

    fn has_icons(&self, labels: &mut Labels) -> bool {
        self.shown().is_none_or(|home| {
            let size = home.sizes().icon;
            labels.prepare_listed(&home.apps, size, self.scale, PATIENCE)
        })
    }

    pub fn destroy(&self) {
        self.card.destroy();
    }
}
