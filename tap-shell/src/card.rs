//! Surfaces that show for a while over the rest, and invisible ones that catch touches.

use std::error::Error;

use wayland_client::{
    protocol::{wl_buffer::WlBuffer, wl_output::WlOutput, wl_surface::WlSurface},
    QueueHandle,
};
use wayland_protocols::wp::{
    alpha_modifier::v1::client::wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1,
    viewporter::client::wp_viewport::WpViewport,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor as Edge, ZwlrLayerSurfaceV1},
};

use crate::{
    buffers::Buffers,
    draw::{Canvas, Damage},
    view::Part,
    wayland::{Globals, State},
};

/// The screen that something is on, and what the registry calls it.
pub type Screen<'a> = (&'a WlOutput, u32);
/// What a surface is, and what tapwm knows it by.
pub type About<'a> = (Layer, &'a str, Part);

struct FastCover {
    buffer: WlBuffer,
    alpha: WpAlphaModifierSurfaceV1,
    attached: bool,
}

/// Fills all that it can with one color, which is black and can be see-through.
pub struct Cover {
    pub surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    fast: Option<FastCover>,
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
        let fast = match (&globals.single_pixel, &globals.alpha_modifier) {
            (Some(single_pixel), Some(alpha_modifier)) => Some(FastCover {
                buffer: single_pixel.create_u32_rgba_buffer(0, 0, 0, u32::MAX, qh, id),
                alpha: alpha_modifier.get_surface(&surface, qh, ()),
                attached: false,
            }),
            _ => None,
        };
        Self {
            viewport: globals.viewporter.get_viewport(&surface, qh, ()),
            surface,
            layer,
            fast,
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
        if let Some(fast) = &mut self.fast {
            if !fast.attached {
                self.surface.attach(Some(&fast.buffer), 0, 0);
                self.surface.damage_buffer(0, 0, 1, 1);
                fast.attached = true;
            }
            let factor = (self.shade.clamp(0.0, 1.0) * f64::from(u32::MAX)).round() as u32;
            fast.alpha.set_multiplier(factor);
            self.surface.commit();
            self.is_shown = true;
            return Ok(());
        }
        let free = self.buffers.free((1, 1), self.id, &globals.shm, qh)?;
        let Some(index) = free else {
            return Ok(());
        };
        let mut canvas = Canvas::new(1.0, 1.0, 1);
        let rows = canvas.paint_anew(|canvas| canvas.shade(self.shade));
        let buffer = self.buffers.write(index, &canvas, &rows)?;
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, 1, 1);
        self.surface.commit();
        self.is_shown = true;
        Ok(())
    }

    pub fn destroy(&self) {
        if let Some(fast) = &self.fast {
            fast.alpha.destroy();
        }
        self.viewport.destroy();
        self.layer.destroy();
        self.surface.destroy();
        if let Some(fast) = &self.fast {
            fast.buffer.destroy();
        }
        self.buffers.destroy();
    }
}

/// Tell the compositor which 2D regions of a picture are new.
pub fn damage_rects(surface: &WlSurface, changed: &[Damage]) {
    for rect in changed {
        surface.damage_buffer(rect.x as i32, rect.y as i32, rect.w as i32, rect.h as i32);
    }
}

/// Optional GPU swapchain state for one surface (no-op when built without the `gpu` feature).
#[derive(Default)]
pub struct SurfaceGpu {
    #[cfg(feature = "gpu")]
    inner: crate::gpu::GpuSurface,
}

impl SurfaceGpu {
    pub fn released(&mut self, _buffer: &WlBuffer) {
        #[cfg(feature = "gpu")]
        self.inner.released(_buffer);
    }

    pub fn keep_last(&mut self) {
        #[cfg(feature = "gpu")]
        self.inner.keep_last();
    }

    pub fn has_buffers(&self) -> bool {
        #[cfg(feature = "gpu")]
        {
            self.inner.has_buffers()
        }
        #[cfg(not(feature = "gpu"))]
        {
            false
        }
    }

    pub fn destroy(&mut self) {
        #[cfg(feature = "gpu")]
        self.inner.destroy();
    }
}

/// Whether at least one buffer (GPU if active, otherwise SHM) is free for `size`.
pub fn has_free_buffer(
    buffers: &mut Buffers,
    gpu: &mut SurfaceGpu,
    size: (u32, u32),
    id: u32,
    globals: &Globals,
    qh: &QueueHandle<State>,
) -> Result<bool, Box<dyn Error>> {
    #[cfg(feature = "gpu")]
    if let Some(core) = globals.gpu_core() {
        match gpu.inner.acquire(&core, size, id, qh) {
            Ok(Some(_)) => return Ok(true),
            Ok(None) => return Ok(false),
            Err(err) => globals.disable_gpu(&err),
        }
    }
    let _ = gpu;
    Ok(buffers.free(size, id, &globals.shm, qh)?.is_some())
}

/// Render described steps with GPU when available (falling back cleanly to SHM) and attach to `surface`.
///
/// Returns `Ok(false)` when all swapchain buffers are still busy with the compositor.
#[allow(clippy::too_many_arguments)]
pub fn paint_and_attach(
    surface: &WlSurface,
    part: Part,
    id: u32,
    canvas: &mut Canvas,
    buffers: &mut Buffers,
    gpu: &mut SurfaceGpu,
    sent_scale: &mut Option<u32>,
    describe_time: std::time::Duration,
    globals: &Globals,
    qh: &QueueHandle<State>,
) -> Result<bool, Box<dyn Error>> {
    let size = canvas.size();
    let scale = canvas.scale();
    #[cfg(feature = "gpu")]
    if let Some(core) = globals.gpu_core() {
        match gpu.inner.acquire(&core, size, id, qh) {
            Ok(None) => return Ok(false),
            Ok(Some(index)) => {
                let t = crate::trace::start();
                let changed = canvas.described_damage();
                let coalesced = crate::gpu::coalesce_damage(&changed);
                match gpu
                    .inner
                    .render(&core, index, scale, &coalesced, canvas.described_steps())
                {
                    Ok((buffer, full_damage)) => {
                        canvas.accept_described();
                        let paint = crate::trace::elapsed(t);
                        let reported = if full_damage {
                            vec![Damage {
                                x: 0,
                                y: 0,
                                w: size.0,
                                h: size.1,
                            }]
                        } else {
                            coalesced
                        };
                        crate::trace::frame(
                            "gpu",
                            part,
                            size,
                            describe_time,
                            paint,
                            std::time::Duration::ZERO,
                            &reported,
                        );
                        if *sent_scale != Some(scale) {
                            surface.set_buffer_scale(scale as i32);
                            *sent_scale = Some(scale);
                        }
                        surface.attach(Some(&buffer), 0, 0);
                        damage_rects(surface, &reported);
                        return Ok(true);
                    }
                    Err(err) => globals.disable_gpu(&err),
                }
            }
            Err(err) => globals.disable_gpu(&err),
        }
    }
    let _ = gpu;
    let Some(index) = buffers.free(size, id, &globals.shm, qh)? else {
        return Ok(false);
    };
    let t = crate::trace::start();
    let changed = canvas.paint_damaged();
    let paint = crate::trace::elapsed(t);
    let t = crate::trace::start();
    let buffer = buffers.write_rects(index, canvas, &changed)?;
    let upload = crate::trace::elapsed(t);
    crate::trace::frame("shm", part, size, describe_time, paint, upload, &changed);
    if *sent_scale != Some(scale) {
        surface.set_buffer_scale(scale as i32);
        *sent_scale = Some(scale);
    }
    surface.attach(Some(&buffer), 0, 0);
    damage_rects(surface, &changed);
    Ok(true)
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
    sent_scale: Option<u32>,
    margins: Margins,
    /// It has a new place or size that the compositor does not know yet.
    moved: bool,
    configured: bool,
    canvas: Option<Canvas>,
    buffers: Buffers,
    gpu: SurfaceGpu,
    pub needs_draw: bool,
    /// The canvas has a picture that the compositor does not know yet.
    is_new: bool,
    frame_pending: bool,
    describe_time: std::time::Duration,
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
            sent_scale: None,
            margins: [0; 4],
            moved: false,
            configured: false,
            canvas: None,
            buffers: Buffers::default(),
            gpu: SurfaceGpu::default(),
            needs_draw: true,
            is_new: false,
            frame_pending: false,
            describe_time: std::time::Duration::ZERO,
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
        self.gpu.released(buffer);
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
        self.canvas.iter_mut().for_each(|canvas| canvas.rest());
        self.buffers.keep_last();
        self.gpu.keep_last();
    }

    pub fn has_canvas(&self) -> bool {
        self.gpu.has_buffers()
            || self
                .canvas
                .as_ref()
                .is_some_and(|canvas| canvas.has_pixels())
    }

    /// Describe the new picture. Returns whether it can be shown now. If not, the compositor
    /// still has all of the memory for that, and returns some later.
    pub fn describe(
        &mut self,
        scale: u32,
        globals: &Globals,
        qh: &QueueHandle<State>,
        draw: impl FnOnce(&mut Canvas),
    ) -> Result<bool, Box<dyn Error>> {
        let (width, height) = self.size.unwrap_or_default();
        let new = Canvas::new(width.into(), height.into(), scale);
        let own = self.canvas.take();
        let is_usable = |own: &Canvas| own.size() == new.size() && own.scale() == scale;
        let canvas = self.canvas.insert(own.filter(is_usable).unwrap_or(new));
        let t = crate::trace::start();
        self.is_new = canvas.describe(draw);
        self.describe_time = crate::trace::elapsed(t);
        let size = canvas.size();
        Ok(!self.is_new
            || has_free_buffer(&mut self.buffers, &mut self.gpu, size, self.id, globals, qh)?)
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

    /// Show the picture that was described, if the compositor is ready for that.
    pub fn show(
        &mut self,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        if let Some(canvas) = self.canvas.as_mut().filter(|_| self.is_new) {
            let shown = paint_and_attach(
                &self.surface,
                self.part,
                self.id,
                canvas,
                &mut self.buffers,
                &mut self.gpu,
                &mut self.sent_scale,
                self.describe_time,
                globals,
                qh,
            )?;
            if !shown {
                return Ok(());
            }
            self.is_new = false;
            self.moved = true;
        }
        self.follow(qh);
        Ok(())
    }

    /// Draw it anew if that is needed, and show it if the compositor is ready for that.
    pub fn draw(
        &mut self,
        scale: u32,
        globals: &Globals,
        qh: &QueueHandle<State>,
        draw: impl FnOnce(&mut Canvas),
    ) -> Result<(), Box<dyn Error>> {
        if self.size.is_none() || self.frame_pending {
            return Ok(());
        }
        if !self.configured {
            // It has to agree before there can be a picture.
            self.prepare();
            return Ok(());
        }
        let is_scaled = self.canvas.as_ref().is_some_and(|own| own.scale() == scale);
        if self.needs_draw || !is_scaled {
            if !self.describe(scale, globals, qh, draw)? {
                self.needs_draw = true;
                return Ok(());
            }
            self.needs_draw = false;
            // Movements go on with the next frame, even if this one is as the last.
            self.go_on();
        }
        self.show(globals, qh)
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
