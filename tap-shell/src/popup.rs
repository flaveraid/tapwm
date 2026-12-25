//! The surfaces for a menu, and invisible ones that catch touches elsewhere.

use std::error::Error;

use wayland_client::{
    protocol::{wl_buffer::WlBuffer, wl_output::WlOutput, wl_surface::WlSurface},
    QueueHandle,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor as Edge, ZwlrLayerSurfaceV1},
};

use crate::{
    buffers::Buffers,
    draw::{Canvas, Labels},
    map::SIDE,
    sheet::Sheet,
    view::Part,
    wayland::{Globals, State},
};

/// Where a menu goes, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    /// Its middle, or its right end.
    pub x: f64,
    pub is_end: bool,
    /// How far it is above the space that the bar keeps free.
    pub above: f64,
    /// It was opened with the mouse, which does not need as much space.
    pub mouse: bool,
}

/// An invisible surface for touches.
pub struct Cover {
    pub surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    buffer: WlBuffer,
}

impl Cover {
    /// `zone` and `below` are the exclusive zone and the space that it leaves at the bottom.
    pub fn new(
        (layer, name, part): (Layer, &str, Part),
        (output, id): (&WlOutput, u32),
        (zone, below): (i32, i32),
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<Self, Box<dyn Error>> {
        let (_, buffer) = globals.new_buffer((1, 1), qh, id)?;
        let surface = globals.compositor.create_surface(qh, ());
        let shell = &globals.layer_shell;
        let name = name.to_string();
        let layer = shell.get_layer_surface(&surface, Some(output), layer, name, qh, (id, part));
        layer.set_anchor(Edge::all());
        layer.set_exclusive_zone(zone);
        layer.set_margin(0, 0, below, 0);
        surface.commit();
        Ok(Self {
            viewport: globals.viewporter.get_viewport(&surface, qh, ()),
            surface,
            layer,
            buffer,
        })
    }

    pub fn configured(&self, serial: u32, width: u32, height: u32) {
        self.layer.ack_configure(serial);
        if width > 0 && height > 0 {
            self.viewport.set_destination(width as i32, height as i32);
            self.surface.attach(Some(&self.buffer), 0, 0);
            self.surface.damage_buffer(0, 0, 1, 1);
            self.surface.commit();
        }
    }

    pub fn destroy(&self) {
        self.viewport.destroy();
        self.layer.destroy();
        self.surface.destroy();
        self.buffer.destroy();
    }
}

/// The menu of a window.
pub struct Popup {
    pub window: u32,
    /// The tray icon that it is from.
    pub key: Option<String>,
    pub sheet: Sheet,
    anchor: Anchor,
    /// Of the screen.
    width: f64,
    cover: Cover,
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    /// What was asked for last, and whether the compositor has agreed to any size.
    size: Option<(u32, u32)>,
    configured: bool,
    canvas: Option<Canvas>,
    pub buffers: Buffers,
    pub needs_draw: bool,
    pub frame_pending: bool,
}

impl Popup {
    pub fn new(
        window: u32,
        key: Option<String>,
        sheet: Sheet,
        anchor: Anchor,
        (output, id, width): (&WlOutput, u32, f64),
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<Self, Box<dyn Error>> {
        // Over the bar as well.
        let about = (Layer::Overlay, "tap-shell-menu-cover", Part::MenuCover);
        let cover = Cover::new(about, (output, id), (-1, 0), globals, qh)?;
        let surface = globals.compositor.create_surface(qh, ());
        let layer = globals.layer_shell.get_layer_surface(
            &surface,
            Some(output),
            Layer::Overlay,
            "tap-shell-menu".into(),
            qh,
            (id, Part::Menu),
        );
        layer.set_anchor(Edge::Bottom | Edge::Left);
        Ok(Self {
            window,
            key,
            sheet,
            anchor,
            width,
            cover,
            surface,
            layer,
            size: None,
            configured: false,
            canvas: None,
            buffers: Buffers::default(),
            needs_draw: true,
            frame_pending: false,
        })
    }

    pub fn part(&self, surface: &WlSurface) -> Option<Part> {
        if self.surface == *surface {
            Some(Part::Menu)
        } else {
            (self.cover.surface == *surface).then_some(Part::MenuCover)
        }
    }

    pub fn configured(&mut self, part: Part, serial: u32, width: u32, height: u32) {
        if part == Part::MenuCover {
            return self.cover.configured(serial, width, height);
        }
        self.layer.ack_configure(serial);
        self.configured = true;
        self.needs_draw = true;
    }

    /// There is something else in it.
    pub fn resized(&mut self) {
        self.canvas = None;
        self.size = None;
        self.needs_draw = true;
    }

    pub fn draw(
        &mut self,
        labels: &mut Labels,
        scale: u32,
        id: u32,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        if !self.needs_draw || self.frame_pending {
            return Ok(());
        }
        let size = match self.size {
            Some(size) => size,
            None => {
                let width = labels.sheet_width(&self.sheet, scale);
                let size = (width as u32, self.sheet.height().ceil() as u32);
                let most = (self.width - width - SIDE).max(SIDE);
                let share = if self.anchor.is_end { 1.0 } else { 0.5 };
                let left = (self.anchor.x - width * share).clamp(SIDE, most);
                self.layer.set_size(size.0, size.1);
                self.layer
                    .set_margin(0, 0, self.anchor.above as i32, left as i32);
                self.size = Some(size);
                size
            }
        };
        if !self.configured {
            // It has to agree before there can be a picture.
            self.needs_draw = false;
            self.surface.commit();
            return Ok(());
        }
        if self.canvas.is_none() {
            self.canvas = Canvas::new(size.0.into(), size.1.into(), scale);
        }
        let Some(canvas) = &mut self.canvas else {
            return Ok(());
        };
        let Some(index) = self.buffers.free(canvas.size(), id, globals, qh)? else {
            // Try again when the compositor returns one.
            return Ok(());
        };
        self.needs_draw = false;
        let changed = canvas.sheet(labels, &self.sheet);
        let buffer = self.buffers.write(index, canvas, changed)?;
        let (width, height) = canvas.size();
        self.surface.set_buffer_scale(scale as i32);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface
            .damage_buffer(0, 0, width as i32, height as i32);
        self.surface.frame(qh, (id, Part::Menu));
        self.surface.commit();
        self.frame_pending = true;
        Ok(())
    }

    pub fn destroy(&self) {
        self.cover.destroy();
        self.layer.destroy();
        self.surface.destroy();
        self.buffers.destroy();
    }
}
