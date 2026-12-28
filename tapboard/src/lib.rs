//! An on-screen keyboard for Wayland compositors that have the layer-shell and
//! virtual-keyboard protocols.

mod board;
mod characters;
pub mod config;
mod draw;
mod field;
pub mod layout;
mod menu;
mod picture;
mod theme;
mod wayland;

pub use tapui::keyboard::{languages, words};
pub use wayland::run;
