//! Shows a menu, for a window or a tray icon without one.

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
    sheet::Sheet,
    view::Part,
    wayland::{Globals, State},
};

/// The edge that a menu goes by, and how far away from that it begins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Side {
    /// Above the space that the bar keeps free.
    Above(f64),
    /// Below the upper edge of the screen.
    Below(f64),
}

/// Where a menu goes, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    /// Its middle, or its right end.
    pub x: f64,
    pub is_end: bool,
    pub side: Side,
    /// It was opened with the mouse, which does not need as much space.
    pub mouse: bool,
}

pub struct Popup {
    /// `None` for an app without a window.
    pub window: Option<u32>,
    /// The tray icon that it is from.
    pub key: Option<String>,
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
        window: Option<u32>,
        key: Option<String>,
        sheet: Sheet,
        anchor: Anchor,
        (screen, width): (Screen, f64),
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Self {
        // Over the bar as well.
        let about = (Layer::Overlay, "tap-shell-menu-cover", Part::MenuCover);
        let cover = Cover::new(about, screen, (-1, 0), globals, qh);
        let about = (Layer::Overlay, "tap-shell-menu", Part::Menu);
        let edge = match anchor.side {
            Side::Above(_) => Edge::Bottom,
            Side::Below(_) => Edge::Top,
        };
        let card = Card::new(about, screen, edge | Edge::Left, globals, qh);
        if edge == Edge::Top {
            card.layer.set_exclusive_zone(-1);
        }
        Self {
            window,
            key,
            sheet,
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

    /// There is something else in it.
    pub fn resized(&mut self) {
        self.is_placed = false;
        self.card.needs_draw = true;
    }

    pub fn draw(
        &mut self,
        labels: &mut Labels,
        scale: u32,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        let _span = tap_profile::span("menu");
        self.cover.draw(globals, qh)?;
        if !self.is_placed {
            self.is_placed = true;
            let width = labels.sheet_width(&self.sheet, scale);
            let most = (self.width - width - SIDE).max(SIDE);
            let share = if self.anchor.is_end { 1.0 } else { 0.5 };
            let left = (self.anchor.x - width * share).clamp(SIDE, most);
            let margins = match self.anchor.side {
                Side::Above(bottom) => [0, 0, bottom as i32, left as i32],
                Side::Below(top) => [top as i32, 0, 0, left as i32],
            };
            self.card.place((width, self.sheet.height()), margins);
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
