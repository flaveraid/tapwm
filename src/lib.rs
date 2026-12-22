//! tapwm, a touch-first scrolling Wayland compositor for Linux tablets.

pub mod backend;
pub mod config;
pub mod gesture;
mod handlers;
mod input;
mod layers;
pub mod render;
pub mod state;
pub mod strip;
pub mod wallpaper;

pub use state::{App, Options};
