//! When the on-screen keyboard comes up by itself. This remembers what it was before it was
//! turned off on the panel, also after a restart.

use std::path::Path;

use crate::protocol::tapwm_bar_v1::ShowKeys;

const NAMES: [(&str, ShowKeys); 3] = [
    ("tap", ShowKeys::Tap),
    ("focus", ShowKeys::Focus),
    ("auto", ShowKeys::Auto),
];

/// What turns it off, or on again as it was.
pub fn flip(now: ShowKeys, path: Option<&Path>) -> ShowKeys {
    if now != ShowKeys::Never {
        save(path, now);
        return ShowKeys::Never;
    }
    let text = path.and_then(|path| std::fs::read_to_string(path).ok());
    let text = text.unwrap_or_default();
    let known = NAMES.iter().find(|(name, _)| *name == text.trim());
    known.map_or(ShowKeys::Tap, |(_, before)| *before)
}

fn save(path: Option<&Path>, before: ShowKeys) {
    let known = NAMES.iter().find(|(_, known)| *known == before);
    let (Some(path), Some((name, _))) = (path, known) else {
        return;
    };
    let dir = path.parent().unwrap_or(path);
    let result =
        std::fs::create_dir_all(dir).and_then(|()| std::fs::write(path, format!("{name}\n")));
    if let Err(err) = result {
        eprintln!("tap-shell: cannot remember when to show the on-screen keyboard: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_back_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/show-keys");
        assert_eq!(flip(ShowKeys::Never, Some(&path)), ShowKeys::Tap);
        for before in [ShowKeys::Auto, ShowKeys::Focus] {
            assert_eq!(flip(before, Some(&path)), ShowKeys::Never);
            assert_eq!(flip(ShowKeys::Never, Some(&path)), before);
        }
    }
}
