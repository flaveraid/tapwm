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
pub fn poll_queue<D>(
    queue: &mut EventQueue<D>,
    fds: &[BorrowedFd<'_>],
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
    let mut waiting = Vec::with_capacity(1 + fds.len());
    waiting.push(PollFd::new(&connection, flags));
    waiting.extend(
        fds.iter()
            .map(|fd| PollFd::from_borrowed_fd(*fd, PollFlags::IN)),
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

struct Buffer {
    file: File,
    buffer: WlBuffer,
    size: (u32, u32),
    busy: usize,
    is_last: bool,
    stale: Vec<(u32, u32)>,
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
            stale: vec![(0, size.1)],
        });
        Ok(Some(self.0.len() - 1))
    }

    /// Copy the changed row spans into buffer `index` without marking it busy yet.
    pub fn prepare_rows(
        &mut self,
        index: usize,
        pixels: &[u8],
        changed: &[(u32, u32)],
    ) -> Result<(), Box<dyn Error>> {
        let size = self.0[index].size;
        for buffer in &mut self.0 {
            buffer.is_last = false;
            buffer.stale = if buffer.size == size {
                let mut combined = Vec::with_capacity(buffer.stale.len() + changed.len());
                combined.extend_from_slice(&buffer.stale);
                combined.extend_from_slice(changed);
                join_rows(combined)
            } else {
                vec![(0, buffer.size.1)]
            };
        }
        let buffer = &mut self.0[index];
        let row = buffer.size.0 as usize * 4;
        for (start, end) in std::mem::take(&mut buffer.stale) {
            let start = start.min(buffer.size.1) as usize * row;
            let end = end.min(buffer.size.1) as usize * row;
            if start < end {
                buffer
                    .file
                    .write_all_at(&pixels[start..end], start as u64)?;
            }
        }
        buffer.is_last = true;
        Ok(())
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
            buffer.stale = vec![(0, buffer.size.1)];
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

    /// Destroy all idle buffers.
    pub fn release_unused(&mut self) {
        self.0.retain(|buffer| {
            let keep = buffer.busy > 0;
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
