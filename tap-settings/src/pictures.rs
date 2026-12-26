//! Finds pictures for the wallpaper, and makes small ones of them on a thread of its own.

use std::{
    collections::{HashMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    thread,
    time::SystemTime,
};

use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use tapdraw::tiny_skia::{IntSize, Pixmap};

/// So many show for each folder.
const MOST: usize = 300;
/// How many folders below the first one are looked at.
const DEEPEST: usize = 4;
/// A picture may take this many bytes while it is read.
const LARGEST: u64 = 400 << 20;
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

/// The pictures of the user, the newest first, and then those that came with the system.
pub fn folders() -> Vec<Folder> {
    let mut own = Vec::new();
    let dir = own_dir();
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

fn own_dir() -> Option<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME")?);
    let settings = env::var_os("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty());
    let settings = settings.map_or_else(|| home.join(".config"), PathBuf::from);
    let text = fs::read_to_string(settings.join("user-dirs.dirs")).unwrap_or_default();
    Some(pictures_in(&text, &home).unwrap_or_else(|| home.join("Pictures")))
}

/// What the file `user-dirs.dirs` says about pictures.
fn pictures_in(text: &str, home: &Path) -> Option<PathBuf> {
    let line = |line: &str| {
        let path = line.trim().strip_prefix("XDG_PICTURES_DIR=")?;
        Some(path.trim_matches('"').to_string())
    };
    let path = text.lines().find_map(line)?;
    let path = match path.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(path),
    };
    // Without a folder for pictures, it is the home folder, which has too much else in it.
    (path.is_absolute() && path != home).then_some(path)
}

/// Read a picture and cut it to this size, in the order of colors that screens want.
fn shrink(path: &Path, (width, height): (u32, u32)) -> Option<Pixmap> {
    let mut reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(LARGEST);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let turn = decoder.orientation().ok();
    let picture = DynamicImage::from_decoder(decoder).ok()?;
    // Turning a small one is quicker, so it has to have room for both ways.
    let zoom = |picture: &DynamicImage, (w, h): (u32, u32)| {
        let across = f64::from(w) / f64::from(picture.width());
        across.max(f64::from(h) / f64::from(picture.height()))
    };
    let most = width.max(height);
    let factor = zoom(&picture, (most, most)).min(1.0);
    let size = |length: u32| ((f64::from(length) * factor).ceil() as u32).max(1);
    let mut picture = picture.thumbnail_exact(size(picture.width()), size(picture.height()));
    if let Some(turn) = turn {
        picture.apply_orientation(turn);
    }
    let picture = picture.resize_to_fill(width, height, image::imageops::FilterType::Triangle);
    let mut pixels = picture.into_rgba8().into_raw();
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        let part = |value: u8| (u16::from(value) * alpha / 255) as u8;
        (pixel[0], pixel[1], pixel[2]) = (part(pixel[2]), part(pixel[1]), part(pixel[0]));
    }
    Pixmap::from_vec(pixels, IntSize::from_wh(width, height)?)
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
                let picture = shrink(&next.0, next.1);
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
    fn the_folder_for_pictures_can_have_another_name() {
        let home = Path::new("/home/me");
        let find = |text: &str| pictures_in(text, home);
        assert_eq!(
            find("# x\nXDG_PICTURES_DIR=\"$HOME/Bilder\"\n"),
            Some("/home/me/Bilder".into())
        );
        assert_eq!(find("XDG_PICTURES_DIR=\"/data\""), Some("/data".into()));
        assert_eq!(find("XDG_PICTURES_DIR=\"$HOME/\""), None);
        assert_eq!(find(""), None);
    }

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
}
