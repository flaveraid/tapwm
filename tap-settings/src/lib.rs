//! tap-settings changes the settings files of tapwm, tap-shell and tapboard, with fingers.

mod draw;
pub mod files;
pub mod gestures;
pub mod install;
pub mod pages;
pub mod pictures;
pub mod regions;
pub mod search;
pub mod shortcuts;
pub mod theme;
pub mod view;
mod wayland;

pub use wayland::run;
