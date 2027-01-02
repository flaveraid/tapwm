//! Shared Wayland client plumbing: event queue polling and SHM buffer pools.

use std::{
    error::Error,
    fs::File,
    io::ErrorKind,
    os::{
        fd::{AsFd, BorrowedFd},
        unix::fs::FileExt,
    },
    time::Duration,
};

use rustix::{
    event::{poll, PollFd, PollFlags, Timespec},
    fs::{memfd_create, MemfdFlags},
    io::Errno,
};
use wayland_client::{
    backend::WaylandError,
    protocol::{
        wl_buffer::WlBuffer,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
    },
    Dispatch, EventQueue, QueueHandle,
};

/// One buffer on screen, one queued for display, and one free to draw into.
pub const MOST_BUFFERS: usize = 3;

/// Whether a non-blocking flush or read finished. `false` means the socket would block.
pub fn is_done(result: Result<(), WaylandError>) -> Result<bool, WaylandError> {
    match result {
        Ok(()) => Ok(true),
        Err(WaylandError::Io(err)) if err.kind() == ErrorKind::WouldBlock => Ok(false),
        Err(err) => Err(err),
    }
}

/// Flush outgoing requests, wait on the Wayland socket and `fds` up to `timeout`, and read
/// incoming Wayland events if readable. Returns `true` if the Wayland socket was read.
pub fn poll_queue<'a, D>(
    queue: &mut EventQueue<D>,
    fds: impl IntoIterator<Item = BorrowedFd<'a>>,
    timeout: Option<Duration>,
    before_poll: impl FnOnce(),
) -> Result<bool, Box<dyn Error>> {
    let is_sent = is_done(queue.flush())?;
    let Some(reading) = queue.prepare_read() else {
        return Ok(false);
    };
    let connection = reading.connection_fd();
    let mut flags = PollFlags::IN;
    flags.set(PollFlags::OUT, !is_sent);
    // Enough for all that tap-shell waits for, so that this does not grow.
    let mut waiting = Vec::with_capacity(16);
    waiting.push(PollFd::new(&connection, flags));
    waiting.extend(
        fds.into_iter()
            .map(|fd| PollFd::from_borrowed_fd(fd, PollFlags::IN)),
    );
    let timeout = timeout.map(|time| Timespec {
        tv_sec: time.as_secs() as i64,
        tv_nsec: i64::from(time.subsec_nanos()),
    });
    before_poll();
    match poll(&mut waiting, timeout.as_ref()) {
        Ok(_) | Err(Errno::INTR) => {}
        Err(err) => return Err(err.into()),
    }
    let readable = !(waiting[0].revents() - PollFlags::OUT).is_empty();
    drop(waiting);
    if readable {
        // A partial message may be all that arrived; the rest follows on a later poll.
        is_done(reading.read().map(drop))?;
        return Ok(true);
    }
    Ok(false)
}

/// Allocate an anonymous SHM file and create a `WlBuffer` backed by it.
pub fn new_shm_buffer<D, U>(
    shm: &WlShm,
    name: &str,
    (width, height): (u32, u32),
    format: wl_shm::Format,
    qh: &QueueHandle<D>,
    data: U,
) -> Result<(File, WlBuffer), Box<dyn Error>>
where
    D: Dispatch<WlBuffer, U> + Dispatch<WlShmPool, ()> + 'static,
    U: Send + Sync + 'static,
{
    let bytes = u64::from(width) * u64::from(height) * 4;
    let file = File::from(memfd_create(name, MemfdFlags::CLOEXEC)?);
    file.set_len(bytes)?;
    let pool = shm.create_pool(file.as_fd(), i32::try_from(bytes)?, qh, ());
    let (w, h) = (width as i32, height as i32);
    let buffer = pool.create_buffer(0, w, h, w * 4, format, qh, data);
    pool.destroy();
    Ok((file, buffer))
}

/// Sort and merge `(start, end)` row ranges that are within 16 rows of each other.
pub fn join_rows(mut all: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    const CLOSE: u32 = 16;
    all.sort_by_key(|(start, _)| *start);
    let mut joined: Vec<(u32, u32)> = Vec::new();
    for (start, end) in all {
        if start >= end {
            continue;
        }
        match joined.last_mut() {
            Some((_, last_end)) if start <= last_end.saturating_add(CLOSE) => {
                *last_end = (*last_end).max(end);
            }
            _ => joined.push((start, end)),
        }
    }
    joined
}

/// Merge overlapping or nearby `(x, y, w, h)` pixel rectangles.
pub fn join_rects(all: Vec<(u32, u32, u32, u32)>) -> Vec<(u32, u32, u32, u32)> {
    const CLOSE: u32 = 8;
    let mut joined: Vec<(u32, u32, u32, u32)> = Vec::new();
    for (x, y, w, h) in all {
        if w == 0 || h == 0 {
            continue;
        }
        let mut rect = (x, y, x.saturating_add(w), y.saturating_add(h));
        let mut i = 0;
        while i < joined.len() {
            let other = joined[i];
            let near_x =
                rect.0 <= other.2.saturating_add(CLOSE) && other.0 <= rect.2.saturating_add(CLOSE);
            let near_y =
                rect.1 <= other.3.saturating_add(CLOSE) && other.1 <= rect.3.saturating_add(CLOSE);
            if near_x && near_y {
                let merged = (
                    rect.0.min(other.0),
                    rect.1.min(other.1),
                    rect.2.max(other.2),
                    rect.3.max(other.3),
                );
                let area = |r: (u32, u32, u32, u32)| u64::from(r.2 - r.0) * u64::from(r.3 - r.1);
                // Merge only if it doesn't blow up total pixels much (keeps disjoint small edits tight).
                if area(merged) <= (area(rect) + area(other)).saturating_add(4096) {
                    rect = merged;
                    joined.swap_remove(i);
                    i = 0;
                    continue;
                }
            }
            i += 1;
        }
        joined.push(rect);
    }
    joined
        .into_iter()
        .map(|(x0, y0, x1, y1)| (x0, y0, x1 - x0, y1 - y0))
        .collect()
}

struct Buffer {
    file: File,
    buffer: WlBuffer,
    size: (u32, u32),
    busy: usize,
    is_last: bool,
    stale: Vec<(u32, u32, u32, u32)>,
}

/// Pool of up to [`MOST_BUFFERS`] SHM buffers for a single Wayland surface.
#[derive(Default)]
pub struct ShmBuffers(Vec<Buffer>);

impl ShmBuffers {
    pub fn released(&mut self, buffer: &WlBuffer) {
        for known in &mut self.0 {
            if known.buffer == *buffer {
                known.busy = known.busy.saturating_sub(1);
            }
        }
    }

    /// Return the index of a free buffer of `size`, allocating one if below [`MOST_BUFFERS`].
    pub fn free<D, U>(
        &mut self,
        shm: &WlShm,
        name: &str,
        format: wl_shm::Format,
        size: (u32, u32),
        qh: &QueueHandle<D>,
        data: U,
    ) -> Result<Option<usize>, Box<dyn Error>>
    where
        D: Dispatch<WlBuffer, U> + Dispatch<WlShmPool, ()> + 'static,
        U: Send + Sync + 'static,
    {
        self.0.retain(|buffer| {
            let keep = buffer.busy > 0 || buffer.size == size;
            if !keep {
                buffer.buffer.destroy();
            }
            keep
        });
        if let Some(index) = self.0.iter().position(|b| b.busy == 0 && b.size == size) {
            return Ok(Some(index));
        }
        let same = self.0.iter().filter(|b| b.size == size).count();
        if same >= MOST_BUFFERS {
            return Ok(None);
        }
        let (file, buffer) = new_shm_buffer(shm, name, size, format, qh, data)?;
        self.0.push(Buffer {
            file,
            buffer,
            size,
            busy: 0,
            is_last: false,
            stale: vec![(0, 0, size.0, size.1)],
        });
        Ok(Some(self.0.len() - 1))
    }

    /// Copy the changed `(x, y, w, h)` pixel rects into buffer `index` without marking it busy yet.
    pub fn prepare_rects(
        &mut self,
        index: usize,
        pixels: &[u8],
        changed: &[(u32, u32, u32, u32)],
    ) -> Result<(), Box<dyn Error>> {
        let size = self.0[index].size;
        for buffer in &mut self.0 {
            buffer.is_last = false;
            buffer.stale = if buffer.size == size {
                let mut combined = Vec::with_capacity(buffer.stale.len() + changed.len());
                combined.extend_from_slice(&buffer.stale);
                combined.extend_from_slice(changed);
                join_rects(combined)
            } else {
                vec![(0, 0, buffer.size.0, buffer.size.1)]
            };
        }
        let buffer = &mut self.0[index];
        let (width, height) = buffer.size;
        let stride = width as usize * 4;
        for (x, y, w, h) in std::mem::take(&mut buffer.stale) {
            let x0 = x.min(width);
            let y0 = y.min(height);
            let x1 = x.saturating_add(w).min(width);
            let y1 = y.saturating_add(h).min(height);
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            if x0 == 0 && x1 == width {
                let start = y0 as usize * stride;
                let end = y1 as usize * stride;
                buffer
                    .file
                    .write_all_at(&pixels[start..end], start as u64)?;
            } else {
                let left = x0 as usize * 4;
                let right = x1 as usize * 4;
                for row in y0..y1 {
                    let row_start = row as usize * stride;
                    let start = row_start + left;
                    let end = row_start + right;
                    buffer
                        .file
                        .write_all_at(&pixels[start..end], start as u64)?;
                }
            }
        }
        buffer.is_last = true;
        Ok(())
    }

    /// Copy changed `(x, y, w, h)` pixel rects into buffer `index`, mark it busy, and return it to attach.
    pub fn write_rects(
        &mut self,
        index: usize,
        pixels: &[u8],
        changed: &[(u32, u32, u32, u32)],
    ) -> Result<WlBuffer, Box<dyn Error>> {
        self.prepare_rects(index, pixels, changed)?;
        self.0[index].busy += 1;
        Ok(self.0[index].buffer.clone())
    }

    /// Copy the changed row spans into buffer `index` without marking it busy yet.
    pub fn prepare_rows(
        &mut self,
        index: usize,
        pixels: &[u8],
        changed: &[(u32, u32)],
    ) -> Result<(), Box<dyn Error>> {
        let width = self.0[index].size.0;
        let rects: Vec<_> = changed
            .iter()
            .filter(|(start, end)| start < end)
            .map(|(start, end)| (0, *start, width, end - start))
            .collect();
        self.prepare_rects(index, pixels, &rects)
    }

    /// Copy changed row spans into buffer `index`, mark it busy, and return it to attach.
    pub fn write_rows(
        &mut self,
        index: usize,
        pixels: &[u8],
        changed: &[(u32, u32)],
    ) -> Result<WlBuffer, Box<dyn Error>> {
        self.prepare_rows(index, pixels, changed)?;
        self.0[index].busy += 1;
        Ok(self.0[index].buffer.clone())
    }

    /// Copy the entire pixel slice into buffer `index`, mark it busy, and return it to attach.
    pub fn write_all(&mut self, index: usize, pixels: &[u8]) -> Result<WlBuffer, Box<dyn Error>> {
        for buffer in &mut self.0 {
            buffer.is_last = false;
            buffer.stale = vec![(0, 0, buffer.size.0, buffer.size.1)];
        }
        let buffer = &mut self.0[index];
        buffer.file.write_all_at(pixels, 0)?;
        buffer.stale.clear();
        buffer.is_last = true;
        buffer.busy += 1;
        Ok(buffer.buffer.clone())
    }

    /// Return the buffer holding the latest prepared frame and mark it busy.
    pub fn last(&mut self) -> Option<WlBuffer> {
        let last = self.0.iter_mut().find(|buffer| buffer.is_last)?;
        last.busy += 1;
        Some(last.buffer.clone())
    }

    /// Destroy idle buffers except the one holding the latest frame.
    pub fn keep_last(&mut self) {
        self.0.retain(|buffer| {
            let keep = buffer.busy > 0 || buffer.is_last;
            if !keep {
                buffer.buffer.destroy();
            }
            keep
        });
    }

    pub fn destroy(&self) {
        for buffer in &self.0 {
            buffer.buffer.destroy();
        }
    }
}
