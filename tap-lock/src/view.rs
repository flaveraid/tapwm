//! The lock screen on one monitor.

use std::{error::Error, time::Duration};

use tap_shell::{
    buffers::Buffers,
    clock::Now,
    draw::{Canvas, Field, Labels, Rows, FIELD, LOCK_CLOCK},
    motion::Spring,
};
use wayland_client::{
    protocol::{
        wl_buffer::WlBuffer, wl_output::WlOutput, wl_subsurface::WlSubsurface,
        wl_surface::WlSurface,
    },
    Proxy, QueueHandle,
};
use wayland_protocols::{
    ext::session_lock::v1::client::{
        ext_session_lock_surface_v1::ExtSessionLockSurfaceV1, ext_session_lock_v1::ExtSessionLockV1,
    },
    wp::viewporter::client::wp_viewport::WpViewport,
};

use crate::{
    gate::{Gate, On},
    wayland::{Globals, State},
};

/// How much of the wallpaper is covered, for text to stand out.
const VEIL: f64 = 0.62;
/// Between the clock and the field.
const GAP: f64 = 8.0;
/// Where the middle of the clock is while it is closed, from the top.
const CLOCK_AT: f64 = 0.36;
/// How far the closed field is from the bottom.
const FOOT: f64 = 44.0;

/// Where the clock and the field are on a screen, by their top left corners.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Places {
    pub clock: (f64, f64),
    pub field: (f64, f64),
}

/// `open` goes from 0 to 1.
pub fn places((width, height): (f64, f64), open: f64) -> Places {
    let both = LOCK_CLOCK.1 + GAP + FIELD.1;
    let (clock, field) = if height > both {
        let top = (height - both) * 0.4;
        (top, top + LOCK_CLOCK.1 + GAP)
    } else {
        // There is only room for one of them.
        (-LOCK_CLOCK.1, (height - FIELD.1) / 2.0)
    };
    let between = |closed: f64, opened: f64| closed + (opened - closed) * open;
    Places {
        clock: (
            (width - LOCK_CLOCK.0) / 2.0,
            between(height * CLOCK_AT - LOCK_CLOCK.1 / 2.0, clock),
        ),
        field: (
            (width - FIELD.0) / 2.0,
            between(height - FOOT - Field::middle(), field),
        ),
    }
}

/// What a finger at this point is on, when it is open.
pub fn on(size: (f64, f64), (x, y): (f64, f64)) -> On {
    let corner = places(size, 1.0).field;
    let (x, y) = (x - corner.0, y - corner.1);
    let is_in = |button: &tap_shell::map::Rect| {
        (button.x..button.right()).contains(&x) && (button.y..button.y + button.h).contains(&y)
    };
    let [eye, enter] = Field::buttons();
    if is_in(&eye) {
        On::Eye
    } else if is_in(&enter) {
        On::Enter
    } else {
        On::Nothing
    }
}

/// Something that moves over the wallpaper.
struct Part {
    surface: WlSurface,
    subsurface: WlSubsurface,
    size: (f64, f64),
    at: Option<(i32, i32)>,
    buffers: Buffers,
    /// What the picture was painted for.
    scale: u32,
    needs_draw: bool,
}

impl Part {
    fn new(
        size: (f64, f64),
        below: &WlSurface,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Self {
        let (surface, subsurface) = new_part(below, globals, qh);
        Self {
            surface,
            subsurface,
            size,
            at: None,
            buffers: Buffers::default(),
            scale: 0,
            needs_draw: true,
        }
    }

    /// Returns whether it moved.
    fn place(&mut self, (x, y): (f64, f64)) -> bool {
        let at = (x.round() as i32, y.round() as i32);
        let moved = self.at != Some(at);
        if moved {
            self.subsurface.set_position(at.0, at.1);
            self.at = Some(at);
        }
        moved
    }

    /// Returns whether there is something new.
    fn draw(
        &mut self,
        (id, scale): (u32, u32),
        globals: &Globals,
        qh: &QueueHandle<State>,
        paint: impl FnOnce(&mut Canvas) -> Rows,
    ) -> Result<bool, Box<dyn Error>> {
        if !self.needs_draw && self.scale == scale {
            return Ok(false);
        }
        let Some(mut canvas) = Canvas::new(self.size.0, self.size.1, scale) else {
            return Ok(false);
        };
        let (width, height) = canvas.size();
        let free = self.buffers.free((width, height), id, &globals.shm, qh)?;
        let Some(index) = free else {
            // Try again when the compositor returns one.
            return Ok(false);
        };
        let changed = paint(&mut canvas);
        let buffer = self.buffers.write(index, &canvas, changed)?;
        self.surface.set_buffer_scale(scale as i32);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface
            .damage_buffer(0, 0, width as i32, height as i32);
        self.surface.commit();
        self.scale = scale;
        self.needs_draw = false;
        Ok(true)
    }

    fn destroy(&self) {
        self.subsurface.destroy();
        self.surface.destroy();
        self.buffers.destroy();
    }
}

/// One color all over the screen, for text to stand out on the wallpaper. The lock screen itself
/// ends above the on-screen keyboard, but there is wallpaper around that too.
struct Veil {
    surface: WlSurface,
    subsurface: WlSubsurface,
    viewport: WpViewport,
    buffers: Buffers,
    shown: Spring,
    size: (u32, u32),
    needs_draw: bool,
}

impl Veil {
    fn new(below: &WlSurface, globals: &Globals, qh: &QueueHandle<State>) -> Self {
        let (surface, subsurface) = new_part(below, globals, qh);
        let mut shown = Spring::default();
        shown.to = VEIL;
        Self {
            viewport: globals.viewporter.get_viewport(&surface, qh, ()),
            surface,
            subsurface,
            buffers: Buffers::default(),
            shown,
            size: (0, 0),
            needs_draw: false,
        }
    }

    /// Cover this much, or more if the screen has turned out to be larger.
    fn cover(&mut self, (width, height): (u32, u32)) {
        let known = if width == self.size.0 { self.size.1 } else { 0 };
        self.size = (width, height.max(known));
        self.viewport
            .set_destination(self.size.0 as i32, self.size.1 as i32);
        self.needs_draw = true;
    }

    /// Returns whether there is something new.
    fn draw(
        &mut self,
        id: u32,
        passed: Duration,
        labels: &Labels,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<bool, Box<dyn Error>> {
        if !self.needs_draw && !self.shown.is_moving() {
            return Ok(false);
        }
        self.shown.tick(passed, 1.0, 0.004);
        let paint = |canvas: &mut Canvas| canvas.veil(labels, self.shown.now);
        let is_new = pixel(&self.surface, &mut self.buffers, id, globals, qh, paint)?;
        self.needs_draw &= !is_new;
        Ok(is_new)
    }

    fn destroy(&self) {
        self.viewport.destroy();
        self.subsurface.destroy();
        self.surface.destroy();
        self.buffers.destroy();
    }
}

/// Something on top of a surface that fingers do not notice.
fn new_part(
    below: &WlSurface,
    globals: &Globals,
    qh: &QueueHandle<State>,
) -> (WlSurface, WlSubsurface) {
    let surface = globals.compositor.create_surface(qh, ());
    let nothing = globals.compositor.create_region(qh, ());
    surface.set_input_region(Some(&nothing));
    nothing.destroy();
    let subsurface = globals.parts.get_subsurface(&surface, below, qh, ());
    (surface, subsurface)
}

/// Give a surface a new picture of one pixel. Returns whether that worked.
fn pixel(
    surface: &WlSurface,
    buffers: &mut Buffers,
    id: u32,
    globals: &Globals,
    qh: &QueueHandle<State>,
    paint: impl FnOnce(&mut Canvas) -> Rows,
) -> Result<bool, Box<dyn Error>> {
    let index = buffers.free((1, 1), id, &globals.shm, qh)?;
    let (Some(index), Some(mut canvas)) = (index, Canvas::new(1.0, 1.0, 1)) else {
        return Ok(false);
    };
    let rows = paint(&mut canvas);
    let buffer = buffers.write(index, &canvas, rows)?;
    surface.attach(Some(&buffer), 0, 0);
    surface.damage_buffer(0, 0, 1, 1);
    surface.commit();
    Ok(true)
}

pub struct View {
    pub id: u32,
    output: WlOutput,
    scale: u32,
    pub surface: WlSurface,
    lock_surface: ExtSessionLockSurfaceV1,
    viewport: WpViewport,
    /// There is nothing on the surface itself, but it needs a picture.
    buffers: Buffers,
    veil: Veil,
    size: Option<(u32, u32)>,
    clock: Part,
    field: Part,
    /// The size changed.
    needs_draw: bool,
    frame_pending: bool,
}

impl View {
    pub fn new(
        id: u32,
        output: WlOutput,
        lock: &ExtSessionLockV1,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Self {
        let surface = globals.compositor.create_surface(qh, ());
        // Later ones are above earlier ones.
        let veil = Veil::new(&surface, globals, qh);
        Self {
            id,
            scale: 1,
            lock_surface: lock.get_lock_surface(&surface, &output, qh, id),
            output,
            viewport: globals.viewporter.get_viewport(&surface, qh, ()),
            buffers: Buffers::default(),
            veil,
            size: None,
            clock: Part::new(LOCK_CLOCK, &surface, globals, qh),
            field: Part::new(FIELD, &surface, globals, qh),
            surface,
            needs_draw: true,
            frame_pending: false,
        }
    }

    pub fn configured(&mut self, serial: u32, width: u32, height: u32) {
        self.lock_surface.ack_configure(serial);
        if width > 0 && height > 0 {
            self.size = Some((width, height));
            self.viewport.set_destination(width as i32, height as i32);
            self.veil.cover((width, height));
            self.needs_draw = true;
        }
    }

    pub fn set_scale(&mut self, scale: u32) {
        self.scale = scale;
    }

    /// In logical pixels.
    pub fn size(&self) -> (f64, f64) {
        let (width, height) = self.size.unwrap_or_default();
        (width.into(), height.into())
    }

    pub fn time_changed(&mut self) {
        self.clock.needs_draw = true;
    }

    pub fn field_changed(&mut self) {
        self.field.needs_draw = true;
    }

    pub fn frame_done(&mut self) {
        self.frame_pending = false;
    }

    pub fn buffer_released(&mut self, buffer: &WlBuffer) {
        for buffers in [
            &mut self.buffers,
            &mut self.veil.buffers,
            &mut self.clock.buffers,
            &mut self.field.buffers,
        ] {
            buffers.released(buffer);
        }
    }

    /// Show what is new, if the compositor is ready for that. Returns whether anything was.
    pub fn draw(
        &mut self,
        (gate, now): (&Gate, Duration),
        passed: Duration,
        time: &Now,
        labels: &mut Labels,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<bool, Box<dyn Error>> {
        if self.size.is_none() || self.frame_pending {
            return Ok(false);
        }
        let mut is_new = false;
        let about = (self.id, self.scale);
        let open = gate.open.now;
        let places = places(self.size(), open);
        is_new |= self.clock.place(places.clock);
        is_new |= self
            .field
            .place((places.field.0 + gate.shake(now), places.field.1));
        is_new |= self
            .clock
            .draw(about, globals, qh, |canvas| canvas.lock_clock(labels, time))?;
        let field = Field {
            open,
            count: gate.count(),
            letters: gate.is_on(On::Eye).then(|| gate.secret.text()),
            note: gate.note(),
            is_busy: gate.is_busy(),
            on_eye: gate.is_on(On::Eye),
            on_enter: gate.is_on(On::Enter),
        };
        is_new |= self.field.draw(about, globals, qh, |canvas| {
            canvas.lock_field(labels, &field)
        })?;
        is_new |= self.veil.draw(self.id, passed, labels, globals, qh)?;
        if self.needs_draw {
            let nothing = |canvas: &mut Canvas| canvas.veil(labels, 0.0);
            let is_done = pixel(
                &self.surface,
                &mut self.buffers,
                self.id,
                globals,
                qh,
                nothing,
            )?;
            self.needs_draw = !is_done;
            is_new |= is_done;
        }
        if is_new || gate.is_moving() {
            self.surface.frame(qh, self.id);
            self.surface.commit();
            self.frame_pending = true;
        }
        Ok(is_new)
    }

    pub fn destroy(&self) {
        self.clock.destroy();
        self.field.destroy();
        self.veil.destroy();
        self.viewport.destroy();
        self.lock_surface.destroy();
        self.surface.destroy();
        self.buffers.destroy();
        if self.output.version() >= 3 {
            self.output.release();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Surface, also upright, and with the on-screen keyboard.
    const SIZES: [(f64, f64); 5] = [
        (1368.0, 912.0),
        (912.0, 1368.0),
        (1368.0, 580.0),
        (912.0, 1036.0),
        (800.0, 300.0),
    ];

    #[test]
    fn the_field_is_always_on_the_screen() {
        for size in SIZES {
            let field = places(size, 1.0).field;
            assert!(field.1 >= 0.0 && field.1 + FIELD.1 <= size.1, "{size:?}");
            let button = field.1 + Field::middle();
            assert!(button < size.1);
            let closed = places(size, 0.0).field.1 + Field::middle();
            assert_eq!(closed, size.1 - FOOT);
        }
    }

    #[test]
    fn the_clock_never_covers_the_field() {
        for size in SIZES {
            let places = places(size, 1.0);
            assert!(places.clock.1 + LOCK_CLOCK.1 <= places.field.1, "{size:?}");
        }
    }

    #[test]
    fn the_buttons_are_at_the_ends_of_the_field() {
        let size = SIZES[0];
        let middle = places(size, 1.0).field.1 + Field::middle();
        let at = |x: f64| on(size, (size.0 / 2.0 + x, middle));
        assert_eq!(at(-150.0), On::Eye);
        assert_eq!(at(150.0), On::Enter);
        assert_eq!(at(0.0), On::Nothing);
        assert_eq!(on(size, (size.0 / 2.0 + 150.0, middle + 60.0)), On::Nothing);
    }
}
