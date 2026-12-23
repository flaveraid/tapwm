//! tapwm, a touch-first scrolling Wayland compositor for Linux tablets.

pub mod backend;
mod capture;
pub mod closing;
pub mod config;
pub mod gesture;
mod handlers;
mod idle;
mod input;
mod keyboards;
mod layers;
mod lock;
mod output_settings;
pub mod render;
mod screen;
pub mod session;
pub mod state;
pub mod strip;
mod toplevels;
pub mod virtual_keyboard;
pub mod watcher;

pub use state::{App, Options};
