//! tap-shell, a gesture bar for tapwm: a map of the windows on the strip.

pub mod backend;
pub mod bluetooth;
pub mod brightness;
mod bubble;
mod bus;
mod card;
pub mod draw;
pub mod finder;
#[cfg(feature = "gpu")]
mod gpu;
pub mod home;
mod launch;
pub mod map;
pub mod notices;
mod page;
pub mod panel;
pub mod pills;
mod popup;
mod preview;
pub mod profiles;
mod protocol;
mod sheet;
mod show_keys;
pub mod sound;
pub mod system;
mod touch;
mod trace;
mod view;
mod wayland;
pub mod wifi;

pub use system::Sources;
pub use tapui::{buffers, clock, config, keys, motion};
pub use wayland::run;
