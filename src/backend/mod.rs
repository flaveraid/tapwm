//! Where frames go and input comes from.

use std::error::Error;

use smithay::backend::{allocator::dmabuf::Dmabuf, renderer::ImportDma};

use crate::{capture::Source, state::App};

pub mod headless;
pub mod tty;
pub mod winit;

pub enum Backend {
    /// A window on another desktop.
    Winit(Box<winit::Winit>),
    /// The real screen, from a text console.
    Tty(Box<tty::Tty>),
    /// Memory only, for tests.
    Headless(Box<headless::Headless>),
}

impl Backend {
    /// Draw one frame. Returns false if the screen cannot be drawn to now.
    pub fn draw(&mut self, app: &mut App) -> Result<bool, Box<dyn Error>> {
        match self {
            Backend::Winit(b) => b.draw(app),
            Backend::Tty(b) => b.draw(app),
            Backend::Headless(b) => b.draw(app),
        }
    }

    /// Draw something into memory, as rows of blue, green, red, unused bytes.
    pub fn capture(
        &mut self,
        app: &App,
        source: &Source,
        pointer: bool,
    ) -> Result<Vec<u8>, Box<dyn Error>> {
        match self {
            Backend::Winit(b) => b.capture(app, source, pointer),
            Backend::Tty(b) => b.capture(app, source, pointer),
            Backend::Headless(b) => b.capture(app, source, pointer),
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
}
