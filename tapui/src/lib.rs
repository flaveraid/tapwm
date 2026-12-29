//! What the programs of tapwm share to look and work alike: settings, painting, keys and the clock.

pub mod buffers;
pub mod canvas;
pub mod clock;
pub mod config;
pub mod glass;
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
