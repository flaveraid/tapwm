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
    bands::{Bands, List, Row},
    card::Card,
    draw::{Canvas, Labels, PATIENCE},
    finder::{Act, Finder, Found, Key},
    home::{Home, What},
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
    /// The lists are on top of that: one Bands per visible Apps widget, plus search results.
    lists: Vec<(u32, Bands<What>)>,
    found: Bands<Found>,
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
            lists: Vec::new(),
            found: Bands::default(),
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

    /// Paint everything anew, because the settings changed.
    pub fn restyle(&mut self) {
        for (_, list) in &mut self.lists {
            list.forget();
        }
        self.found.forget();
        self.card.needs_draw = true;
    }

    /// Whether `rest` has anything to free.
    pub fn has_canvas(&self) -> bool {
        let on_lists = self.lists.iter().any(|(_, list)| list.has_canvas());
        self.card.has_canvas() || on_lists || self.found.has_canvas()
    }

    /// Free memory until something happens again.
    pub fn rest(&mut self) {
        self.card.rest();
        for (_, list) in &mut self.lists {
            list.rest();
        }
        self.found.rest();
    }

    pub fn buffer_released(&mut self, buffer: &WlBuffer) {
        self.card.buffer_released(buffer);
        for (_, list) in &mut self.lists {
            list.buffer_released(buffer);
        }
        self.found.buffer_released(buffer);
    }

    /// Whether a finger or the mouse holds something of it.
    pub fn is_touched(&self) -> bool {
        self.finder.is_touched() || self.home.as_ref().is_some_and(Home::is_touched)
    }

    /// Nobody sees Home any more.
    pub fn left(&mut self, recent: Vec<String>) {
        self.start_over(recent);
        self.home.iter_mut().for_each(Home::start_over);
        self.card.needs_draw = true;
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
            // Without all icons, it would have to be painted again.
            self.card.prepare();
            return Ok(());
        }
        if !self.card.is_ready() {
            return Ok(());
        }
        if self.card.needs_draw {
            if self.shown().is_some() {
                self.draw_home(labels, globals, qh)?;
            } else {
                self.draw_search(labels, globals, qh)?;
            }
        }
        // The lists may have moved, or the whole surface.
        self.card.follow(qh);
        Ok(())
    }

    /// Go on with the icons of Home for a moment. Returns whether all are there.
    fn has_icons(&self, labels: &mut Labels) -> bool {
        self.shown().is_none_or(|home| {
            let size = home.sizes().icon;
            labels.prepare_listed(&home.apps, size, self.scale, PATIENCE)
        })
    }

    fn draw_search(
        &mut self,
        labels: &mut Labels,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        let _span = tap_profile::span("search");
        let finder = &self.finder;
        let places = finder.places();
        let draw = |canvas: &mut Canvas| canvas.finder(labels, finder, &places);
        if !self.card.describe(self.scale, globals, qh, draw)? {
            return Ok(());
        }
        let mut is_new = false;
        for (_, list) in &mut self.lists {
            is_new |= list.hide();
        }
        let list = List {
            area: places.list,
            scroll: finder.scroll(),
            rows: &finder.rows(&places),
            version: finder.version(),
            is_moving: finder.moves(),
        };
        let mut patience = Some(PATIENCE);
        let on = (&self.card.surface, self.scale, self.view);
        let paint = |canvas: &mut Canvas, rows: &[Row<Found>], top: f64| {
            canvas.found_rows(labels, finder, (rows, top), &mut patience)
        };
        let shown = self.found.show(&list, on, globals, qh, paint)?;
        // The rest of the icons comes with the next frame.
        if is_new || shown.is_new || shown.is_partial {
            self.card.go_on();
        }
        self.card.needs_draw = shown.is_partial;
        self.card.show(globals, qh)?;
        Ok(())
    }

    fn draw_home(
        &mut self,
        labels: &mut Labels,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        let Some(home) = &self.home else {
            return Ok(());
        };
        let _span = tap_profile::span("home");
        let places = home.places();
        let is_covered = home.is_covered();
        let mut is_partial = false;
        let draw = |canvas: &mut Canvas| is_partial = !canvas.home(labels, home, &places);
        if !self.card.describe(self.scale, globals, qh, draw)? {
            return Ok(());
        }
        let mut patience = Some(PATIENCE);
        let mut is_new = self.found.hide();

        // Remove bands for widgets that no longer exist.
        self.lists.retain(|(id, bands)| {
            let keep = places.lists.iter().any(|l| l.widget == *id);
            if !keep {
                bands.destroy();
                is_new = true;
            }
            keep
        });

        for list_layout in &places.lists {
            let wid = list_layout.widget;
            let pos = match self.lists.iter().position(|(id, _)| *id == wid) {
                Some(idx) => idx,
                None => {
                    self.lists.push((wid, Bands::default()));
                    self.lists.len() - 1
                }
            };
            let bands = &mut self.lists[pos].1;
            if is_covered || list_layout.list.h < 1.0 {
                is_new |= bands.hide();
                continue;
            }
            let list = List {
                area: list_layout.list,
                scroll: home.scroll_of(wid),
                rows: &list_layout.rows,
                version: home.version_of(wid),
                is_moving: home.moves_widget(wid),
            };
            let on = (&self.card.surface, self.scale, self.view);
            let paint = |canvas: &mut Canvas, rows: &[Row<What>], top: f64| {
                canvas.rows(labels, home, list_layout, (rows, top), &mut patience)
            };
            let shown = bands.show(&list, on, globals, qh, paint)?;
            is_partial |= shown.is_partial;
            is_new |= shown.is_new;
        }

        // The rest of the icons comes with the next frame.
        if is_new || is_partial {
            self.card.go_on();
        }
        self.card.needs_draw = is_partial;
        self.card.show(globals, qh)?;
        Ok(())
    }

    pub fn destroy(&self) {
        for (_, list) in &self.lists {
            list.destroy();
        }
        self.found.destroy();
        self.card.destroy();
    }
}
