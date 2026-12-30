//! Notices when files change, without looking at them again and again.

use std::{
    cell::RefCell,
    collections::HashSet,
    io,
    mem::MaybeUninit,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::{Path, PathBuf},
    time::SystemTime,
};

use rustix::{
    fs::inotify::{self, CreateFlags, WatchFlags},
    io::Errno,
};

/// Modification time and byte length of a file, or `None` when missing or unreadable.
pub type FileVersion = Option<(SystemTime, u64)>;

/// Read a file's `(modified, len)` stamp for stat-poll change detection.
pub fn file_version(path: &Path) -> FileVersion {
    let about = std::fs::metadata(path).ok()?;
    Some((about.modified().ok()?, about.len()))
}

/// Watches files, which may not exist yet and may be links.
///
/// The file descriptor becomes readable when something happened next to one of them. Programs
/// often write a file in several steps, so wait a moment before reading it.
#[derive(Debug)]
pub struct Watch {
    inotify: OwnedFd,
    paths: Vec<PathBuf>,
    /// The folders that are watched, as the system numbers them.
    folders: RefCell<HashSet<i32>>,
}

impl Watch {
    pub fn new(paths: Vec<PathBuf>) -> io::Result<Self> {
        let watch = Self {
            inotify: inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?,
            paths,
            folders: RefCell::default(),
        };
        watch.follow()?;
        Ok(watch)
    }

    /// Take note of what happened. Call this when the file descriptor is readable.
    pub fn read(&self) -> io::Result<()> {
        self.changed().map(drop)
    }

    /// Drain pending events, refresh watched folders on change, and report whether any
    /// non-`IGNORED` event occurred.
    pub fn changed(&self) -> io::Result<bool> {
        let mut buffer = [MaybeUninit::uninit(); 4096];
        let mut events = inotify::Reader::new(&self.inotify, &mut buffer);
        let mut any = false;
        loop {
            match events.next() {
                Ok(event) => {
                    if !(event.events() - inotify::ReadFlags::IGNORED).is_empty() {
                        any = true;
                    }
                }
                Err(Errno::INTR) => continue,
                Err(Errno::WOULDBLOCK) => break,
                Err(err) => return Err(err.into()),
            }
        }
        // A folder or link may be new.
        if any {
            self.follow()?;
        }
        Ok(any)
    }

    /// Watch the folders that matter now, and no others.
    fn follow(&self) -> io::Result<()> {
        let flags = WatchFlags::CLOSE_WRITE
            | WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVE
            | WatchFlags::DELETE_SELF
            | WatchFlags::MOVE_SELF
            | WatchFlags::ONLYDIR;
        let mut wanted = folders(&self.paths);
        loop {
            let mut watched = HashSet::new();
            for folder in &wanted {
                match inotify::add_watch(&self.inotify, folder, flags) {
                    Ok(number) => drop(watched.insert(number)),
                    // It has just gone or changed, or is not for us.
                    Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP | Errno::ACCESS) => {}
                    Err(err) => return Err(err.into()),
                }
            }
            for old in self.folders.replace(watched.clone()).difference(&watched) {
                // This fails if the folder is gone.
                let _ = inotify::remove_watch(&self.inotify, *old);
            }
            // Something may have changed before the folders were watched.
            let now = folders(&self.paths);
            if now == wanted {
                return Ok(());
            }
            wanted = now;
        }
    }
}

impl AsFd for Watch {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.inotify.as_fd()
    }
}

/// The folders in which something has to happen for one of the files to change.
fn folders(paths: &[PathBuf]) -> HashSet<PathBuf> {
    let mut found = HashSet::new();
    let mut seen = HashSet::new();
    let mut left = paths.to_vec();
    while let Some(path) = left.pop() {
        let Some(folder) = path.parent() else {
            continue;
        };
        // For a path like `config.toml`.
        let here = folder.as_os_str().is_empty();
        let folder = if here { Path::new(".") } else { folder };
        if !seen.insert(path.clone()) {
            continue;
        }
        if folder.is_dir() {
            found.insert(folder.to_path_buf());
        }
        if !folder.is_dir() || folder.is_symlink() {
            left.push(folder.to_path_buf());
        }
        if let Ok(target) = path.read_link() {
            left.push(folder.join(target));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::symlink};

    use rustix::event::{poll, PollFd, PollFlags, Timespec};

    use super::*;

    /// Whether something happened since the last call.
    fn noticed(watch: &Watch) -> bool {
        let mut fds = [PollFd::new(watch, PollFlags::IN)];
        let happened = poll(&mut fds, Some(&Timespec::default())).unwrap() > 0;
        watch.read().unwrap();
        // Folders that are no longer watched say so.
        watch.read().unwrap();
        happened
    }

    #[test]
    fn changes_are_noticed_however_a_file_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("some/folder/config.toml");
        let folder = path.parent().unwrap();
        let watch = Watch::new(vec![path.clone()]).unwrap();
        assert!(!noticed(&watch));

        fs::create_dir_all(folder).unwrap();
        assert!(noticed(&watch));
        fs::write(&path, "a").unwrap();
        assert!(noticed(&watch));
        fs::write(&path, "b").unwrap();
        assert!(noticed(&watch));
        crate::settings::replace(&path, "c").unwrap();
        assert!(noticed(&watch));
        let _ = fs::read_to_string(&path).unwrap();
        assert!(!noticed(&watch));

        fs::remove_dir_all(folder).unwrap();
        assert!(noticed(&watch));
        fs::create_dir(folder).unwrap();
        assert!(noticed(&watch));
        fs::write(&path, "d").unwrap();
        assert!(noticed(&watch));
    }

    #[test]
    fn links_are_followed() {
        let dir = tempfile::tempdir().unwrap();
        let (mine, kept) = (dir.path().join("mine"), dir.path().join("kept"));
        fs::create_dir(&mine).unwrap();
        fs::create_dir(&kept).unwrap();
        symlink("../kept/a", mine.join("config.toml")).unwrap();
        // One that goes in circles.
        symlink("circle", mine.join("circle")).unwrap();
        let paths = vec![mine.join("config.toml"), mine.join("circle")];
        let watch = Watch::new(paths).unwrap();
        fs::write(kept.join("a"), "a").unwrap();
        assert!(noticed(&watch));

        // The whole folder is a link now.
        fs::remove_dir_all(&mine).unwrap();
        symlink("kept", &mine).unwrap();
        assert!(noticed(&watch));
        fs::write(kept.join("config.toml"), "b").unwrap();
        assert!(noticed(&watch));
        let other = dir.path().join("other");
        fs::create_dir(&other).unwrap();
        fs::remove_file(&mine).unwrap();
        symlink("other", &mine).unwrap();
        assert!(noticed(&watch));
        fs::write(other.join("config.toml"), "c").unwrap();
        assert!(noticed(&watch));
    }
}
