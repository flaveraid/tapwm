//! Default settings and layouts for the on-screen keyboard.

pub mod languages;

/// The settings that tapboard starts with.
pub const DEFAULT: &str = include_str!("../assets/keyboard.toml");
/// The folder for files of one's own languages, beside the settings.
pub const LAYOUTS: &str = "layouts";
