//! Where frames go and input comes from.

use std::error::Error;

use smithay::{
    backend::{
        allocator::dmabuf::Dmabuf,
        renderer::{element::RenderElementStates, ImportDma},
    },
    output::{Mode, Output},
};

use crate::{
    capture::{Shot, Taken},
    monitors::MonitorId,
    scene::Scene,
};

pub mod headless;
pub mod tty;
pub mod winit;

pub enum Backend {
    /// A window on another desktop.
    Winit(Box<winit::Winit>),
    /// The real screens, from a text console.
    Tty(Box<tty::Tty>),
    /// Memory only, for tests.
    Headless(Box<headless::Headless>),
}

/// What became of a frame, and of each surface in it.
#[derive(Debug)]
pub enum Drawn {
    /// The screen cannot be drawn to now.
    Not,
    /// It is on its way, and the display tells when it shows.
    Queued(RenderElementStates),
    /// The display will not tell when it is time for the next one.
    Unannounced(RenderElementStates),
    /// It looks the same as the last one, which stays.
    Unchanged(RenderElementStates),
}

impl Backend {
    /// Draw one frame of a screen.
    pub fn draw(&mut self, scene: &Scene) -> Result<Drawn, Box<dyn Error>> {
        match self {
            Backend::Winit(b) => b.draw(scene),
            Backend::Tty(b) => b.draw(scene),
            Backend::Headless(b) => b.draw(scene),
        }
    }

    /// Take the next picture of a recording, or none if nothing changed.
    pub fn record(&mut self, scene: &Scene, shot: &Shot) -> Result<Option<Taken>, Box<dyn Error>> {
        match self {
            Backend::Winit(b) => b.record(scene, shot),
            Backend::Tty(b) => b.record(scene, shot),
            Backend::Headless(b) => b.record(scene, shot),
        }
    }

    /// Forget all other recordings.
    pub fn keep_recordings(&mut self, keep: impl Fn(u64) -> bool) {
        match self {
            Backend::Winit(b) => b.canvases.retain(|id, _| keep(*id)),
            Backend::Tty(b) => b.canvases.retain(|id, _| keep(*id)),
            Backend::Headless(b) => b.canvases.retain(|id, _| keep(*id)),
        }
    }

    /// Whether another virtual terminal is showing.
    pub fn is_paused(&self) -> bool {
        matches!(self, Backend::Tty(tty) if tty.is_paused())
    }

    /// Whether a buffer shared by an app can be drawn.
    pub fn can_import(&mut self, dmabuf: &Dmabuf) -> bool {
        match self {
            Backend::Winit(b) => b.graphics.renderer().import_dmabuf(dmabuf, None).is_ok(),
            Backend::Tty(b) => b.renderer.import_dmabuf(dmabuf, None).is_ok(),
            Backend::Headless(_) => false,
        }
    }

    /// Whether modes, transforms, and enabled state can be changed by clients.
    pub fn can_configure_outputs(&self) -> bool {
        !matches!(self, Backend::Winit(_))
    }

    /// Switch an enabled screen to a supported hardware mode.
    pub fn set_mode(
        &mut self,
        id: MonitorId,
        mode: Mode,
        output: &Output,
    ) -> Result<(), Box<dyn Error>> {
        match self {
            Backend::Tty(b) => b.set_mode(id, mode),
            Backend::Headless(b) => b.set_mode(id, mode, output),
            Backend::Winit(_) => Err("nested window mode is fixed".into()),
        }
    }

    /// Release backend scanout resources for a disabled screen.
    pub fn disable_output(&mut self, id: MonitorId) -> Result<(), Box<dyn Error>> {
        match self {
            Backend::Tty(b) => b.disable_output(id),
            Backend::Headless(b) => b.disable_output(id),
            Backend::Winit(_) => Err("nested window cannot be disabled".into()),
        }
    }

    /// Acquire backend scanout resources for a re-enabled screen at `mode`.
    pub fn enable_output(
        &mut self,
        id: MonitorId,
        mode: Mode,
        output: &Output,
    ) -> Result<(), Box<dyn Error>> {
        match self {
            Backend::Tty(b) => b.enable_output(id, mode, output),
            Backend::Headless(b) => b.enable_output(id, mode, output),
            Backend::Winit(_) => Err("nested window cannot be disabled".into()),
        }
    }
}
