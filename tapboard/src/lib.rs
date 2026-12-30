//! An on-screen keyboard for Wayland compositors that have the layer-shell and
//! virtual-keyboard protocols.

mod board;
mod characters;
pub mod config;
mod draw;
pub mod languages;
pub mod layout;
mod menu;
mod picture;
mod wayland;

pub use wayland::run;
