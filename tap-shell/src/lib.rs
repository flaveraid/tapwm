//! tap-shell, a gesture bar for tapwm: a map of the windows on the strip.

mod buffers;
pub mod config;
pub mod draw;
pub mod map;
pub mod motion;
mod popup;
mod protocol;
pub mod sheet;
pub mod touch;
pub mod tray;
mod view;
mod wayland;

pub use wayland::run;
