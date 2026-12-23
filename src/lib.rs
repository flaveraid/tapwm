//! tapwm, a touch-first scrolling Wayland compositor for Linux tablets.

pub mod backend;
pub mod closing;
pub mod config;
pub mod gesture;
mod handlers;
mod input;
mod keyboards;
mod layers;
pub mod render;
pub mod state;
pub mod strip;
mod toplevels;
pub mod virtual_keyboard;

pub use state::{App, Options};
