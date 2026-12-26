//! Surfaces that show for a while over the rest, and invisible ones that catch touches.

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
    draw::{Canvas, Rows},
    view::Part,
    wayland::{Globals, State},
};

/// The screen that something is on, and what the registry calls it.
pub type Screen<'a> = (&'a WlOutput, u32);
/// What a surface is, and what tapwm knows it by.
pub type About<'a> = (Layer, &'a str, Part);

/// Fills all that it can with one color, which is black and can be see-through.
pub struct Cover {
    pub surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    pub buffers: Buffers,
    id: u32,
    /// How dark it is.
    shade: f64,
    is_shown: bool,
    configured: bool,
}

impl Cover {
    /// `zone` and `below` are the exclusive zone and the space that it leaves at the bottom.
    pub fn new(
        (layer, name, part): About,
        (output, id): Screen,
        (zone, below): (i32, i32),
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Self {
        let surface = globals.compositor.create_surface(qh, ());
        let shell = &globals.layer_shell;
        let name = name.to_string();
        let layer = shell.get_layer_surface(&surface, Some(output), layer, name, qh, (id, part));
        layer.set_anchor(Edge::all());
        layer.set_exclusive_zone(zone);
        layer.set_margin(0, 0, below, 0);
        surface.commit();
        Self {
            viewport: globals.viewporter.get_viewport(&surface, qh, ()),
            surface,
            layer,
            buffers: Buffers::default(),
            id,
            shade: 0.0,
            is_shown: false,
            configured: false,
        }
    }

    pub fn configured(&mut self, serial: u32, width: u32, height: u32) {
        self.layer.ack_configure(serial);
        if width > 0 && height > 0 {
            self.viewport.set_destination(width as i32, height as i32);
            self.configured = true;
            self.is_shown = false;
        }
    }

    /// Whether it leaves out what others reserve, which it does with 0 and not with -1.
    pub fn set_zone(&mut self, zone: i32) {
        self.layer.set_exclusive_zone(zone);
        self.surface.commit();
    }

    pub fn set_shade(&mut self, shade: f64) {
        self.is_shown &= (shade - self.shade).abs() < 0.004;
        if !self.is_shown {
            self.shade = shade;
        }
    }

    pub fn draw(
        &mut self,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        if self.is_shown || !self.configured {
            return Ok(());
        }
        let (Some(index), Some(mut canvas)) = (
            self.buffers.free((1, 1), self.id, &globals.shm, qh)?,
            Canvas::new(1.0, 1.0, 1),
        ) else {
            return Ok(());
        };
        let rows = canvas.shade(self.shade);
        let buffer = self.buffers.write(index, &canvas, rows)?;
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, 1, 1);
        self.surface.commit();
        self.is_shown = true;
        Ok(())
    }

    pub fn destroy(&self) {
        self.viewport.destroy();
        self.layer.destroy();
        self.surface.destroy();
        self.buffers.destroy();
    }
}

/// Distances from the top, right, bottom and left.
pub type Margins = [i32; 4];

/// A surface that is as large as what it shows.
pub struct Card {
    pub surface: WlSurface,
    pub layer: ZwlrLayerSurfaceV1,
    id: u32,
    part: Part,
    size: Option<(u32, u32)>,
    margins: Margins,
    /// It has a new place or size that the compositor does not know yet.
    moved: bool,
    configured: bool,
    canvas: Option<Canvas>,
    /// What the picture was painted for.
    scale: u32,
    buffers: Buffers,
    pub needs_draw: bool,
    frame_pending: bool,
}

impl Card {
    /// It shows after a call of `place`.
    pub fn new(
        (layer, name, part): About,
        (output, id): Screen,
        edges: Edge,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Self {
        let surface = globals.compositor.create_surface(qh, ());
        let shell = &globals.layer_shell;
        let name = name.to_string();
        let layer = shell.get_layer_surface(&surface, Some(output), layer, name, qh, (id, part));
        layer.set_anchor(edges);
        Self {
            surface,
            layer,
            id,
            part,
            size: None,
            margins: [0; 4],
            moved: false,
            configured: false,
            canvas: None,
            scale: 0,
            buffers: Buffers::default(),
            needs_draw: true,
            frame_pending: false,
        }
    }

    pub fn configured(&mut self, serial: u32) {
        self.layer.ack_configure(serial);
        self.configured = true;
    }

    pub fn place(&mut self, (width, height): (f64, f64), margins: Margins) {
        let size = Some((width.ceil().max(1.0) as u32, height.ceil().max(1.0) as u32));
        if let Some((width, height)) = size.filter(|_| size != self.size) {
            self.layer.set_size(width, height);
            self.size = size;
            self.canvas = None;
            self.needs_draw = true;
            self.moved = true;
        }
        if margins != self.margins {
            let [top, right, bottom, left] = margins;
            self.layer.set_margin(top, right, bottom, left);
            self.margins = margins;
            self.moved = true;
        }
    }

    /// Its size in logical pixels.
    pub fn size(&self) -> (f64, f64) {
        let (width, height) = self.size.unwrap_or_default();
        (width.into(), height.into())
    }

    pub fn frame_done(&mut self) {
        self.frame_pending = false;
    }

    pub fn buffer_released(&mut self, buffer: &WlBuffer) {
        self.buffers.released(buffer);
    }

    /// The compositor knows the surface.
    pub fn is_configured(&self) -> bool {
        self.configured
    }

    /// The compositor has shown the last picture.
    pub fn is_ready(&self) -> bool {
        self.configured && !self.frame_pending
    }

    /// Free the memory for painting until there is something new to paint.
    pub fn rest(&mut self) {
        self.canvas = None;
        self.buffers.keep_last();
    }

    pub fn has_canvas(&self) -> bool {
        self.canvas.is_some()
    }

    /// Whether there is memory for a new picture. If not, the compositor returns some later.
    pub fn can_paint(
        &mut self,
        scale: u32,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<bool, Box<dyn Error>> {
        let (width, height) = self.size.unwrap_or_default();
        let size = (width * scale, height * scale);
        let free = self.buffers.free(size, self.id, &globals.shm, qh)?;
        Ok(free.is_some())
    }

    /// Have another frame, even if this one is as the last.
    pub fn go_on(&mut self) {
        self.moved = true;
    }

    /// Agree on a size before there is a picture.
    pub fn prepare(&mut self) {
        if !self.configured && std::mem::take(&mut self.moved) {
            self.surface.commit();
        }
    }

    /// Show what is new, with `paint` for the picture, if the compositor is ready for that.
    pub fn draw(
        &mut self,
        scale: u32,
        globals: &Globals,
        qh: &QueueHandle<State>,
        paint: impl FnOnce(&mut Canvas) -> Rows,
    ) -> Result<(), Box<dyn Error>> {
        let Some((width, height)) = self.size.filter(|_| !self.frame_pending) else {
            return Ok(());
        };
        if !self.configured {
            // It has to agree before there can be a picture.
            self.prepare();
            return Ok(());
        }
        let is_scaled = self.scale == scale;
        if self.needs_draw || !is_scaled {
            if !is_scaled || self.canvas.is_none() {
                self.canvas = Canvas::new(width.into(), height.into(), scale);
                self.scale = scale;
                self.needs_draw = true;
            }
            let Some(canvas) = &mut self.canvas else {
                return Ok(());
            };
            let Some(index) = self
                .buffers
                .free(canvas.size(), self.id, &globals.shm, qh)?
            else {
                // Try again when the compositor returns one.
                return Ok(());
            };
            let changed = paint(canvas);
            let buffer = self.buffers.write(index, canvas, changed)?;
            let (width, height) = canvas.size();
            self.surface.set_buffer_scale(scale as i32);
            self.surface.attach(Some(&buffer), 0, 0);
            self.surface
                .damage_buffer(0, 0, width as i32, height as i32);
            self.needs_draw = false;
            self.moved = true;
        }
        self.follow(qh);
        Ok(())
    }

    /// Have the last picture in a new place, or with other surfaces on it.
    pub fn follow(&mut self, qh: &QueueHandle<State>) {
        if self.is_ready() && std::mem::take(&mut self.moved) {
            self.surface.frame(qh, (self.id, self.part));
            self.surface.commit();
            self.frame_pending = true;
        }
    }

    pub fn destroy(&self) {
        self.layer.destroy();
        self.surface.destroy();
        self.buffers.destroy();
    }
}
