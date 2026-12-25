//! tap-shell, a gesture bar for tapwm: a map of the windows on the strip.

mod bubble;
mod buffers;
mod bus;
mod card;
pub mod clock;
pub mod config;
pub mod draw;
pub mod map;
pub mod motion;
pub mod notices;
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
