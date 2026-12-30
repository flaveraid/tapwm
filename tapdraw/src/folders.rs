//! Where people keep their files.

use std::{env, ffi::OsStr, path::PathBuf};

fn absolute_dir(value: Option<&OsStr>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|dir| dir.is_absolute())
}

fn xdg_dir_in(xdg: Option<&OsStr>, home: Option<&OsStr>, fallback: &str) -> Option<PathBuf> {
    absolute_dir(xdg).or_else(|| Some(absolute_dir(home)?.join(fallback)))
}

fn xdg_dir(var: &str, fallback: &str) -> Option<PathBuf> {
    let xdg = env::var_os(var);
    let home = env::var_os("HOME");
    xdg_dir_in(xdg.as_deref(), home.as_deref(), fallback)
}

/// `$XDG_CONFIG_HOME` if absolute, otherwise `$HOME/.config`.
pub fn config_dir_in(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    xdg_dir_in(xdg, home, ".config")
}

/// `~/.config`, or its XDG equivalent.
pub fn config_dir() -> Option<PathBuf> {
    xdg_dir("XDG_CONFIG_HOME", ".config")
}

/// `~/.local/state`, or its XDG equivalent.
pub fn state_dir() -> Option<PathBuf> {
    xdg_dir("XDG_STATE_HOME", ".local/state")
}

/// `~/.local/share`, or its XDG equivalent.
pub fn data_dir() -> Option<PathBuf> {
    xdg_dir("XDG_DATA_HOME", ".local/share")
}

/// `$XDG_RUNTIME_DIR`, if set to an absolute path.
pub fn runtime_dir() -> Option<PathBuf> {
    let dir = env::var_os("XDG_RUNTIME_DIR");
    absolute_dir(dir.as_deref())
}
