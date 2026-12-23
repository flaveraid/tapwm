//! An on-screen keyboard for Wayland compositors that have the layer-shell and
//! virtual-keyboard protocols.

mod board;
pub mod config;
mod draw;
pub mod layout;
mod theme;
mod wayland;

pub use wayland::run;
