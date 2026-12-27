//! Changes one thing in a settings file. The rest of it stays as it is, with its comments.

use std::{
    error::Error,
    fs,
    io::{self, ErrorKind},
    path::Path,
};

pub use toml_edit::Value;
use toml_edit::{DocumentMut, Item};

/// Set something that is in no table. A file with mistakes is left alone.
pub fn set(path: &Path, name: &str, value: impl Into<Value>) -> Result<(), Box<dyn Error>> {
    let text = match fs::read_to_string(path) {
        Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
        text => text?,
    };
    let mut doc: DocumentMut = text.parse()?;
    let mut value = value.into();
    if let Some(old) = doc.get(name).and_then(Item::as_value) {
        // With the comment behind it.
        *value.decor_mut() = old.decor().clone();
    }
    doc[name] = Item::Value(value);
    Ok(replace(path, &doc.to_string())?)
}

/// Replace a file as a whole, so that nobody ever reads half of it.
pub fn replace(path: &Path, text: &str) -> io::Result<()> {
    // Some people keep their settings elsewhere, with a link to them here.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = path.parent().ok_or(ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let new = dir.join(format!(".new-settings-{}", std::process::id()));
    let written = fs::write(&new, text).and_then(|()| {
        if let Ok(about) = fs::metadata(&path) {
            fs::set_permissions(&new, about.permissions())?;
        }
        fs::rename(&new, &path)
    });
    if written.is_err() {
        let _ = fs::remove_file(&new);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rest_of_the_file_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("some/config.toml");
        set(&path, "split", true).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "split = true\n");

        let text = "# Mine\nsplit = true # thumbs\n[colors]\nkey = '#010203'\n";
        fs::write(&path, text).unwrap();
        set(&path, "split", false).unwrap();
        let wanted = text.replace("true", "false");
        assert_eq!(fs::read_to_string(&path).unwrap(), wanted);
        set(&path, "auto", "tap").unwrap();
        let wanted = wanted.replace("thumbs\n", "thumbs\nauto = \"tap\"\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), wanted);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);

        fs::write(&path, "split =").unwrap();
        assert!(set(&path, "split", true).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "split =");
    }
}
