//! Finds pictures for the wallpaper, and makes small ones of them on a thread of its own.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    thread,
    time::SystemTime,
};

use tapdraw::{picture::shrink, tiny_skia::Pixmap};

/// So many show for each folder.
const MOST: usize = 300;
/// How many folders below the first one are looked at.
const DEEPEST: usize = 4;
/// So many small ones are kept.
const KEPT: usize = 60;

#[derive(Debug, Clone, PartialEq)]
pub struct Folder {
    pub title: String,
    pub path: PathBuf,
    pub pictures: Vec<PathBuf>,
}

fn is_picture(path: &Path) -> bool {
    let kind = path.extension().and_then(|kind| kind.to_str());
    let kind = kind.unwrap_or_default().to_lowercase();
    ["jpg", "jpeg", "png", "webp"].contains(&kind.as_str())
}

fn collect(dir: &Path, depth: usize, found: &mut Vec<(SystemTime, PathBuf)>) {
    let Ok(files) = fs::read_dir(dir) else { return };
    for file in files.flatten() {
        if file.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let (path, Ok(kind)) = (file.path(), file.file_type()) else {
            continue;
        };
        // Links to files are fine, but those to directories could go around in circles.
        if kind.is_dir() {
            if depth > 0 {
                collect(&path, depth - 1, found);
            }
        } else if is_picture(&path) {
            let about = fs::metadata(&path).ok().filter(fs::Metadata::is_file);
            if let Some(time) = about.and_then(|about| about.modified().ok()) {
                found.push((time, path));
            }
        }
    }
}

/// Subfolders of `dir`, sorted by name. Hidden ones are skipped.
pub fn subfolders(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            if name.as_encoded_bytes().starts_with(b".") {
                return None;
            }
            let path = entry.path();
            if !fs::metadata(&path).ok()?.is_dir() {
                return None;
            }
            Some((name.to_string_lossy().into_owned(), path))
        })
        .collect();
    found.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then(a.0.cmp(&b.0))
    });
    found
}

/// The pictures of the user, the newest first, and then those that came with the system.
pub fn folders(custom: Option<&Path>) -> Vec<Folder> {
    let mut own = Vec::new();
    let dir = custom
        .map(Path::to_path_buf)
        .or_else(|| tapdraw::user_folder("PICTURES", "Pictures"));
    if let Some(dir) = &dir {
        collect(dir, DEEPEST, &mut own);
    }
    own.sort_by(|a, b| b.cmp(a));
    let mut shared = Vec::new();
    for dir in [
        "/usr/share/tapwm",
        "/usr/share/backgrounds",
        "/usr/share/wallpapers",
    ] {
        collect(Path::new(dir), DEEPEST, &mut shared);
    }
    let paths = |found: Vec<(SystemTime, PathBuf)>| {
        let paths = found.into_iter().map(|(_, path)| path);
        paths.take(MOST).collect()
    };
    let own = Folder {
        title: "Wallpaper: pictures folder".into(),
        path: dir.unwrap_or_default(),
        pictures: paths(own),
    };
    let shared = Folder {
        title: "Wallpaper: installed".into(),
        path: "/usr/share".into(),
        pictures: paths(shared),
    };
    let has_some = !shared.pictures.is_empty();
    [own]
        .into_iter()
        .chain(has_some.then_some(shared))
        .collect()
}

type Size = (u32, u32);

#[derive(Default)]
struct Shared {
    /// Those that show, the most urgent first, and their size.
    wanted: Vec<PathBuf>,
    size: Size,
    /// The one that is being made.
    current: Option<(PathBuf, Size)>,
    done: Vec<(PathBuf, Size, Option<Pixmap>)>,
    is_over: bool,
}

/// Small pictures of the files that show.
pub struct Pictures {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    ready: HashMap<PathBuf, Option<Arc<Pixmap>>>,
    size: Size,
}

impl Pictures {
    /// `tell` is called from another thread when there is a new one.
    pub fn start(tell: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new((Mutex::new(Shared::default()), Condvar::new()));
        let own = shared.clone();
        thread::spawn(move || {
            let (state, changed) = &*own;
            loop {
                let next = {
                    let state = state.lock().unwrap();
                    let is_idle = |s: &mut Shared| s.wanted.is_empty() && !s.is_over;
                    let mut state = changed.wait_while(state, is_idle).unwrap();
                    if state.is_over {
                        return;
                    }
                    let next = (state.wanted.remove(0), state.size);
                    state.current = Some(next.clone());
                    next
                };
                let span = tap_profile::span("shrink wallpaper");
                let picture = shrink(&next.0, next.1);
                drop(span);
                let mut state = state.lock().unwrap();
                state.done.push((next.0, next.1, picture));
                state.current = None;
                drop(state);
                tell();
            }
        });
        Self {
            shared,
            ready: HashMap::new(),
            size: (0, 0),
        }
    }

    /// Take over what is done, and say which ones show now. All others may go.
    pub fn want(&mut self, paths: &[PathBuf], size: Size) {
        if self.size != size {
            self.ready.clear();
            self.size = size;
        }
        let mut shared = self.shared.0.lock().unwrap();
        for (path, its_size, picture) in shared.done.drain(..) {
            if its_size == size {
                self.ready.insert(path, picture.map(Arc::new));
            }
        }
        if self.ready.len() > KEPT.max(2 * paths.len()) {
            let shown: HashSet<_> = paths.iter().collect();
            self.ready.retain(|path, _| shown.contains(path));
        }
        let current = shared
            .current
            .clone()
            .filter(|(_, its_size)| *its_size == size);
        let current = current.map(|(path, _)| path);
        let is_missing =
            |path: &&PathBuf| !self.ready.contains_key(*path) && current.as_ref() != Some(*path);
        shared.wanted = paths.iter().filter(is_missing).cloned().collect();
        shared.size = size;
        drop(shared);
        self.shared.1.notify_one();
    }

    /// `Some(None)` is one that cannot be read.
    pub fn get(&self, path: &Path) -> Option<Option<Arc<Pixmap>>> {
        self.ready.get(path).cloned()
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        self.shared.0.lock().unwrap().is_over = true;
        self.shared.1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_found_below_a_folder_and_cut_to_size() {
        let dir = tempfile::tempdir().unwrap();
        let below = dir.path().join("a/b");
        fs::create_dir_all(&below).unwrap();
        std::os::unix::fs::symlink(dir.path(), below.join("circle")).unwrap();
        fs::write(below.join("notes.txt"), "x").unwrap();
        fs::write(below.join("broken.jpg"), "x").unwrap();
        let mut wide = image::RgbImage::new(300, 100);
        for (x, _, pixel) in wide.enumerate_pixels_mut() {
            *pixel = image::Rgb(if x < 100 { [255, 0, 0] } else { [1, 2, 250] });
        }
        let path = below.join("Wide.PNG");
        wide.save_with_format(&path, image::ImageFormat::Png)
            .unwrap();
        let mut found = Vec::new();
        collect(dir.path(), DEEPEST, &mut found);
        assert_eq!(found.len(), 2);

        let small = shrink(&path, (40, 40)).unwrap();
        assert_eq!((small.width(), small.height()), (40, 40));
        // Only its middle is left, and red and blue have changed places.
        assert_eq!(small.data()[..4], [250, 2, 1, 255]);
        assert!(shrink(&below.join("broken.jpg"), (40, 40)).is_none());
    }

    #[test]
    fn subfolders_are_sorted_and_hidden_ones_skipped() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["zeta", "Alpha", ".hidden", "beta"] {
            fs::create_dir(dir.path().join(name)).unwrap();
        }
        fs::write(dir.path().join("file.png"), "x").unwrap();
        let names: Vec<String> = subfolders(dir.path())
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, ["Alpha", "beta", "zeta"]);

        let own = folders(Some(dir.path())).into_iter().next().unwrap();
        assert_eq!(own.path, dir.path());
        assert_eq!(own.pictures, [dir.path().join("file.png")]);
    }
}
