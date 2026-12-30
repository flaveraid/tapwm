//! Shows the menu of a window.

use std::error::Error;

use wayland_client::{
    protocol::{wl_buffer::WlBuffer, wl_surface::WlSurface},
    QueueHandle,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::Anchor as Edge,
};

use crate::{
    card::{Card, Cover, Screen},
    draw::Labels,
    map::SIDE,
    sheet::{self, Sheet},
    view::Part,
    wayland::{Globals, State},
};

/// Where a menu goes, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    /// Its middle.
    pub x: f64,
    /// Its lower end, above the space that the bar keeps free.
    pub bottom: f64,
}

pub struct Popup {
    pub window: u32,
    pub sheet: Sheet,
    anchor: Anchor,
    /// Of the screen.
    width: f64,
    cover: Cover,
    pub card: Card,
    is_placed: bool,
}

impl Popup {
    pub fn new(
        window: u32,
        anchor: Anchor,
        (screen, width): (Screen, f64),
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Self {
        // Over the bar as well.
        let about = (Layer::Overlay, "tap-shell-menu-cover", Part::MenuCover);
        let cover = Cover::new(about, screen, (-1, 0), globals, qh);
        let about = (Layer::Overlay, "tap-shell-menu", Part::Menu);
        let card = Card::new(about, screen, Edge::Bottom | Edge::Left, globals, qh);
        Self {
            window,
            sheet: Sheet::default(),
            anchor,
            width,
            cover,
            card,
            is_placed: false,
        }
    }

    pub fn part(&self, surface: &WlSurface) -> Option<Part> {
        if self.card.surface == *surface {
            Some(Part::Menu)
        } else {
            (self.cover.surface == *surface).then_some(Part::MenuCover)
        }
    }

    pub fn configured(&mut self, part: Part, serial: u32, width: u32, height: u32) {
        if part == Part::MenuCover {
            self.cover.configured(serial, width, height);
        } else {
            self.card.configured(serial);
        }
    }

    pub fn buffer_released(&mut self, buffer: &WlBuffer) {
        self.cover.buffers.released(buffer);
        self.card.buffer_released(buffer);
    }

    pub fn draw(
        &mut self,
        labels: &mut Labels,
        scale: u32,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        self.cover.draw(globals, qh)?;
        if !self.is_placed {
            self.is_placed = true;
            let width = labels.sheet_width(scale);
            let most = (self.width - width - SIDE).max(SIDE);
            let left = (self.anchor.x - width / 2.0).clamp(SIDE, most);
            let margins = [0, 0, self.anchor.bottom as i32, left as i32];
            self.card.place((width, sheet::HEIGHT), margins);
        }
        let sheet = &self.sheet;
        let paint = |canvas: &mut crate::draw::Canvas| canvas.sheet(labels, sheet);
        self.card.draw(scale, globals, qh, paint)
    }

    pub fn destroy(&self) {
        self.cover.destroy();
        self.card.destroy();
    }
}
