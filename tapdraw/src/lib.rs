//! What tapwm and its programs share: the icons of apps, names in the fonts of the system,
//! keyboard shortcuts as text, and changing the settings files.

use std::{collections::HashMap, sync::Arc, time::Instant};

pub use resvg::tiny_skia;
use resvg::{
    tiny_skia::{ColorU8, FilterQuality, Pixmap, PixmapMut, PixmapPaint, Transform},
    usvg::{
        fontdb::{self, Database},
        ImageHrefResolver, Options, Tree,
    },
};
use tracing::debug;

mod apps;
pub mod edid;
mod folders;
mod fonts;
mod icons;
mod keys;
#[cfg(feature = "portal")]
pub mod portal;
pub mod settings;
mod watch;
#[cfg(feature = "wayland")]
pub mod wayland;
mod window_icon;
pub use apps::App;
pub use folders::{config_dir, config_dir_in, data_dir, runtime_dir, state_dir};
pub use icons::{Entry, Library};
use icons::{Themes, FALLBACK_ICON};
pub use keys::{Keys, Modifier};
pub use watch::{file_version, FileVersion, Watch};
pub use window_icon::WindowIcon;

/// Parse `#RRGGBB` into `[r, g, b]`.
pub fn parse_hex_color(text: &str) -> Option<[u8; 3]> {
    let digits = text.strip_prefix('#').filter(|d| d.len() == 6)?;
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

/// Keep at most `max` entries in `map` and shrink excessive heap capacity.
pub fn trim_map<K: Eq + std::hash::Hash, V>(map: &mut HashMap<K, V>, max: usize) {
    if map.len() > max {
        let mut left = max;
        map.retain(|_, _| {
            let keep = left > 0;
            left = left.saturating_sub(1);
            keep
        });
    }
    if map.capacity() > max.saturating_mul(2) {
        map.shrink_to(max);
    }
}

/// Longer names are cut before looking at how wide they are.
const LONGEST: usize = 200;
/// Largest side of a PNG file, in pixels.
const LARGEST_PNG: u32 = 1024;

/// How to write a name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Font {
    /// In logical pixels.
    pub size: u32,
    /// 400 is normal and 700 is bold.
    pub weight: u32,
    /// Red, green and blue.
    pub color: [u8; 3],
}

/// Finds and paints things, and remembers them.
pub struct Painter {
    library: Library,
    options: Options<'static>,
    entries: HashMap<String, Entry>,
    /// What to look in for icons, by the theme that was asked for.
    themes: HashMap<String, Themes>,
    /// By app, theme and size.
    icons: HashMap<(String, String, u32), Option<Pixmap>>,
    /// The same for icons that do not belong to an app, by name.
    named: HashMap<(String, String, u32), Option<Pixmap>>,
    /// The fonts there are, without their files.
    fonts: Option<Arc<Database>>,
    spare_font: Option<&'static [u8]>,
}

impl Painter {
    pub fn new(library: Library) -> Self {
        let mut options = Options {
            // An icon has no business reading other files.
            image_href_resolver: ImageHrefResolver {
                resolve_data: ImageHrefResolver::default_data_resolver(),
                resolve_string: Box::new(|_, _| None),
            },
            font_resolver: fonts::shared(),
            ..Options::default()
        };
        options.font_family = "sans-serif".into();
        Self {
            library,
            options,
            entries: HashMap::new(),
            themes: HashMap::new(),
            icons: HashMap::new(),
            named: HashMap::new(),
            fonts: None,
            spare_font: None,
        }
    }

    /// Use the font in this file for what the fonts of the system do not have, or if there are
    /// none.
    pub fn with_spare_font(mut self, file: &'static [u8]) -> Self {
        self.spare_font = Some(file);
        self
    }

    /// What an app calls itself.
    pub fn app_name(&mut self, app_id: &str) -> Option<String> {
        self.entry(app_id).name
    }

    fn entry(&mut self, app_id: &str) -> Entry {
        let library = &self.library;
        let new = || library.entry(app_id);
        self.entries
            .entry(app_id.into())
            .or_insert_with(new)
            .clone()
    }

    /// Trim cached icons, themes, and desktop entries while keeping recent ones warm so reopening
    /// after idle avoids hitches.
    pub fn rest(&mut self) {
        const REST_ENTRIES: usize = 128;
        const REST_THEMES: usize = 4;
        const REST_ICONS: usize = 64;
        const REST_NAMED: usize = 64;
        trim_map(&mut self.entries, REST_ENTRIES);
        trim_map(&mut self.themes, REST_THEMES);
        trim_map(&mut self.icons, REST_ICONS);
        trim_map(&mut self.named, REST_NAMED);
    }

    fn load_fonts(&mut self) {
        if self.fonts.is_some() {
            return;
        }
        let start = Instant::now();
        let mut fonts = Database::new();
        fonts.load_system_fonts();
        if let Some(file) = self.spare_font {
            // It is part of the program, so it does not have to be copied.
            fonts.load_font_source(fontdb::Source::Binary(Arc::new(file)));
        }
        let found = |fonts: &Database, family| {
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
        let fonts = Arc::new(fonts);
        self.options.fontdb = fonts.clone();
        self.fonts = Some(fonts);
    }

    /// The icon of an app, as a square with sides of this many pixels. `theme` may be empty for
    /// the one that GTK apps use.
    pub fn icon(&mut self, app_id: &str, theme: &str, size: u32) -> Option<Pixmap> {
        self.window_icon(app_id, None, theme, size)
    }

    /// The same for a window, whose app may have sent an icon. That one is only for apps without
    /// an installed icon, because some send a worse one, such as that of the browser for a web
    /// app.
    pub fn window_icon(
        &mut self,
        app_id: &str,
        sent: Option<&WindowIcon>,
        theme: &str,
        size: u32,
    ) -> Option<Pixmap> {
        self.installed_icon(app_id, theme, size)
            .or_else(|| {
                let sent = sent?;
                let named = self.named_icon(sent.name(), theme, size);
                named.or_else(|| shrink(sent.picture()?.clone(), size))
            })
            .or_else(|| self.named_icon(FALLBACK_ICON, theme, size))
    }

    fn named_icon(&mut self, name: &str, theme: &str, size: u32) -> Option<Pixmap> {
        let key = (name.to_string(), theme.to_string(), size);
        if let Some(icon) = self.named.get(&key) {
            return icon.clone();
        }
        let icon = self.other_icon(name, theme, size);
        self.named.insert(key, icon.clone());
        icon
    }

    fn installed_icon(&mut self, app_id: &str, theme: &str, size: u32) -> Option<Pixmap> {
        let key = (app_id.to_string(), theme.to_string(), size);
        if let Some(icon) = self.icons.get(&key) {
            return icon.clone();
        }
        let entry = self.entry(app_id);
        let library = &self.library;
        let themes = self.themes.entry(theme.into());
        let themes = themes.or_insert_with(|| library.themes(theme));
        let file = library.icon(app_id, &entry, themes, size);
        let icon = file.and_then(|(bytes, svg)| {
            let icon = if svg {
                paint_svg(&bytes, &self.options, size)
            } else {
                paint_png(&bytes, size)
            };
            if icon.is_none() {
                debug!(app_id, "could not read the icon");
            }
            icon
        });
        self.icons.insert(key, icon.clone());
        icon
    }

    /// An icon that is not the one of an app, by its name in the theme or the path of its file.
    pub fn other_icon(&mut self, name: &str, theme: &str, size: u32) -> Option<Pixmap> {
        let library = &self.library;
        let themes = self.themes.entry(theme.into());
        let themes = themes.or_insert_with(|| library.themes(theme));
        let (bytes, svg) = library.other_icon(name, themes, size)?;
        if svg {
            paint_svg(&bytes, &self.options, size)
        } else {
            paint_png(&bytes, size)
        }
    }

    /// Lay out a name, with its end cut off if it is wider than `room`.
    pub fn fit(&mut self, name: &str, font: Font, room: f64) -> Option<Text> {
        self.load_fonts();
        let whole = self.lay_out(name, font)?;
        if whole.width <= room {
            return Some(whole);
        }
        let letters: Vec<char> = name.chars().collect();
        let (mut fits, mut too_many) = (0, letters.len());
        let mut best = None;
        while too_many - fits > 1 {
            let middle = (fits + too_many) / 2;
            let start: String = letters[..middle].iter().collect();
            let text = self.lay_out(&format!("{}…", start.trim_end()), font);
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

    fn lay_out(&mut self, name: &str, font: Font) -> Option<Text> {
        let name = name
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let Font {
            size,
            weight,
            color: [r, g, b],
        } = font;
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'>\
             <text font-family='sans-serif' font-size='{size}' \
             font-weight='{weight}' fill='rgb({r},{g},{b})'>{name}</text></svg>"
        );
        let tree = Tree::from_str(&svg, &self.options)
            .inspect_err(|err| debug!(%err, "could not lay out a name"))
            .ok()?;
        // It has the files that this name needed, for the next one.
        self.options.fontdb = tree.fontdb().clone();
        let place = tree.root().abs_bounding_box()?;
        let (left, width) = (f64::from(place.left()), f64::from(place.width()));
        // No font has any of the letters.
        (width > 0.0 && !tree.root().children().is_empty()).then_some(Text { tree, left, width })
    }
}

/// A name that can be drawn.
pub struct Text {
    tree: Tree,
    /// Where the first letter starts.
    left: f64,
    /// In logical pixels.
    pub width: f64,
}

impl Text {
    /// Draw it from `x` with its baseline at `y`, in logical pixels.
    pub fn draw(&self, canvas: &mut PixmapMut, x: f64, y: f64, scale: f64) {
        let to = Transform::from_translate((x - self.left) as f32, y as f32)
            .post_scale(scale as f32, scale as f32);
        resvg::render(&self.tree, to, canvas);
    }
}

/// Paint a symbol from the path of an SVG with lines, on a square with sides of 24. `size` is in
/// pixels.
pub fn symbol(path: &str, size: u32, [r, g, b]: [u8; 3]) -> Option<Pixmap> {
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24'>\
         <path d='{path}' fill='none' stroke='rgb({r},{g},{b})' stroke-width='2' \
         stroke-linecap='round' stroke-linejoin='round'/></svg>"
    );
    paint_svg(svg.as_bytes(), &Options::default(), size)
}

/// A picture from red, green, blue and alpha, as a square with sides of this many pixels.
pub fn picture((width, height): (u32, u32), pixels: &[u8], side: u32) -> Option<Pixmap> {
    let mut picture = Pixmap::new(width, height)?;
    if pixels.len() != picture.data().len() {
        return None;
    }
    for (to, from) in picture.pixels_mut().iter_mut().zip(pixels.chunks_exact(4)) {
        *to = ColorU8::from_rgba(from[0], from[1], from[2], from[3]).premultiply();
    }
    shrink(picture, side)
}

/// Apps can put anything in a title, such as line breaks.
pub fn tidy(name: &str) -> String {
    let name: String = name
        .chars()
        .take(LONGEST)
        .map(|c| if c.is_control() { ' ' } else { c })
        // XML does not allow these two.
        .filter(|c| !matches!(c, '\u{fffe}' | '\u{ffff}'))
        .collect();
    name.split_whitespace().collect::<Vec<_>>().join(" ")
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
    shrink(Pixmap::decode_png(bytes).ok()?, side)
}

pub(crate) fn shrink(mut picture: Pixmap, side: u32) -> Option<Pixmap> {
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

    #[test]
    fn apps_cannot_break_anything_with_a_name() {
        assert_eq!(tidy(" a\n\tb\u{0} "), "a b");
        assert_eq!(tidy(&"x".repeat(1000)).len(), LONGEST);
    }

    #[test]
    fn icons_from_apps_only_fill_gaps() {
        let dir = tempfile::tempdir().unwrap();
        let icons = dir.path().join("icons/hicolor/scalable/apps");
        std::fs::create_dir_all(&icons).unwrap();
        let add = |name: &str, color: &str| {
            let svg = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'>\
                 <rect width='16' height='16' fill='{color}'/></svg>"
            );
            std::fs::write(icons.join(format!("{name}.svg")), svg).unwrap();
        };
        let (red, green, blue, white) = ([255, 0, 0], [0, 255, 0], [0, 0, 255], [255; 3]);
        add("installed", "#f00");
        add("themed", "#0f0");
        let mut picture = Pixmap::new(300, 300).unwrap();
        picture.fill(tiny_skia::Color::from_rgba8(0, 0, 255, 255));
        let sent = |name: &str| WindowIcon::new(name, Some(picture.clone()));
        let color = |app_id: &str, sent: Option<WindowIcon>| {
            let mut painter = Painter::new(Library::of(vec![dir.path().into()]));
            let icon = painter.window_icon(app_id, sent.as_ref(), "", 16)?;
            let pixel = icon.pixel(8, 8)?;
            Some([pixel.red(), pixel.green(), pixel.blue()])
        };
        assert_eq!(color("installed", sent("themed")), Some(red));
        assert_eq!(color("other", sent("themed")), Some(green));
        // An app cannot have any file shown.
        let path = icons.join("themed.svg").display().to_string();
        for name in ["", "missing", &path] {
            assert_eq!(color("other", sent(name)), Some(blue), "{name}");
        }
        assert_eq!(WindowIcon::new(&path, None), None);
        assert_eq!(color("other", None), None);
        add(FALLBACK_ICON, "#fff");
        assert_eq!(color("other", None), Some(white));
        assert_eq!(color("other", sent("")), Some(blue));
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
}
