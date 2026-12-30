//! What the programs of tapwm share to look and work alike: settings, painting, keys and the clock.

#[cfg(feature = "buffers")]
pub mod buffers;
pub mod canvas;
#[cfg(feature = "clock")]
pub mod clock;
pub mod config;
pub mod glass;
#[cfg(feature = "keys")]
pub mod keys;
pub mod labels;
pub mod memory;
pub mod motion;
#[cfg(feature = "portal")]
pub mod portal;
#[cfg(feature = "profiles")]
pub mod profiles;
pub mod rect;
pub mod text;
