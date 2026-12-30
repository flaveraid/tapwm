//! Where people keep their files.

use std::{
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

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

/// The user's folder for something, such as `PICTURES`. It has a name in the language of the
/// user, or else this one.
pub fn user_folder(what: &str, usual: &str) -> Option<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME")?);
    let settings = config_dir().unwrap_or_else(|| home.join(".config"));
    let text = fs::read_to_string(settings.join("user-dirs.dirs")).unwrap_or_default();
    Some(folder_in(&text, what, &home).unwrap_or_else(|| home.join(usual)))
}

/// What the file `user-dirs.dirs` says about it.
fn folder_in(text: &str, what: &str, home: &Path) -> Option<PathBuf> {
    let line = |line: &str| {
        let rest = line.trim().strip_prefix("XDG_")?.strip_prefix(what)?;
        let path = rest.strip_prefix("_DIR=")?;
        Some(path.trim_matches('"').to_string())
    };
    let path = text.lines().find_map(line)?;
    let path = match path.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(path),
    };
    // Without a folder of its own, it is the home folder, which has too much else in it.
    (path.is_absolute() && path != home).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_can_have_another_name() {
        let home = Path::new("/home/me");
        let find = |text: &str| folder_in(text, "PICTURES", home);
        assert_eq!(
            find("# x\nXDG_DOWNLOAD_DIR=\"/x\"\nXDG_PICTURES_DIR=\"$HOME/Bilder\"\n"),
            Some("/home/me/Bilder".into())
        );
        assert_eq!(find("XDG_PICTURES_DIR=\"/data\""), Some("/data".into()));
        assert_eq!(find("XDG_PICTURES_DIR=\"$HOME/\""), None);
        assert_eq!(find(""), None);
    }
}
