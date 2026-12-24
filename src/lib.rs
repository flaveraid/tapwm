//! tapwm, a touch-first scrolling Wayland compositor for Linux tablets.

pub mod animation;
pub mod backend;
mod capture;
pub mod closing;
pub mod colors;
pub mod config;
pub mod floating;
mod foreign;
pub mod gesture;
mod handlers;
mod icons;
mod idle;
pub mod input;
mod keyboards;
pub mod labels;
mod layers;
pub mod limits;
mod lock;
mod lock_surface;
mod output_settings;
pub mod overview;
mod panels;
pub mod render;
pub mod rotation;
mod sandbox;
mod screen;
pub mod session;
pub mod sleep;
pub mod state;
pub mod strip;
mod toplevels;
pub mod virtual_keyboard;
pub mod watcher;
mod workspaces;
pub mod x11;

pub use state::{App, Options};
