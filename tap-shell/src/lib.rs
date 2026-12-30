//! tap-shell, a gesture bar for tapwm: a map of the windows on the strip.

pub mod backend;
mod bubble;
mod bus;
mod card;
pub mod draw;
pub mod finder;
pub mod home;
mod launch;
pub mod map;
pub mod notices;
mod page;
pub mod panel;
pub mod pills;
mod popup;
mod protocol;
mod sheet;
mod show_keys;
pub mod system;
mod touch;
pub mod tray;
mod view;
mod wayland;

pub use system::Sources;
pub use tapui::{buffers, clock, config, keys, motion, profiles};
pub use wayland::run;
