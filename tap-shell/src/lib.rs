//! tap-shell, a gesture bar for tapwm: a map of the windows on the strip.

mod airplane;
mod bands;
mod bubble;
pub mod buffers;
mod bus;
mod card;
pub mod clock;
pub mod config;
pub mod draw;
pub mod finder;
mod glass;
pub mod home;
pub mod keys;
mod launch;
pub mod map;
pub mod memory;
pub mod motion;
pub mod notices;
mod page;
pub mod panel;
pub mod pills;
mod popup;
pub mod profiles;
pub mod progress;
mod protocol;
pub mod radios;
pub mod sheet;
mod show_keys;
pub mod system;
pub mod touch;
pub mod tray;
mod view;
mod wayland;

pub use memory::give_back as give_back_memory;
pub use system::Sources;
pub use wayland::run;
