//! tap-shell, a gesture bar for tapwm: a map of the windows on the strip.

mod airplane;
pub mod backend;
mod bands;
mod bubble;
mod bus;
mod card;
pub mod draw;
pub mod finder;
mod glass;
pub mod home;
mod launch;
pub mod map;
pub mod notices;
mod page;
pub mod panel;
pub mod pills;
mod popup;
pub mod progress;
mod protocol;
pub mod radios;
pub mod sheet;
mod show_keys;
pub mod system;
pub mod touch;
pub mod tray;
mod view;
mod wallpaper;
mod wayland;
pub mod weather;

pub use system::Sources;
pub use tapui::{buffers, clock, config, keys, memory, motion, profiles};
pub use wayland::run;
