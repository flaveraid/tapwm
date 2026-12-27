//! Where people keep their files.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

/// The user's folder for something, such as `PICTURES`. It has a name in the language of the
/// user, or else this one.
pub fn user_folder(what: &str, usual: &str) -> Option<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME")?);
    let settings = env::var_os("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty());
    let settings = settings.map_or_else(|| home.join(".config"), PathBuf::from);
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
