//! Shows the wallpaper of one screen, when tapwm has no other program for it.

use std::{
    error::Error,
    fs::File,
    io::Write,
    os::{
        fd::{AsFd, BorrowedFd},
        unix::net::UnixStream,
    },
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    thread,
};

use rustix::fs::{memfd_create, MemfdFlags};
use tapdraw::{picture::shrink, tiny_skia::Pixmap};
use wayland_client::{
    protocol::{wl_buffer::WlBuffer, wl_output::WlOutput, wl_shm, wl_surface::WlSurface},
    QueueHandle,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor as Edge, ZwlrLayerSurfaceV1},
};

use crate::{
    memory,
    view::Part,
    wayland::{Globals, State},
};

/// A file, and the size in pixels to cut it to.
type Wanted = (PathBuf, (u32, u32));

/// A picture that is read on a thread of its own, as that can take a while.
struct Reading {
    wanted: Wanted,
    picture: Receiver<Option<Pixmap>>,
    /// Closes when the thread is done.
    done: UnixStream,
}

pub struct Wallpaper {
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    path: PathBuf,
    /// Not known until the compositor says so.
    size: Option<(u32, u32)>,
    /// What was asked for last. What cannot be read is not tried again.
    wanted: Option<Wanted>,
    reading: Option<Reading>,
    buffer: Option<WlBuffer>,
}

impl Wallpaper {
    pub fn new(
        path: &Path,
        (output, id): (&WlOutput, u32),
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Self {
        let surface = globals.compositor.create_surface(qh, ());
        let layer = globals.layer_shell.get_layer_surface(
            &surface,
            Some(output),
            Layer::Background,
            "wallpaper".into(),
            qh,
            (id, Part::Wallpaper),
        );
        layer.set_anchor(Edge::all());
        // Under the bar and whatever else keeps a part of the screen.
        layer.set_exclusive_zone(-1);
        // It takes no touches, which also lets tapwm move it with the windows.
        let nowhere = globals.compositor.create_region(qh, ());
        surface.set_input_region(Some(&nowhere));
        nowhere.destroy();
        surface.commit();
        Self {
            surface,
            layer,
            path: path.to_path_buf(),
            size: None,
            wanted: None,
            reading: None,
            buffer: None,
        }
    }

    /// The old picture stays until the new one is read.
    pub fn set_path(&mut self, path: &Path) {
        self.path = path.to_path_buf();
    }

    pub fn configured(&mut self, serial: u32, width: u32, height: u32) {
        self.layer.ack_configure(serial);
        self.size = Some((width.max(1), height.max(1)));
        self.surface.commit();
    }

    /// Readable once a picture has been read.
    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        self.reading.as_ref().map(|reading| reading.done.as_fd())
    }

    /// Show what has been read, and read what is wanted now.
    pub fn update(
        &mut self,
        scale: u32,
        id: u32,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        let Some((width, height)) = self.size else {
            return Ok(());
        };
        if let Some(reading) = self.reading.take() {
            match reading.picture.try_recv() {
                Ok(Some(picture)) => {
                    self.show(&picture, scale, id, globals, qh)?;
                    drop(picture);
                    memory::give_back();
                }
                Ok(None) => eprintln!(
                    "tap-shell: cannot read the wallpaper {}",
                    reading.wanted.0.display()
                ),
                Err(mpsc::TryRecvError::Empty) => self.reading = Some(reading),
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
        }
        let wanted = (self.path.clone(), (width * scale, height * scale));
        if self.reading.is_none() && self.wanted.as_ref() != Some(&wanted) {
            let (done, end) = UnixStream::pair()?;
            let (send, picture) = mpsc::channel();
            let (path, size) = wanted.clone();
            thread::Builder::new().spawn(move || {
                let _ = send.send(shrink(&path, size));
                drop(end);
            })?;
            self.wanted = Some(wanted.clone());
            self.reading = Some(Reading {
                wanted,
                picture,
                done,
            });
        }
        Ok(())
    }

    fn show(
        &mut self,
        picture: &Pixmap,
        scale: u32,
        id: u32,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        let mut file = File::from(memfd_create("tap-shell-wallpaper", MemfdFlags::CLOEXEC)?);
        file.write_all(picture.data())?;
        let pool =
            globals
                .shm
                .create_pool(file.as_fd(), i32::try_from(picture.data().len())?, qh, ());
        let (width, height) = (picture.width() as i32, picture.height() as i32);
        // What shows through in a picture is black.
        let format = wl_shm::Format::Xrgb8888;
        let buffer = pool.create_buffer(0, width, height, width * 4, format, qh, id);
        pool.destroy();
        self.surface.set_buffer_scale(scale as i32);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, width, height);
        self.surface.commit();
        if let Some(old) = self.buffer.replace(buffer) {
            old.destroy();
        }
        Ok(())
    }

    pub fn destroy(self) {
        self.layer.destroy();
        self.surface.destroy();
        if let Some(buffer) = self.buffer {
            buffer.destroy();
        }
        memory::give_back();
    }
}
