//! The icons and names below the windows in the overview, and the names of monitors there.
//!
//! Finding and painting them takes a while, so a thread does that while the overview is
//! open. When it closes, the thread ends and with it the fonts that it has loaded.

use std::{
    collections::HashMap,
    sync::{mpsc, Arc},
    time::Instant,
};

use resvg::{
    tiny_skia::{
        FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Transform,
    },
    usvg::{fontdb, ImageHrefResolver, Options, Tree},
};
use serde::Deserialize;
use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    desktop::Window,
    reexports::calloop::{
        channel::{self, Event, Sender},
        RegistrationToken,
    },
    utils::{Logical, Size, Transform as Turn},
};
use tracing::{debug, warn};

use crate::{
    icons::{Entry, Library},
    monitors::{monitor_name, MonitorId},
    state::{app_id, window_title, App},
};

/// Space inside the dark shape, at its ends and between the icon and the name.
const PADDING: f64 = 4.0;
const ENDS: f64 = 10.0;
/// Space between a window and what is below it.
pub const GAP: f64 = 6.0;
/// How dark the shape behind the name is.
const SHAPE_ALPHA: f32 = 0.6;
/// Longer names are cut before looking at how wide they are.
const LONGEST: usize = 200;
/// Largest side of a PNG file, in pixels.
const LARGEST_PNG: u32 = 1024;

/// Which name to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Names {
    /// What the window is called, such as the page in a browser.
    Title,
    App,
    None,
}

/// The settings.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Style {
    pub icons: bool,
    pub names: Names,
    /// In logical pixels.
    pub icon_size: u32,
    pub text_size: u32,
    /// Empty for the one that GTK apps use.
    pub icon_theme: String,
}

/// The same as in the built-in settings file, for a table that leaves some out.
impl Default for Style {
    fn default() -> Self {
        Self {
            icons: true,
            names: Names::Title,
            icon_size: 24,
            text_size: 14,
            icon_theme: String::new(),
        }
    }
}

impl Style {
    /// Put numbers that are out of range back to their defaults.
    pub fn check(&mut self, problems: &mut Vec<String>) {
        let default = Self::default();
        let numbers = [
            ("icon-size", &mut self.icon_size, default.icon_size, 8, 128),
            ("text-size", &mut self.text_size, default.text_size, 6, 64),
        ];
        for (name, value, default, low, high) in numbers {
            if !(low..=high).contains(value) {
                problems.push(format!("{name} must be from {low} to {high}, not {value}"));
                *value = default;
            }
        }
    }

    fn shows_names(&self) -> bool {
        self.names != Names::None
    }

    fn height(&self) -> f64 {
        let icon = if self.icons { self.icon_size } else { 0 };
        // Letters reach above and below the size.
        let text = if self.shows_names() {
            f64::from(self.text_size) * 1.4
        } else {
            0.0
        };
        (text.max(icon.into()) + 2.0 * PADDING).ceil()
    }

    /// The room that this takes below a window, which is 0 if there is nothing to show.
    pub fn room(&self) -> f64 {
        if self.icons || self.shows_names() {
            self.height() + 2.0 * GAP
        } else {
            0.0
        }
    }
}

/// Everything that decides what a label looks like.
#[derive(Debug, Clone, PartialEq)]
struct Wanted {
    app_id: String,
    title: String,
    /// The most room there is, in logical pixels.
    width: i32,
    scale: i32,
    style: Style,
}

#[derive(Debug)]
struct Picture {
    /// Blue, green, red and alpha.
    pixels: Vec<u8>,
    /// In pixels.
    size: (i32, i32),
}

#[derive(Debug)]
pub struct Label {
    pub buffer: MemoryRenderBuffer,
    pub size: Size<i32, Logical>,
}

#[derive(Debug, Default)]
struct Slot {
    /// What was last asked for.
    asked: Option<Wanted>,
    /// The thread has not answered yet.
    waiting: bool,
    label: Option<Label>,
}

/// What a label is for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Named {
    Window(Window),
    Monitor(MonitorId),
}

#[derive(Debug)]
struct Worker {
    requests: mpsc::Sender<(Named, Wanted)>,
    source: RegistrationToken,
}

#[derive(Debug, Default)]
pub struct Labels {
    slots: HashMap<Named, Slot>,
    worker: Option<Worker>,
}

impl Labels {
    pub fn get(&self, named: &Named) -> Option<&Label> {
        self.slots.get(named)?.label.as_ref()
    }
}

impl App {
    /// The style for names of monitors, which show whether or not those of windows do.
    fn name_style(&self) -> Style {
        Style {
            icons: false,
            names: Names::Title,
            ..self.config.overview.clone()
        }
    }

    /// The room that these take.
    pub fn name_room(&self) -> f64 {
        self.name_style().room()
    }

    /// Have labels made for what is in the overview, or stop if it is closed on all screens.
    pub fn update_labels(&mut self) {
        let mut parked = self.parked.iter();
        if parked.any(|monitor| monitor.overview.is_open()) {
            return;
        }
        let style = &self.config.overview;
        if !self.overview.is_open() {
            if let Some(worker) = self.labels.worker.take() {
                self.loop_handle.remove(worker.source);
                for slot in self.labels.slots.values_mut().filter(|slot| slot.waiting) {
                    *slot = Slot::default();
                }
            }
            if style.room() == 0.0 {
                self.labels.slots.clear();
            }
            return;
        }
        let has_labels = style.room() > 0.0;
        let scale = self.output.as_ref();
        let scale = scale.map_or(1, |output| output.current_scale().integer_scale());
        let items = self.overview.items().filter(|window| {
            let mut strips =
                std::iter::once(&self.strip).chain(self.parked.iter().map(|m| &m.strip));
            has_labels && strips.any(|strip| strip.page_of(window).is_some())
        });
        let windows = items.filter_map(|window| {
            let wanted = Wanted {
                app_id: app_id(window),
                title: window_title(window),
                width: self.overview.final_width(window)? as i32,
                scale,
                style: self.config.overview.clone(),
            };
            Some((Named::Window(window.clone()), wanted))
        });
        let monitors = self.overview.zones().filter_map(|(monitor, area, _)| {
            let wanted = Wanted {
                app_id: String::new(),
                title: monitor_name(self.output_of(monitor)?),
                width: area.size.w as i32,
                scale,
                style: self.name_style(),
            };
            Some((Named::Monitor(monitor), wanted))
        });
        let all: Vec<_> = windows.chain(monitors).collect();
        self.labels
            .slots
            .retain(|known, _| all.iter().any(|(named, _)| named == known));
        for (named, wanted) in all {
            let slot = self.labels.slots.entry(named.clone()).or_default();
            // One at a time, for apps that change their title all the time.
            if slot.waiting || slot.asked.as_ref() == Some(&wanted) {
                continue;
            }
            slot.asked = Some(wanted.clone());
            slot.waiting = true;
            self.ask(named, wanted);
        }
    }

    fn ask(&mut self, named: Named, wanted: Wanted) {
        if self.labels.worker.is_none() {
            self.labels.worker = self.start_worker();
        }
        if let Some(worker) = &self.labels.worker {
            // If the thread is gone, there is just no label.
            let _ = worker.requests.send((named, wanted));
        }
    }

    fn start_worker(&self) -> Option<Worker> {
        let (requests, inbox) = mpsc::channel();
        let (outbox, pictures) = channel::channel();
        let source = self
            .loop_handle
            .insert_source(pictures, |event, _, app| {
                if let Event::Msg((named, picture)) = event {
                    app.label_painted(&named, picture);
                }
            })
            .inspect_err(|err| warn!(%err, "cannot show names in the overview"))
            .ok()?;
        std::thread::spawn(move || work(&inbox, &outbox));
        Some(Worker { requests, source })
    }

    fn label_painted(&mut self, named: &Named, picture: Option<Picture>) {
        let Some(slot) = self.labels.slots.get_mut(named) else {
            return;
        };
        slot.waiting = false;
        let scale = slot.asked.as_ref().map_or(1, |asked| asked.scale);
        slot.label = picture.map(|picture| Label {
            buffer: MemoryRenderBuffer::from_slice(
                &picture.pixels,
                Fourcc::Argb8888,
                picture.size,
                scale,
                Turn::Normal,
                None,
            ),
            size: (picture.size.0 / scale, picture.size.1 / scale).into(),
        });
        self.on_each(|app| app.needs_redraw |= app.overview.is_open());
    }
}

type Request = (Named, Wanted);

/// What the thread does, until there is nobody to ask any more.
fn work(inbox: &mpsc::Receiver<Request>, outbox: &Sender<(Named, Option<Picture>)>) {
    let mut painter: Option<Painter> = None;
    for (named, wanted) in inbox {
        let painter = painter.get_or_insert_with(|| Painter::new(Library::system()));
        let picture = painter.paint(&wanted);
        if outbox.send((named, picture)).is_err() {
            return;
        }
    }
}

struct Painter {
    library: Library,
    options: Options<'static>,
    entries: HashMap<String, Entry>,
    /// By app, theme and size.
    icons: HashMap<(String, String, u32), Option<Pixmap>>,
    has_fonts: bool,
}

impl Painter {
    fn new(library: Library) -> Self {
        let mut options = Options {
            // An icon has no business reading other files.
            image_href_resolver: ImageHrefResolver {
                resolve_data: ImageHrefResolver::default_data_resolver(),
                resolve_string: Box::new(|_, _| None),
            },
            ..Options::default()
        };
        options.font_family = "sans-serif".into();
        Self {
            library,
            options,
            entries: HashMap::new(),
            icons: HashMap::new(),
            has_fonts: false,
        }
    }

    fn load_fonts(&mut self) {
        if std::mem::replace(&mut self.has_fonts, true) {
            return;
        }
        let start = Instant::now();
        let mut fonts = fontdb::Database::new();
        fonts.load_system_fonts();
        let found = |fonts: &fontdb::Database, family| {
            let query = fontdb::Query {
                families: &[family],
                ..fontdb::Query::default()
            };
            fonts.query(&query).is_some()
        };
        // The usual one may not be installed, but any is better than none.
        if !found(&fonts, fontdb::Family::SansSerif) {
            let names = || fonts.faces().filter_map(|face| face.families.first());
            let sans = names().find(|(name, _)| name.contains("Sans"));
            let any = sans.or_else(|| names().next());
            if let Some(name) = any.map(|(name, _)| name.clone()) {
                fonts.set_sans_serif_family(name);
            }
        }
        debug!(faces = fonts.len(), took = ?start.elapsed(), "loaded fonts");
        self.options.fontdb = Arc::new(fonts);
    }

    /// Returns `None` if there is nothing to show.
    fn paint(&mut self, wanted: &Wanted) -> Option<Picture> {
        let Wanted { style, scale, .. } = wanted;
        let library = &self.library;
        let entry = self
            .entries
            .entry(wanted.app_id.clone())
            .or_insert_with(|| library.entry(&wanted.app_id))
            .clone();
        let factor = f64::from(*scale);
        let icon_size = style.icon_size * scale.unsigned_abs();
        let icon = style.icons.then(|| self.icon(wanted, &entry, icon_size));
        let icon = icon.flatten();
        let height = style.height();
        let icon_room = if icon.is_some() {
            f64::from(style.icon_size)
        } else {
            0.0
        };

        let names = match style.names {
            Names::Title => vec![
                Some(&wanted.title),
                entry.name.as_ref(),
                Some(&wanted.app_id),
            ],
            Names::App => vec![entry.name.as_ref(), Some(&wanted.app_id)],
            Names::None => Vec::new(),
        };
        let mut names = names.into_iter().flatten().map(|name| tidy(name));
        let name = names.find(|name| !name.is_empty()).unwrap_or_default();
        let between = if icon.is_some() { PADDING * 1.5 } else { 0.0 };
        let room = f64::from(wanted.width) - 2.0 * ENDS - icon_room - between;
        let text = if name.is_empty() {
            None
        } else {
            self.load_fonts();
            self.fit(&name, style.text_size, room)
        };
        if icon.is_none() && text.is_none() {
            return None;
        }

        let text_room = text.as_ref().map_or(0.0, |text| between + text.width);
        let ends = if text.is_some() { ENDS } else { PADDING };
        // A whole number of logical pixels, so that it stays sharp.
        let width = (2.0 * ends + icon_room + text_room).ceil();
        let (w, h) = ((width * factor) as u32, (height * factor) as u32);
        let mut canvas = Pixmap::new(w, h)?;
        fill_shape(&mut canvas);
        if let Some(icon) = icon {
            let x = (ends * factor).round() as i32;
            let y = (h as i32 - icon.height() as i32) / 2;
            let paint = PixmapPaint::default();
            canvas.draw_pixmap(x, y, icon.as_ref(), &paint, Transform::identity(), None);
        }
        if let Some(text) = text {
            let x = ends + icon_room + between - text.left;
            // The middle of lowercase letters is what looks centred.
            let y = height / 2.0 + f64::from(style.text_size) * 0.35;
            let to = Transform::from_translate(x as f32, y as f32)
                .post_scale(factor as f32, factor as f32);
            resvg::render(&text.tree, to, &mut canvas.as_mut());
        }
        let mut pixels = canvas.take();
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Some(Picture {
            pixels,
            size: (w as i32, h as i32),
        })
    }

    fn icon(&mut self, wanted: &Wanted, entry: &Entry, size: u32) -> Option<Pixmap> {
        let theme = &wanted.style.icon_theme;
        let key = (wanted.app_id.clone(), theme.clone(), size);
        if let Some(icon) = self.icons.get(&key) {
            return icon.clone();
        }
        let file = self.library.icon(&wanted.app_id, entry, theme, size);
        let icon = file.and_then(|(bytes, svg)| {
            let icon = if svg {
                paint_svg(&bytes, &self.options, size)
            } else {
                paint_png(&bytes, size)
            };
            if icon.is_none() {
                debug!(app_id = wanted.app_id, "could not read the icon");
            }
            icon
        });
        self.icons.insert(key, icon.clone());
        icon
    }

    /// Lay out a name, with its end cut off if it is wider than `room`.
    fn fit(&self, name: &str, size: u32, room: f64) -> Option<Text> {
        let whole = self.lay_out(name, size)?;
        if whole.width <= room {
            return Some(whole);
        }
        let letters: Vec<char> = name.chars().collect();
        let (mut fits, mut too_many) = (0, letters.len());
        let mut best = None;
        while too_many - fits > 1 {
            let middle = (fits + too_many) / 2;
            let start: String = letters[..middle].iter().collect();
            let text = self.lay_out(&format!("{}…", start.trim_end()), size);
            match text.filter(|text| text.width <= room) {
                Some(text) => {
                    fits = middle;
                    best = Some(text);
                }
                None => too_many = middle,
            }
        }
        // One or two letters do not tell anything.
        best.filter(|_| fits > 2)
    }

    fn lay_out(&self, name: &str, size: u32) -> Option<Text> {
        let name = name
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'>\
             <text font-family='sans-serif' font-size='{size}' fill='white'>{name}</text></svg>"
        );
        let tree = Tree::from_str(&svg, &self.options)
            .inspect_err(|err| debug!(%err, "could not lay out a name"))
            .ok()?;
        let place = tree.root().abs_bounding_box()?;
        let (left, width) = (f64::from(place.left()), f64::from(place.width()));
        // No font has any of the letters.
        (width > 0.0 && !tree.root().children().is_empty()).then_some(Text { tree, left, width })
    }
}

/// A name, starting at `left` with its baseline at 0.
struct Text {
    tree: Tree,
    left: f64,
    width: f64,
}

/// Apps can put anything in a title, such as line breaks.
fn tidy(name: &str) -> String {
    let name: String = name
        .chars()
        .take(LONGEST)
        .map(|c| if c.is_control() { ' ' } else { c })
        // XML does not allow these two.
        .filter(|c| !matches!(c, '\u{fffe}' | '\u{ffff}'))
        .collect();
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Fill the picture with a dark shape that has round ends.
fn fill_shape(canvas: &mut Pixmap) {
    let (w, h) = (canvas.width() as f32, canvas.height() as f32);
    let r = h.min(w) / 2.0;
    let mut shape = PathBuilder::new();
    let circle = |x| Rect::from_xywh(x, h / 2.0 - r, 2.0 * r, 2.0 * r);
    for end in [circle(0.0), circle(w - 2.0 * r)].into_iter().flatten() {
        shape.push_oval(end);
    }
    if let Some(middle) = Rect::from_xywh(r, h / 2.0 - r, w - 2.0 * r, 2.0 * r) {
        shape.push_rect(middle);
    }
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color_rgba8(0, 0, 0, (SHAPE_ALPHA * 255.0) as u8);
    if let Some(shape) = shape.finish() {
        canvas.fill_path(
            &shape,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

/// How to get something of this size into the middle of a square.
fn into_square(width: f32, height: f32, side: u32) -> Transform {
    let side = side as f32;
    let zoom = side / width.max(height);
    Transform::from_scale(zoom, zoom)
        .post_translate((side - width * zoom) / 2.0, (side - height * zoom) / 2.0)
}

fn paint_svg(bytes: &[u8], options: &Options, side: u32) -> Option<Pixmap> {
    let tree = Tree::from_data(bytes, options).ok()?;
    let mut icon = Pixmap::new(side, side)?;
    let to = into_square(tree.size().width(), tree.size().height(), side);
    resvg::render(&tree, to, &mut icon.as_mut());
    Some(icon)
}

fn paint_png(bytes: &[u8], side: u32) -> Option<Pixmap> {
    // A small file can say that it is huge, so look at the size before unpacking it.
    let number = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    if number(16)?.max(number(20)?) > LARGEST_PNG {
        return None;
    }
    let mut picture = Pixmap::decode_png(bytes).ok()?;
    // Halving it first keeps thin lines when it gets a lot smaller.
    while picture.width().min(picture.height()) >= 2 * side {
        picture = resized(&picture, picture.width() / 2, picture.height() / 2)?;
    }
    let mut icon = Pixmap::new(side, side)?;
    let to = into_square(picture.width() as f32, picture.height() as f32, side);
    draw(&mut icon, &picture, to);
    Some(icon)
}

fn resized(picture: &Pixmap, width: u32, height: u32) -> Option<Pixmap> {
    let mut smaller = Pixmap::new(width, height)?;
    let across = width as f32 / picture.width() as f32;
    let down = height as f32 / picture.height() as f32;
    draw(&mut smaller, picture, Transform::from_scale(across, down));
    Some(smaller)
}

fn draw(canvas: &mut Pixmap, picture: &Pixmap, to: Transform) {
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    canvas.draw_pixmap(0, 0, picture.as_ref(), &paint, to, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(title: &str, width: i32) -> Wanted {
        Wanted {
            app_id: "org.example.no-such-app".into(),
            title: title.into(),
            width,
            scale: 2,
            style: Style {
                icons: false,
                ..Style::default()
            },
        }
    }

    #[test]
    fn names_are_cut_to_the_width_of_the_window() {
        let mut painter = Painter::new(Library::system());
        let short = painter.paint(&wanted("Notes", 300)).unwrap();
        let long = "A name that is much too long to fit below a small window";
        let cut = painter.paint(&wanted(long, 300)).unwrap();
        let whole = painter.paint(&wanted(long, 2000)).unwrap();
        assert!(short.size.0 < cut.size.0 && cut.size.0 <= 600);
        assert!(whole.size.0 > 600);
        for picture in [short, cut, whole] {
            assert_eq!((picture.size.0 % 2, picture.size.1 % 2), (0, 0));
            assert_eq!(
                picture.pixels.len() as i32,
                picture.size.0 * picture.size.1 * 4
            );
            // There are white letters on it.
            assert!(picture.pixels.chunks_exact(4).any(|p| p == [255; 4]));
        }
        assert!(painter.paint(&wanted(long, 30)).is_none());
    }

    #[test]
    fn odd_names_do_no_harm() {
        let mut painter = Painter::new(Library::system());
        let odd = "</text><image href='/etc/passwd'/> & \u{0}\u{1b}[31m\n\u{fffe}\u{202e}x";
        assert!(painter.paint(&wanted(odd, 300)).is_some());
        assert_eq!(tidy(" a\n\tb\u{0} "), "a b");
        // Without a title, there is the name that the app goes by.
        assert!(painter.paint(&wanted("\n", 300)).is_some());
        assert!(painter.paint(&wanted("", 300)).is_some());
    }

    #[test]
    fn pictures_that_say_they_are_huge_are_left_alone() {
        let small = Pixmap::new(300, 100).unwrap().encode_png().unwrap();
        let icon = paint_png(&small, 48).unwrap();
        assert_eq!((icon.width(), icon.height()), (48, 48));
        let mut huge = small;
        huge[16..20].copy_from_slice(&60_000_u32.to_be_bytes());
        assert!(paint_png(&huge, 48).is_none());
        assert!(paint_png(b"\x89PNG", 48).is_none());
        assert!(paint_svg(b"<svg", &Options::default(), 48).is_none());
    }

    #[test]
    fn nothing_to_show_takes_no_room() {
        let mut style = Style::default();
        assert!(style.room() > f64::from(style.icon_size));
        (style.icons, style.names) = (false, Names::None);
        assert_eq!(style.room(), 0.0);
    }
}
