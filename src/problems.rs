//! Shows mistakes in the settings on the screen. Without its settings, tapwm starts no panel
//! and no wallpaper, and an empty screen does not tell anyone why.

use std::path::{Path, PathBuf};

use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    reexports::calloop::channel::{self, Event},
    utils::{Logical, Point, Rectangle, Size, Transform as Turn},
};
use tapdraw::{
    tidy,
    tiny_skia::{Color, Pixmap},
    Font, Library, Painter,
};
use tracing::warn;

use crate::{
    input::Holder,
    monitors::{Monitor, MonitorId},
    scene::Note,
    state::App,
};

/// All in logical pixels.
const WIDEST: i32 = 760;
const MARGIN: i32 = 24;
const PADDING: f64 = 20.0;
const LINE: f64 = 24.0;
const TEXT: u32 = 15;
/// More than this does not fit on a small screen.
const MOST_LINES: usize = 12;
const BACKGROUND: [u8; 3] = [0x3b, 0x1f, 0x1f];

#[derive(Debug, Clone, PartialEq)]
struct Line {
    text: String,
    is_heading: bool,
}

#[derive(Debug)]
struct Card {
    buffer: MemoryRenderBuffer,
    size: Size<i32, Logical>,
}

/// What is wrong with the files that tapwm reads.
#[derive(Debug, Default)]
pub struct Problems {
    files: Vec<(PathBuf, Vec<String>)>,
    /// Counts the changes, so that a picture that comes too late is not shown.
    version: u32,
    is_painted: bool,
    card: Option<Card>,
    /// What pressed on the card, and has not let go yet.
    holder: Option<Holder>,
}

impl Problems {
    /// Where the message goes on a screen.
    fn place_on(&self, monitor: &Monitor) -> Option<Rectangle<i32, Logical>> {
        let size = self.card.as_ref()?.size;
        let room = monitor.usable.size.w - size.w;
        let corner = monitor.usable.loc + Point::from((room.max(0) / 2, MARGIN));
        Some(Rectangle::new(corner, size))
    }

    /// The message to draw on a screen.
    pub fn shown(&self, monitor: &Monitor) -> Option<Note<'_>> {
        Some(Note {
            picture: &self.card.as_ref()?.buffer,
            corner: self.place_on(monitor)?.loc.to_f64(),
            alpha: 1.0,
        })
    }
}

/// What to say about a file.
fn lines(path: &Path, problems: &[String]) -> Vec<Line> {
    let line = |text: &str, is_heading| Line {
        text: tidy(text),
        is_heading,
    };
    let mut lines = vec![line(
        &format!("There is a mistake in {}", path.display()),
        true,
    )];
    for problem in problems {
        // The reader of the file explains itself in several lines, and points with some.
        let parts = problem.lines().filter(|part| {
            let part = part.trim();
            !part.is_empty() && !part.starts_with('|')
        });
        lines.extend(parts.map(|part| line(part, false)));
        if problem.starts_with("TOML parse error") {
            let advice = "tapwm ignores the whole file. Fix it, then log out and in again.";
            lines.push(line(advice, false));
        }
    }
    lines
}

/// Blue, green, red and alpha of all pixels, and the size in pixels.
type Picture = (Vec<u8>, (i32, i32));

fn paint(lines: &[Line], width: i32, scale: i32) -> Option<Picture> {
    let mut painter = Painter::new(Library::system());
    let height = (2.0 * PADDING + LINE * lines.len() as f64).ceil() as i32;
    let size = (width * scale, height * scale);
    let mut canvas = Pixmap::new(size.0.try_into().ok()?, size.1.try_into().ok()?)?;
    let [r, g, b] = BACKGROUND;
    canvas.fill(Color::from_rgba8(r, g, b, 255));
    let room = f64::from(width) - 2.0 * PADDING;
    for (index, line) in lines.iter().enumerate() {
        let font = Font {
            size: TEXT,
            weight: if line.is_heading { 700 } else { 400 },
            color: [255; 3],
        };
        if let Some(text) = painter.fit(&line.text, font, room) {
            let y = PADDING + LINE * (index as f64 + 0.7);
            text.draw(&mut canvas.as_mut(), PADDING, y, scale.into());
        }
    }
    let mut pixels = canvas.take();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some((pixels, size))
}

impl App {
    /// Show what is wrong with a file, or stop showing it.
    pub fn show_problems(&mut self, path: &Path, problems: Vec<String>) {
        let files = &mut self.problems.files;
        let before = files.iter().find(|(known, _)| known == path);
        if before.map_or(&[][..], |(_, before)| before) == problems.as_slice() {
            return;
        }
        files.retain(|(known, _)| known != path);
        if !problems.is_empty() {
            files.push((path.into(), problems));
        }
        self.problems.version += 1;
        self.problems.is_painted = false;
        self.problems.card = None;
        self.monitors.redraw_all();
    }

    /// Have the message painted for a screen, once there is one. Loading the fonts takes a while,
    /// so this does not wait for it.
    pub fn update_problems(&mut self, id: MonitorId) {
        if self.problems.is_painted {
            return;
        }
        let Some(monitor) = self.monitors.get(id) else {
            return;
        };
        let Some(output) = &monitor.output else {
            return;
        };
        let scale = output.current_scale().integer_scale();
        let width = WIDEST.min(monitor.output_size().w - 2 * MARGIN);
        self.problems.is_painted = true;
        let files = self.problems.files.iter();
        let mut lines: Vec<_> = files.flat_map(|file| lines(&file.0, &file.1)).collect();
        if lines.is_empty() {
            return;
        }
        lines.truncate(MOST_LINES);
        lines.push(Line {
            text: "Tap this to hide it.".into(),
            is_heading: false,
        });
        let version = self.problems.version;
        let (sender, pictures) = channel::channel::<Picture>();
        let source = self
            .loop_handle
            .insert_source(pictures, move |event, _, app| {
                let Event::Msg((pixels, size)) = event else {
                    return;
                };
                if app.problems.version != version {
                    return;
                }
                let buffer = MemoryRenderBuffer::from_slice(
                    &pixels,
                    Fourcc::Argb8888,
                    size,
                    scale,
                    Turn::Normal,
                    None,
                );
                app.problems.card = Some(Card {
                    buffer,
                    size: (size.0 / scale, size.1 / scale).into(),
                });
                app.monitors.redraw_all();
            });
        if let Err(err) = source {
            warn!(%err, "cannot show what is wrong with the settings");
            return;
        }
        std::thread::spawn(move || {
            if let Some(picture) = paint(&lines, width, scale) {
                let _ = sender.send(picture);
            }
        });
    }

    /// Hide the message about mistakes if this point of a screen is on it.
    pub fn press_problems(
        &mut self,
        id: MonitorId,
        holder: Holder,
        pos: Point<f64, Logical>,
    ) -> bool {
        let monitor = self.monitors.get(id).filter(|_| !self.lock.is_locked());
        let place = monitor.and_then(|monitor| self.problems.place_on(monitor));
        if !place.is_some_and(|place| place.to_f64().contains(pos)) {
            return false;
        }
        self.problems.card = None;
        self.problems.holder = Some(holder);
        self.monitors.redraw_all();
        true
    }

    /// Whether this finger or button pressed on the message, which is then over.
    pub fn release_problems(&mut self, holder: Holder) -> bool {
        self.problems
            .holder
            .take_if(|held| *held == holder)
            .is_some()
    }

    pub fn is_on_problems(&self, holder: Holder) -> bool {
        self.problems.holder == Some(holder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn a_mistake_is_explained_without_the_pointing_lines() {
        let (_, problems) = Config::parse("startup = []\nstartup = [\"tap-shell\"]\n");
        let lines = lines(Path::new("/home/me/config.toml"), &problems);
        assert!(lines[0].is_heading && lines[0].text.contains("/home/me/config.toml"));
        let text: Vec<_> = lines.iter().map(|line| line.text.as_str()).collect();
        assert!(text.iter().any(|line| line.contains("line 2")), "{text:?}");
        assert!(text.contains(&"duplicate key"), "{text:?}");
        assert!(text.iter().all(|line| !line.contains('^')), "{text:?}");
        assert!(text.last().unwrap().contains("ignores the whole file"));
    }
}
