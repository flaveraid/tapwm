//! Memory that is shared with tapwm, with what it shows in it.

use std::{
    error::Error,
    fs::File,
    os::{fd::AsFd, unix::fs::FileExt},
};

use rustix::fs::{memfd_create, MemfdFlags};
use wayland_client::{
    protocol::{
        wl_buffer::WlBuffer,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
    },
    Dispatch, QueueHandle,
};

use crate::draw::{Canvas, Rows};

/// One on screen, one on its way there and one to draw in.
const MOST: usize = 3;

struct Buffer {
    file: File,
    buffer: WlBuffer,
    size: (u32, u32),
    /// The compositor may still be reading it.
    busy: bool,
    /// What changed since it was last written.
    stale: Option<Rows>,
}

/// It starts out transparent. `id` is the screen that it is for.
fn new_buffer<D>(
    shm: &WlShm,
    (width, height): (u32, u32),
    qh: &QueueHandle<D>,
    id: u32,
) -> Result<(File, WlBuffer), Box<dyn Error>>
where
    D: Dispatch<WlBuffer, u32> + Dispatch<WlShmPool, ()> + 'static,
{
    let bytes = u64::from(width) * u64::from(height) * 4;
    let file = File::from(memfd_create("tap-shell", MemfdFlags::CLOEXEC)?);
    file.set_len(bytes)?;
    let pool = shm.create_pool(file.as_fd(), i32::try_from(bytes)?, qh, ());
    let (w, h) = (width as i32, height as i32);
    let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, id);
    pool.destroy();
    Ok((file, buffer))
}

/// Those of one surface.
#[derive(Default)]
pub struct Buffers(Vec<Buffer>);

impl Buffers {
    pub fn released(&mut self, buffer: &WlBuffer) {
        for known in &mut self.0 {
            if known.buffer == *buffer {
                known.busy = false;
            }
        }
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
        // Those of an old size are no use once they are free.
        self.0.retain(|buffer| {
            let keep = buffer.busy || buffer.size == size;
            if !keep {
                buffer.buffer.destroy();
            }
            keep
        });
        let is_free = |b: &Buffer| !b.busy && b.size == size;
        if let Some(index) = self.0.iter().position(is_free) {
            return Ok(Some(index));
        }
        let same = self.0.iter().filter(|b| b.size == size).count();
        if same >= MOST {
            return Ok(None);
        }
        let (file, buffer) = new_buffer(shm, size, qh, id)?;
        self.0.push(Buffer {
            file,
            buffer,
            size,
            busy: false,
            stale: Some(Rows {
                start: 0,
                end: size.1,
            }),
        });
        Ok(Some(self.0.len() - 1))
    }

    /// Copy what is on the canvas, where these rows changed just now. The buffer has to go to
    /// the compositor then.
    pub fn write(
        &mut self,
        index: usize,
        canvas: &Canvas,
        changed: Rows,
    ) -> Result<WlBuffer, Box<dyn Error>> {
        let size = self.0[index].size;
        for buffer in &mut self.0 {
            buffer.stale = Some(if buffer.size == size {
                buffer.stale.map_or(changed, |stale| stale.and(changed))
            } else {
                // These rows are not about this one, which can come back into use.
                Rows {
                    start: 0,
                    end: buffer.size.1,
                }
            });
        }
        let buffer = &mut self.0[index];
        if let Some(rows) = buffer.stale.take() {
            let row = buffer.size.0 as usize * 4;
            let (start, end) = (rows.start as usize * row, rows.end as usize * row);
            let pixels = &canvas.pixels()[start..end];
            buffer.file.write_all_at(pixels, start as u64)?;
        }
        buffer.busy = true;
        Ok(buffer.buffer.clone())
    }

    pub fn destroy(&self) {
        for buffer in &self.0 {
            buffer.buffer.destroy();
        }
    }
}
