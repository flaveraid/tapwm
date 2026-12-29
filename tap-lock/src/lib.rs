//! tap-lock, a lock screen for Wayland.

pub mod checker;
pub mod config;
pub mod draw;
mod gate;
mod protocol;
pub mod secret;
mod view;
mod wayland;

pub use wayland::run;
