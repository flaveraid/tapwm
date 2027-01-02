//! Memory that is shared with tapwm, with what it shows in it.

use std::error::Error;

use tapdraw::wayland::ShmBuffers;
use wayland_client::{
    protocol::{
        wl_buffer::WlBuffer,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
    },
    Dispatch, QueueHandle,
};

use crate::canvas::{Canvas, Damage, Rows};

/// Those of one surface.
#[derive(Default)]
pub struct Buffers(ShmBuffers);

impl Buffers {
    pub fn released(&mut self, buffer: &WlBuffer) {
        self.0.released(buffer);
    }

    /// One to draw in, if there is any.
    pub fn free<D>(
        &mut self,
        size: (u32, u32),
        id: u32,
        shm: &WlShm,
        qh: &QueueHandle<D>,
    ) -> Result<Option<usize>, Box<dyn Error>>
    where
        D: Dispatch<WlBuffer, u32> + Dispatch<WlShmPool, ()> + 'static,
    {
        self.0
            .free(shm, "tap-shell", wl_shm::Format::Argb8888, size, qh, id)
    }

    /// Copy what is on the canvas, where these 2D rects changed just now. The buffer has to go to
    /// the compositor then.
    pub fn write_rects(
        &mut self,
        index: usize,
        canvas: &Canvas,
        changed: &[Damage],
    ) -> Result<WlBuffer, Box<dyn Error>> {
        let rects: Vec<_> = changed.iter().copied().map(Damage::to_tuple).collect();
        self.0.write_rects(index, canvas.pixels(), &rects)
    }

    /// The same for one that goes to the compositor later, with `last`.
    pub fn prepare_rects(
        &mut self,
        index: usize,
        canvas: &Canvas,
        changed: &[Damage],
    ) -> Result<(), Box<dyn Error>> {
        let rects: Vec<_> = changed.iter().copied().map(Damage::to_tuple).collect();
        self.0.prepare_rects(index, canvas.pixels(), &rects)
    }

    /// Copy what is on the canvas, where these rows changed just now. The buffer has to go to
    /// the compositor then.
    pub fn write(
        &mut self,
        index: usize,
        canvas: &Canvas,
        changed: &[Rows],
    ) -> Result<WlBuffer, Box<dyn Error>> {
        let spans: Vec<(u32, u32)> = changed.iter().map(|rows| (rows.start, rows.end)).collect();
        self.0.write_rows(index, canvas.pixels(), &spans)
    }

    /// The same for one that goes to the compositor later, with `last`.
    pub fn prepare(
        &mut self,
        index: usize,
        canvas: &Canvas,
        changed: &[Rows],
    ) -> Result<(), Box<dyn Error>> {
        let spans: Vec<(u32, u32)> = changed.iter().map(|rows| (rows.start, rows.end)).collect();
        self.0.prepare_rows(index, canvas.pixels(), &spans)
    }

    /// The one with the newest picture, which has to go to the compositor then.
    pub fn last(&mut self) -> Option<WlBuffer> {
        self.0.last()
    }

    /// Free the memory of all others that the compositor does not need.
    pub fn keep_last(&mut self) {
        self.0.keep_last();
    }

    pub fn destroy(&self) {
        self.0.destroy();
    }
}
