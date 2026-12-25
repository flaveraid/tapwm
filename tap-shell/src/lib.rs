//! tap-shell, a gesture bar for tapwm: a map of the windows on the strip.

pub mod config;
pub mod draw;
pub mod map;
pub mod motion;
mod protocol;
pub mod touch;
mod view;
mod wayland;

pub use wayland::run;
