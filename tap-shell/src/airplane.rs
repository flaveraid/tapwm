//! Remembers what airplane mode turned off, also after a restart.

use std::path::Path;

use crate::panel::WasOn;

const WIFI: &str = "wifi";
const BLUETOOTH: &str = "bluetooth";
const MOBILE: &str = "mobile";

/// `None` while airplane mode is off.
pub fn load(path: Option<&Path>) -> Option<WasOn> {
    let text = std::fs::read_to_string(path?).ok()?;
    let has = |name| text.split_whitespace().any(|word| word == name);
    Some(WasOn {
        wifi: has(WIFI),
        bluetooth: has(BLUETOOTH),
        mobile: has(MOBILE),
    })
}

pub fn save(path: Option<&Path>, was: Option<WasOn>) {
    let Some(path) = path else { return };
    let result = match was {
        Some(was) => {
            let all = [
                (WIFI, was.wifi),
                (BLUETOOTH, was.bluetooth),
                (MOBILE, was.mobile),
            ];
            let on = all.iter().filter(|(_, on)| *on);
            let on: Vec<_> = on.map(|(name, _)| *name).collect();
            let dir = path.parent().unwrap_or(path);
            std::fs::create_dir_all(dir).and_then(|()| std::fs::write(path, on.join("\n") + "\n"))
        }
        None => std::fs::remove_file(path),
    };
    if let Err(err) = result {
        eprintln!("tap-shell: cannot remember airplane mode: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_the_same_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/airplane-mode");
        assert_eq!(load(Some(&path)), None);
        for was in [
            WasOn::default(),
            WasOn {
                wifi: true,
                mobile: true,
                ..WasOn::default()
            },
        ] {
            save(Some(&path), Some(was));
            assert_eq!(load(Some(&path)), Some(was));
        }
        save(Some(&path), None);
        assert_eq!(load(Some(&path)), None);
    }
}
