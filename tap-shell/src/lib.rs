//! tap-shell, a gesture bar for tapwm: a map of the windows on the strip.

mod buffers;
mod card;
pub mod clock;
pub mod config;
pub mod draw;
pub mod map;
pub mod motion;
pub mod panel;
mod popup;
mod protocol;
pub mod sheet;
pub mod system;
pub mod touch;
pub mod tray;
mod view;
mod wayland;

pub use system::Sources;
pub use wayland::run;
