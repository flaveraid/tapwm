//! tap-lock, the lock screen of tap-shell.

pub mod checker;
pub mod draw;
mod gate;
mod protocol;
pub mod secret;
mod view;
mod wayland;

pub use wayland::run;
