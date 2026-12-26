//! Draws the bar into memory.

use std::collections::HashMap;

use tapdraw::{
    tidy,
    tiny_skia::{
        BlendMode, Color as Ink, FillRule, FilterQuality, LineCap, Paint, Path, PathBuilder,
        Pixmap, PixmapPaint, Stroke, Transform,
    },
    Font, Library, Painter,
};

use crate::{
    clock::Now,
    config::{Color, Colors, Config, Icons},
    map::{self, Look, Piece, Rect, Strip, Window, FOOT, RIM},
    sheet::{Action, Row, Sheet, LINE, PADDING},
    tray::{Icon, Item, Mark},
};

mod finder;
mod lock;
mod note;
mod panel;
mod radios;

pub use lock::{Field, FIELD, LOCK_CLOCK};
pub use note::BubbleText;

/// Sizes in logical pixels.
const ICON: f64 = 16.0;
const ICON_GROWN: f64 = 24.0;
const ICON_FOOT: f64 = 18.0;
const TEXT: u32 = 14;
const WEIGHT: u32 = 600;
/// Space between an icon and a name, and at both ends of them.
const BETWEEN: f64 = 7.0;
const ENDS: f64 = 12.0;
/// Corners of the pieces: thin, large, with previews. And where two windows share a page.
const CORNERS: (f64, f64, f64) = (12.0, 18.0, 20.0);
const INNER_CORNER: f64 = 4.0;
/// Corners of the pictures.
const PICTURE_CORNER: f64 = 15.0;
/// A title that is cut has to leave this much to read.
const LEAST_TITLE: f64 = 90.0;
/// The card that shows up under the mouse: its picture, and the space below it.
const HOVER: (f64, f64) = (256.0, 160.0);
const HOVER_GAP: f64 = 8.0;
/// How much lighter a piece gets under the mouse.
const HIGHLIGHT: f64 = 0.1;

/// The clock: space at both ends, and the size of the battery.
const CLOCK_ENDS: f64 = 14.0;
const BATTERY: (f64, f64) = (20.0, 11.0);
/// A battery with less than this gets another color.
const LOW: u32 = 15;
const BOLT: &str = "M13 3L6 13h5l-1 8 8-11h-6z";

/// Menus: how wide they can be, and what a row needs beside its name.
const SHEET: (f64, f64) = (190.0, 330.0);
const SHEET_ENDS: f64 = 18.0;
const SHEET_MARK: f64 = 26.0;
/// How much of an entry shows that cannot be chosen.
const FAINT: f64 = 0.45;

/// The preview of a window under the mouse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hover {
    pub window: u32,
    /// Its middle.
    pub x: f64,
    pub on_close: bool,
}

/// Where the parts of such a preview go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoverPlaces {
    pub card: Rect,
    pub picture: Rect,
    pub close: Rect,
}

pub fn hover_places(look: &Look, x: f64) -> HoverPlaces {
    let (w, h) = (HOVER.0 + 2.0 * RIM, HOVER.1 + RIM + FOOT);
    let most = (look.width - w - map::SIDE).max(map::SIDE);
    let card = Rect {
        x: (x - w / 2.0).clamp(map::SIDE, most),
        y: map::frame(look).y - HOVER_GAP - h,
        w,
        h,
    };
    let picture = Rect {
        x: card.x + RIM,
        y: card.y + RIM,
        w: HOVER.0,
        h: HOVER.1,
    };
    let close = Rect {
        x: card.right() - FOOT - RIM,
        y: card.y + h - FOOT,
        w: FOOT + RIM,
        h: FOOT,
    };
    HoverPlaces {
        card,
        picture,
        close,
    }
}

/// While the previews open, a strip lower than this has nothing worth looking at.
const LEAST_PICTURE: f64 = 48.0;

/// Where the picture of a window goes on its piece, if there is room for one.
pub fn picture(piece: &Piece, look: &Look) -> Option<Rect> {
    let place = piece.place;
    piece.window?;
    let picture = Rect {
        x: place.x + RIM,
        y: place.y + RIM,
        w: place.w - 2.0 * RIM,
        h: place.h - RIM - FOOT,
    };
    (look.open > 0.0 && picture.h > LEAST_PICTURE && picture.w > RIM).then_some(picture)
}

/// Everything to draw.
pub struct Scene<'a> {
    pub strip: &'a Strip,
    pub needs: &'a [f64],
    pub pieces: &'a [Piece],
    pub look: Look,
    /// The piece under the mouse.
    pub pointed: Option<usize>,
    pub hover: Option<Hover>,
    pub now: Option<&'a Now>,
}

/// A name as a picture.
#[derive(Clone)]
struct Label {
    picture: Pixmap,
    /// In logical pixels.
    width: f64,
}

type LabelKey = (String, Color, u32);

/// Size in logical pixels, and weight.
type Style = (u32, u32);
const NORMAL: Style = (TEXT, WEIGHT);

/// Icons and names, which are painted once and then kept. Shared by all screens.
pub struct Labels {
    library: Library,
    painter: Option<Painter>,
    colors: Colors,
    icons: Icons,
    icon_theme: String,
    app_names: HashMap<String, String>,
    names: HashMap<LabelKey, Option<Label>>,
    /// Text that does not stay for long.
    texts: HashMap<(LabelKey, Style), Option<Label>>,
    /// The part of it that fits into a room.
    fitting: HashMap<(String, Style, i32), Option<String>>,
    symbols: HashMap<(&'static str, u32, Color), Option<Pixmap>>,
    /// Icons from the tray, by size.
    others: HashMap<(Icon, u32), Option<Pixmap>>,
    /// Longest names that fit, by name and room.
    cut: HashMap<(String, i32), Option<String>>,
    /// By app, size and whether it is the active one.
    pictures: HashMap<(String, u32, bool), Option<Pixmap>>,
}

/// The canvas has red and blue the other way around, as screens want it.
fn ink(color: Color, alpha: f64) -> Ink {
    let part = |value: u8| f32::from(value) / 255.0;
    let [r, g, b] = color.map(part);
    Ink::from_rgba(b, g, r, alpha.clamp(0.0, 1.0) as f32).unwrap_or(Ink::BLACK)
}

fn mix(a: Color, b: Color, part: f64) -> Color {
    std::array::from_fn(|i| {
        let (a, b) = (f64::from(a[i]), f64::from(b[i]));
        (a + (b - a) * part.clamp(0.0, 1.0)).round() as u8
    })
}

fn swap(picture: &mut Pixmap) {
    for pixel in picture.data_mut().chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
}

/// Paint an icon with two colors, `dark` where it is darkest and `light` where it is lightest.
fn tint(icon: &mut Pixmap, dark: Color, light: Color) {
    let lightness = |pixel: &[u8]| {
        let [r, g, b, a] = [0, 1, 2, 3].map(|i| f64::from(pixel[i]));
        (0.3 * r + 0.59 * g + 0.11 * b) / a.max(1.0)
    };
    let (mut low, mut high) = (1.0_f64, 0.0_f64);
    for pixel in icon.data().chunks_exact(4).filter(|p| p[3] > 200) {
        low = low.min(lightness(pixel));
        high = high.max(lightness(pixel));
    }
    let range = high - low;
    for pixel in icon.data_mut().chunks_exact_mut(4) {
        let part = if range > 0.1 {
            (lightness(pixel) - low) / range
        } else {
            // It has one color only, as symbols do.
            1.0
        };
        let alpha = f64::from(pixel[3]) / 255.0;
        for (old, new) in pixel.iter_mut().zip(mix(dark, light, part)) {
            *old = (f64::from(new) * alpha).round() as u8;
        }
    }
}

impl Labels {
    /// `library` is where the apps are installed.
    pub fn new(config: &Config, library: &Library) -> Self {
        Self {
            library: library.clone(),
            painter: None,
            colors: config.colors,
            icons: config.icons,
            icon_theme: config.icon_theme.clone(),
            app_names: HashMap::new(),
            names: HashMap::new(),
            texts: HashMap::new(),
            fitting: HashMap::new(),
            symbols: HashMap::new(),
            others: HashMap::new(),
            cut: HashMap::new(),
            pictures: HashMap::new(),
        }
    }

    fn painter(&mut self) -> &mut Painter {
        self.painter
            .get_or_insert_with(|| Painter::new(self.library.clone()))
    }

    /// Give the memory for fonts back until there is something new to paint.
    pub fn rest(&mut self) {
        self.painter = None;
        self.texts.clear();
        self.fitting.clear();
        self.symbols.clear();
        self.others.clear();
    }

    /// Text in any size, which is kept until `rest`.
    fn text(&mut self, text: &str, style: Style, color: Color, scale: u32) -> Option<Label> {
        let key = ((text.to_string(), color, scale), style);
        if let Some(label) = self.texts.get(&key) {
            return label.clone();
        }
        let label = self.paint_name(text, style, color, scale);
        self.texts.insert(key, label.clone());
        label
    }

    /// The same, but cut if it is wider than `room`. Returns what is left as well.
    fn text_within(
        &mut self,
        text: &str,
        (size, weight): Style,
        color: Color,
        (room, scale): (f64, u32),
    ) -> Option<(String, Label)> {
        let key = (text.to_string(), (size, weight), room as i32);
        if !self.fitting.contains_key(&key) {
            let font = Font {
                size,
                weight,
                color,
            };
            let whole = self.painter().fit(text, font, f64::INFINITY);
            let is_short = whole.is_some_and(|whole| whole.width <= room);
            let fits = if is_short {
                Some(text.to_string())
            } else {
                self.shorten(text, font, room)
            };
            self.fitting.insert(key.clone(), fits);
        }
        let fits = self.fitting.get(&key).cloned().flatten()?;
        let label = self.text(&fits, (size, weight), color, scale)?;
        Some((fits, label))
    }

    /// One of the drawings in `symbols`.
    fn symbol(
        &mut self,
        path: &'static str,
        size: f64,
        color: Color,
        scale: u32,
    ) -> Option<Pixmap> {
        let size = (size * f64::from(scale)).round() as u32;
        let new = || {
            let mut symbol = tapdraw::symbol(path, size, color);
            symbol.iter_mut().for_each(swap);
            symbol
        };
        let known = self.symbols.entry((path, size, color));
        known.or_insert_with(new).clone()
    }

    /// The icon of an app in the tray.
    fn tray_icon(&mut self, item: &Item, size: f64, scale: u32) -> Option<Pixmap> {
        let owner = &item.owner;
        let names = [owner.sandbox.as_deref(), owner.program.as_deref()];
        let app = names.into_iter().flatten().next().unwrap_or(&owner.id);
        self.loose_icon(&item.icon, size, scale)
            .or_else(|| self.icon(app, size, scale, false))
    }

    fn loose_icon(&mut self, icon: &Icon, size: f64, scale: u32) -> Option<Pixmap> {
        let size = (size * f64::from(scale)).round() as u32;
        let key = (icon.clone(), size);
        if let Some(known) = self.others.get(&key) {
            return known.clone();
        }
        let theme = self.icon_theme.clone();
        let named = (!icon.name.is_empty())
            .then(|| {
                self.painter()
                    .other_icon(&icon.name, &icon.theme_path, &theme, size)
            })
            .flatten();
        let mut painted = named.or_else(|| {
            let picture = icon.picture.as_ref()?;
            tapdraw::picture((picture.width, picture.height), &picture.pixels, size)
        });
        if let Some(painted) = &mut painted {
            if self.icons == Icons::Themed {
                tint(painted, self.colors.piece, self.colors.text);
            }
            swap(painted);
        }
        self.others.insert(key, painted.clone());
        painted
    }

    /// The width of the clock with the battery.
    pub fn clock_width(&mut self, now: &Now, scale: u32) -> f64 {
        let time = self.normal_width(&now.time, scale);
        let battery = now
            .battery
            .map_or(0.0, |_| BETWEEN + self.battery_width(now, scale));
        (time + battery + 2.0 * CLOCK_ENDS).ceil()
    }

    fn normal_width(&mut self, text: &str, scale: u32) -> f64 {
        let label = self.text(text, NORMAL, self.colors.text, scale);
        label.map_or(0.0, |label| label.width)
    }

    /// The width of what `Canvas::battery` draws.
    fn battery_width(&mut self, now: &Now, scale: u32) -> f64 {
        now.battery.map_or(0.0, |battery| {
            let text = format!("{}%", battery.percent);
            BATTERY.0 + 2.0 + BETWEEN + self.normal_width(&text, scale)
        })
    }

    pub fn is_awake(&self) -> bool {
        self.painter.is_some()
    }

    /// Forget what belongs to windows that are gone.
    pub fn keep<'a>(&mut self, strips: impl Iterator<Item = &'a Strip>) {
        let windows: Vec<&Window> = strips.flat_map(|strip| &strip.windows).collect();
        let is_app = |app: &str| windows.iter().any(|w| w.app_id == app);
        self.app_names.retain(|app, _| is_app(app));
        self.pictures.retain(|(app, ..), _| is_app(app));
        self.cut
            .retain(|(title, _), _| windows.iter().any(|w| w.title == *title));
        let mut known: Vec<&String> = self.app_names.values().collect();
        known.extend(self.cut.values().flatten());
        self.names
            .retain(|(name, ..), _| [NEW, SEARCH].contains(&&**name) || known.contains(&name));
    }

    /// What to call the app of a window.
    fn app_name(&mut self, window: &Window) -> String {
        if let Some(name) = self.app_names.get(&window.app_id) {
            return name.clone();
        }
        let known = self.painter().app_name(&window.app_id);
        let part = window.app_id.rsplit('.').next().unwrap_or_default();
        let name = tidy(known.as_deref().unwrap_or(part));
        self.app_names.insert(window.app_id.clone(), name.clone());
        name
    }

    fn name(&mut self, name: &str, color: Color, scale: u32) -> Option<Label> {
        let key = (name.to_string(), color, scale);
        if let Some(label) = self.names.get(&key) {
            return label.clone();
        }
        let label = self.paint_name(name, NORMAL, color, scale);
        self.names.insert(key, label.clone());
        label
    }

    fn paint_name(
        &mut self,
        name: &str,
        (size, weight): Style,
        color: Color,
        scale: u32,
    ) -> Option<Label> {
        let font = Font {
            size,
            weight,
            color,
        };
        let text = self.painter().fit(name, font, f64::INFINITY)?;
        let factor = f64::from(scale);
        // Letters can reach a little outside.
        let width = ((text.width + 2.0) * factor).ceil() as u32;
        let height = f64::from(size) * 1.6;
        let mut picture = Pixmap::new(width, (height * factor).ceil() as u32)?;
        let line = height / 2.0 + f64::from(size) * 0.35;
        text.draw(&mut picture.as_mut(), 1.0, line, factor);
        swap(&mut picture);
        Some(Label {
            picture,
            width: text.width,
        })
    }

    /// The title of a window for this much room, or the name of its app if too little of the
    /// title fits, or nothing.
    fn title(&mut self, window: &Window, room: f64) -> Option<String> {
        let key = (window.title.clone(), room as i32);
        if let Some(known) = self.cut.get(&key) {
            return known.clone();
        }
        let app = self.app_name(window);
        let font = Font {
            size: TEXT,
            weight: WEIGHT,
            color: [0; 3],
        };
        let title = tidy(&window.title);
        let whole = |labels: &mut Self, name: &str| {
            let text = labels.painter().fit(name, font, f64::INFINITY);
            text.is_some_and(|text| text.width <= room)
        };
        let fitting = if whole(self, &title) {
            Some(title)
        } else if room >= LEAST_TITLE {
            self.shorten(&title, font, room)
        } else {
            whole(self, &app).then_some(app)
        };
        self.cut.insert(key, fitting.clone());
        fitting
    }

    fn shorten(&mut self, title: &str, font: Font, room: f64) -> Option<String> {
        let letters: Vec<char> = title.chars().collect();
        let (mut fits, mut too_many) = (0, letters.len());
        while too_many - fits > 1 {
            let middle = (fits + too_many) / 2;
            let start = cut(&letters, middle);
            let text = self.painter().fit(&start, font, f64::INFINITY);
            if text.is_some_and(|text| text.width <= room) {
                fits = middle;
            } else {
                too_many = middle;
            }
        }
        (fits > 0).then(|| cut(&letters, fits))
    }

    /// The width that a piece needs to show a name, for each window and then the empty screen.
    pub fn needs(&mut self, strip: &Strip, scale: u32) -> Vec<f64> {
        let mut names: Vec<_> = strip.windows.iter().map(|w| self.app_name(w)).collect();
        names.push(NEW.into());
        let color = self.colors.text;
        let widths = names.iter().map(|name| {
            let width = self
                .name(name, color, scale)
                .map_or(0.0, |label| label.width);
            width + ICON_FOOT + BETWEEN + 2.0 * ENDS
        });
        widths.collect()
    }

    /// A name that is cut if it is longer than `room`.
    fn within(&mut self, name: &str, room: f64) -> Option<String> {
        let key = (name.to_string(), room as i32);
        if let Some(known) = self.cut.get(&key) {
            return known.clone();
        }
        let font = Font {
            size: TEXT,
            weight: WEIGHT,
            color: [0; 3],
        };
        let whole = self.painter().fit(name, font, f64::INFINITY);
        let fitting = match whole {
            Some(whole) if whole.width > room => self.shorten(name, font, room),
            whole => whole.map(|_| name.to_string()),
        };
        self.cut.insert(key, fitting.clone());
        fitting
    }

    /// The width that a menu needs.
    pub fn sheet_width(&mut self, sheet: &Sheet, scale: u32) -> f64 {
        let color = self.colors.text;
        let most = SHEET.1 - beside(&sheet.rows);
        let widths = sheet.rows.iter().map(|row| {
            let name = self.within(&tidy(&row.label), most);
            let label = name.and_then(|name| self.name(&name, color, scale));
            label.map_or(0.0, |label| label.width)
        });
        let widest = widths.fold(0.0, f64::max);
        (widest + beside(&sheet.rows)).ceil().max(SHEET.0)
    }

    /// Whether `icon` would have it at once, for an app that is not active.
    fn has_icon(&self, app_id: &str, size: f64, scale: u32) -> bool {
        let size = (size * f64::from(scale)).round() as u32;
        self.pictures
            .contains_key(&(app_id.to_string(), size, false))
    }

    fn icon(&mut self, app_id: &str, size: f64, scale: u32, active: bool) -> Option<Pixmap> {
        let size = (size * f64::from(scale)).round() as u32;
        let key = (app_id.to_string(), size, active);
        if let Some(icon) = self.pictures.get(&key) {
            return icon.clone();
        }
        let theme = self.icon_theme.clone();
        let mut icon = self.painter().icon(app_id, &theme, size);
        if let Some(icon) = &mut icon {
            let colors = self.colors;
            match (self.icons, active) {
                (Icons::Color, _) => {}
                (_, false) => tint(icon, colors.piece, colors.text),
                (_, true) => tint(icon, colors.active_text, colors.active),
            }
            swap(icon);
        }
        self.pictures.insert(key, icon.clone());
        icon
    }
}

/// What the rows of a menu need besides their names.
fn beside(rows: &[Row]) -> f64 {
    let left = if has_marks(rows) { SHEET_MARK } else { 0.0 };
    let has_more = |row: &Row| matches!(row.action, Some(Action::Into(_)));
    let right = if rows.iter().any(has_more) {
        SHEET_MARK
    } else {
        0.0
    };
    2.0 * SHEET_ENDS + left + right
}

/// Those that have one, and the way back, which has an arrow there.
fn has_marks(rows: &[Row]) -> bool {
    let is_marked = |row: &Row| row.mark != Mark::None || row.action == Some(Action::Back);
    rows.iter().any(is_marked)
}

fn cut(letters: &[char], count: usize) -> String {
    let start: String = letters[..count].iter().collect();
    format!("{}…", start.trim_end())
}

const NEW: &str = "New";
const SEARCH: &str = "Search apps";

/// Rows of the picture that changed, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rows {
    pub start: u32,
    pub end: u32,
}

impl Rows {
    pub fn and(self, other: Self) -> Self {
        Self {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }
}

/// The picture of one bar.
pub struct Canvas {
    pixels: Pixmap,
    scale: u32,
    /// The rows with anything on them.
    drawn: Rows,
}

impl Canvas {
    /// The size is in logical pixels.
    pub fn new(width: f64, height: f64, scale: u32) -> Option<Self> {
        let pixels = |length: f64| (length * f64::from(scale)).round() as u32;
        Some(Self {
            pixels: Pixmap::new(pixels(width), pixels(height))?,
            scale,
            drawn: Rows {
                start: 0,
                end: pixels(height),
            },
        })
    }

    /// In pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.pixels.width(), self.pixels.height())
    }

    /// Rows of blue, green, red and alpha.
    pub fn pixels(&self) -> &[u8] {
        self.pixels.data()
    }

    fn clear(&mut self, rows: Rows) {
        let row = self.pixels.width() as usize * 4;
        let (start, end) = (rows.start as usize * row, rows.end as usize * row);
        self.pixels.data_mut()[start..end].fill(0);
    }

    /// Draw everything anew. Returns what changed.
    pub fn draw(&mut self, labels: &mut Labels, scene: &Scene) -> Rows {
        self.clear(self.drawn);
        let look = &scene.look;
        let mut top = map::frame(look).y;
        // Widths are always on the move, but titles are only cut for where they end up.
        let last = |position: f64| {
            let strip = Strip {
                position,
                ..scene.strip.clone()
            };
            let open = Look { open: 1.0, ..*look };
            map::pieces(&strip, scene.needs, &open)
        };
        let others = if look.open > 0.0 {
            last(-1.0)
        } else {
            Vec::new()
        };
        for (index, piece) in scene.pieces.iter().enumerate() {
            let lit = scene.pointed == Some(index);
            match piece.window {
                Some(window) => {
                    let width = if look.open <= 0.0 {
                        0.0
                    } else if piece.glow > 0.5 {
                        last(piece.page as f64)[index].place.w
                    } else {
                        others[index].place.w
                    };
                    let window = &scene.strip.windows[window];
                    self.piece(labels, piece, (window, width), look, lit);
                }
                None => self.empty(labels, piece, look, lit),
            }
        }
        if let (Some(now), Some(place)) = (scene.now, map::clock(look)) {
            self.clock(labels, place, now, 1.0 - look.open);
        }
        if look.open > 0.0 {
            let place = map::search(look);
            top = top.min(place.y);
            self.search(labels, place, look.open);
        }
        if let Some(hover) = &scene.hover {
            let windows = &scene.strip.windows;
            if let Some(window) = windows.iter().find(|w| w.id == hover.window) {
                let places = hover_places(look, hover.x);
                top = top.min(places.card.y);
                self.hover(labels, window, &places, hover.on_close);
            }
        }
        let height = self.pixels.height();
        let start = ((top - 2.0).max(0.0) * f64::from(self.scale)) as u32;
        let now = Rows {
            start: start.min(height),
            end: height,
        };
        std::mem::replace(&mut self.drawn, now).and(now)
    }

    fn fill(&mut self, path: Option<Path>, color: Ink) {
        let mut paint = Paint {
            anti_alias: true,
            blend_mode: BlendMode::SourceOver,
            ..Paint::default()
        };
        paint.set_color(color);
        if let Some(path) = path {
            let to = self.to_pixels();
            self.pixels
                .fill_path(&path, &paint, FillRule::EvenOdd, to, None);
        }
    }

    fn stroke(&mut self, path: Option<Path>, width: f64, color: Ink) {
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        paint.set_color(color);
        let stroke = Stroke {
            width: width as f32,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        if let Some(path) = path {
            let to = self.to_pixels();
            self.pixels.stroke_path(&path, &paint, &stroke, to, None);
        }
    }

    fn to_pixels(&self) -> Transform {
        Transform::from_scale(self.scale as f32, self.scale as f32)
    }

    /// Put a picture with its middle at `(x, y)` and this height, both in logical pixels.
    fn put(&mut self, picture: &Pixmap, (x, y): (f64, f64), height: Option<f64>, alpha: f64) {
        if alpha <= 0.0 {
            return;
        }
        let factor = f64::from(self.scale);
        let (w, h) = (f64::from(picture.width()), f64::from(picture.height()));
        let zoom = height.map_or(1.0, |height| height * factor / h);
        let (left, top) = (x * factor - w * zoom / 2.0, y * factor - h * zoom / 2.0);
        let mut paint = PixmapPaint {
            opacity: alpha.min(1.0) as f32,
            ..PixmapPaint::default()
        };
        if (zoom - 1.0).abs() < 0.01 {
            let to = Transform::identity();
            let (left, top) = (left.round() as i32, top.round() as i32);
            self.pixels
                .draw_pixmap(left, top, picture.as_ref(), &paint, to, None);
        } else {
            paint.quality = FilterQuality::Bilinear;
            let zoom = zoom as f32;
            let to = Transform::from_scale(zoom, zoom).post_translate(left as f32, top as f32);
            self.pixels
                .draw_pixmap(0, 0, picture.as_ref(), &paint, to, None);
        }
    }

    /// The piece of a window: an icon, perhaps a name, and a hole for its picture.
    /// With previews it is `width` wide in the end.
    fn piece(
        &mut self,
        labels: &mut Labels,
        piece: &Piece,
        (window, width): (&Window, f64),
        look: &Look,
        lit: bool,
    ) {
        let colors = labels.colors;
        let place = piece.place;
        let mut color = mix(colors.piece, colors.active, piece.glow);
        if lit {
            let text = mix(colors.text, colors.active_text, piece.glow);
            color = mix(color, text, HIGHLIGHT);
        }
        let corner = corner(look).min(place.h / 2.0);
        let inner = INNER_CORNER + (RIM - INNER_CORNER) * look.open;
        let (left, right) = (
            if piece.joined.0 { inner } else { corner },
            if piece.joined.1 { inner } else { corner },
        );
        let mut path = PathBuilder::new();
        add_rounded(&mut path, place, [left, right, right, left]);
        let picture = picture(piece, look);
        if let Some(picture) = picture {
            let top = |joined| if joined { INNER_CORNER } else { PICTURE_CORNER };
            let corners = [top(piece.joined.0), top(piece.joined.1), 4.0, 4.0];
            add_rounded(&mut path, picture, corners);
        }
        self.fill(path.finish(), ink(color, 1.0));

        let middle = match picture {
            Some(picture) => (picture.y + picture.h + place.y + place.h) / 2.0,
            None => place.y + place.h / 2.0,
        };
        let is_open = look.open > 0.5;
        let (name, shown) = if is_open {
            let button = map::menu_button(place).filter(|_| window.has_menu);
            let ends = 2.0 * ENDS + button.map_or(0.0, |button| button.w - ENDS);
            let room = width - ends - ICON_FOOT - BETWEEN;
            let settled = ((piece.glow - 0.5).abs() * 2.0).min(1.0);
            let shown = (look.open - 0.5) * 2.0 * settled;
            (labels.title(window, room.floor()), shown)
        } else {
            let name = labels.app_name(window);
            (Some(name), piece.name * (1.0 - look.open * 2.0))
        };
        let name = name.filter(|_| shown > 0.0);
        let icon = if look.desktop || is_open {
            ICON_FOOT
        } else {
            ICON + (ICON_GROWN - ICON) * look.grown
        };
        let content = Content {
            middle,
            name,
            shown,
            glow: piece.glow,
            icon,
        };
        let button = map::menu_button(place).filter(|_| window.has_menu && is_open);
        let inner = Rect {
            w: place.w - button.map_or(0.0, |button| button.w - ENDS),
            ..place
        };
        self.icon_and_name(labels, &window.app_id, inner, &content);
        let text = mix(colors.text, colors.active_text, piece.glow);
        if let Some(button) = button {
            let mut dots = PathBuilder::new();
            for step in [-5.0, 0.0, 5.0] {
                let (x, y) = (button.x + button.w / 2.0, middle + step);
                dots.push_circle(x as f32, y as f32, 1.7);
            }
            self.fill(dots.finish(), ink(text, (look.open - 0.5) * 2.0));
        }
        if window.attention {
            let radius = 4.0;
            let inset = corner * 0.3 + radius;
            let (x, y) = (place.right() - inset, place.y + inset);
            let mut dot = PathBuilder::new();
            dot.push_circle(x as f32, y as f32, (radius + 1.5) as f32);
            self.fill(dot.finish(), ink(color, 1.0));
            let mut dot = PathBuilder::new();
            dot.push_circle(x as f32, y as f32, radius as f32);
            let color = mix(colors.active, colors.active_text, piece.glow);
            self.fill(dot.finish(), ink(color, 1.0));
        }
    }

    fn icon_and_name(&mut self, labels: &mut Labels, app_id: &str, place: Rect, what: &Content) {
        let colors = labels.colors;
        let scale = self.scale;
        let text = |labels: &mut Labels, color| {
            let name = what.name.as_ref()?;
            labels.name(name, color, scale)
        };
        let width = text(labels, colors.text).map_or(0.0, |label| label.width);
        // The icon moves aside for the name.
        let whole = what.icon + (BETWEEN + width) * what.shown;
        let left = place.x + (place.w - whole) / 2.0;
        // Those that are on their way to another size are not worth painting anew.
        let size = [ICON, ICON_FOOT, ICON_GROWN]
            .into_iter()
            .find(|size| *size >= what.icon - 0.01)
            .unwrap_or(ICON_GROWN);
        let at = (left + what.icon / 2.0, what.middle);
        let is_tiny = place.w < what.icon + 2.0;
        for (active, alpha) in [(false, 1.0), (true, what.glow)] {
            if alpha <= 0.0 || (!active && what.glow >= 1.0) || is_tiny {
                continue;
            }
            if let Some(icon) = labels.icon(app_id, size, scale, active) {
                self.put(&icon, at, Some(what.icon), alpha);
            }
        }
        let at = (left + what.icon + BETWEEN + width / 2.0, what.middle);
        let shown = what.shown * what.shown;
        for (color, alpha) in [
            (colors.text, 1.0 - what.glow),
            (colors.active_text, what.glow),
        ] {
            if alpha > 0.0 {
                if let Some(label) = text(labels, color) {
                    self.put(&label.picture, at, None, alpha * shown);
                }
            }
        }
    }

    /// The piece for the empty screen.
    fn empty(&mut self, labels: &mut Labels, piece: &Piece, look: &Look, lit: bool) {
        let colors = labels.colors;
        let place = piece.place;
        let corner = corner(look).min(place.h / 2.0);
        let mut path = PathBuilder::new();
        add_rounded(&mut path, place, [corner; 4]);
        let light = if lit { HIGHLIGHT } else { 0.0 };
        self.fill(path.finish(), ink(colors.active, piece.glow.max(light)));
        let line = 1.5;
        let inside = Rect {
            x: place.x + line / 2.0,
            y: place.y + line / 2.0,
            w: place.w - line,
            h: place.h - line,
        };
        let mut path = PathBuilder::new();
        add_rounded(&mut path, inside, [corner - line / 2.0; 4]);
        let color = mix(colors.outline, colors.active, piece.glow);
        self.stroke(path.finish(), line, ink(color, 1.0));

        let color = mix(colors.outline, colors.active_text, piece.glow);
        let label = labels.name(NEW, colors.outline, self.scale);
        let shown = piece.name.max(((look.open - 0.5) * 2.0).max(0.0));
        let width = label.as_ref().map_or(0.0, |label| label.width);
        let shown = if place.w < width + 34.0 { 0.0 } else { shown };
        let size = 10.0 + 4.0 * look.grown.max(look.open);
        let whole = size + (BETWEEN + width) * shown;
        let (x, y) = (
            place.x + (place.w - whole + size) / 2.0,
            place.y + place.h / 2.0,
        );
        let mut plus = PathBuilder::new();
        let arm = (size / 2.0) as f32;
        plus.move_to(x as f32 - arm, y as f32);
        plus.line_to(x as f32 + arm, y as f32);
        plus.move_to(x as f32, y as f32 - arm);
        plus.line_to(x as f32, y as f32 + arm);
        self.stroke(plus.finish(), 1.8, ink(color, 1.0));
        let at = (x + size / 2.0 + BETWEEN + width / 2.0, y);
        for (color, alpha) in [
            (colors.outline, 1.0 - piece.glow),
            (colors.active_text, piece.glow),
        ] {
            if let Some(label) = labels.name(NEW, color, self.scale) {
                self.put(&label.picture, at, None, alpha * shown * shown);
            }
        }
    }

    fn clock(&mut self, labels: &mut Labels, place: Rect, now: &Now, shown: f64) {
        let colors = labels.colors;
        let mut path = PathBuilder::new();
        add_rounded(&mut path, place, [CORNERS.0; 4]);
        self.fill(path.finish(), ink(colors.piece, shown));
        let middle = place.y + place.h / 2.0;
        let at = (place.x + CLOCK_ENDS, middle);
        self.write(labels, (&now.time, NORMAL), at, shown);
        if now.battery.is_some() {
            self.battery(labels, (place.right() - CLOCK_ENDS, middle), now, shown);
        }
    }

    /// Text that starts here. Returns its width.
    fn write(
        &mut self,
        labels: &mut Labels,
        (text, style): (&str, Style),
        (x, y): (f64, f64),
        shown: f64,
    ) -> f64 {
        let label = labels.text(text, style, labels.colors.text, self.scale);
        label.map_or(0.0, |label| {
            self.put(&label.picture, (x + label.width / 2.0, y), None, shown);
            label.width
        })
    }

    /// The battery and how full it is, up to `right`.
    fn battery(&mut self, labels: &mut Labels, (right, y): (f64, f64), now: &Now, shown: f64) {
        let Some(battery) = now.battery else { return };
        let colors = labels.colors;
        let text = format!("{}%", battery.percent);
        let label = labels.text(&text, NORMAL, colors.text, self.scale);
        let width = label.as_ref().map_or(0.0, |label| label.width);
        if let Some(label) = label {
            let at = (right - width / 2.0, y);
            self.put(&label.picture, at, None, shown);
        }
        let (w, h) = BATTERY;
        let x = right - width - BETWEEN - 2.0 - w;
        let outline = Rect {
            x: x + 0.75,
            y: y - h / 2.0 + 0.75,
            w: w - 1.5,
            h: h - 1.5,
        };
        let mut path = PathBuilder::new();
        add_rounded(&mut path, outline, [3.5; 4]);
        self.stroke(path.finish(), 1.5, ink(colors.text, 0.6 * shown));
        let level = Rect {
            x: x + 2.5,
            y: y - h / 2.0 + 2.5,
            w: ((w - 5.0) * f64::from(battery.percent) / 100.0).max(1.5),
            h: h - 5.0,
        };
        let knob = Rect {
            x: x + w + 0.75,
            y: y - 2.0,
            w: 1.75,
            h: 4.0,
        };
        let is_low = battery.percent <= LOW && !battery.charging;
        let color = if is_low { colors.active } else { colors.text };
        let mut path = PathBuilder::new();
        add_rounded(&mut path, level, [1.5; 4]);
        add_rounded(&mut path, knob, [0.8; 4]);
        self.fill(path.finish(), ink(color, shown));
        if battery.charging {
            let bolt = labels.symbol(BOLT, 15.0, colors.text, self.scale);
            if let Some(bolt) = bolt {
                // On the level it would not show, so it gets an edge.
                let mut round = PathBuilder::new();
                round.push_circle((x + w / 2.0) as f32, y as f32, 6.0);
                self.fill(round.finish(), ink(colors.piece, 0.8 * shown));
                self.put(&bolt, (x + w / 2.0, y), None, shown);
            }
        }
    }

    /// One pixel for a cover.
    pub fn shade(&mut self, shade: f64) -> Rows {
        self.pixels.fill(ink([0; 3], shade));
        Rows { start: 0, end: 1 }
    }

    /// What stands for searching.
    fn glass(&mut self, (x, y): (f64, f64), shown: f64, color: Color) {
        let (x, y) = (x as f32, y as f32);
        let mut glass = PathBuilder::new();
        glass.push_circle(x - 1.5, y - 1.5, 6.0);
        glass.move_to(x + 3.0, y + 3.0);
        glass.line_to(x + 7.5, y + 7.5);
        self.stroke(glass.finish(), 2.0, ink(color, shown));
    }

    fn search(&mut self, labels: &mut Labels, place: Rect, shown: f64) {
        let colors = labels.colors;
        let mut path = PathBuilder::new();
        add_rounded(&mut path, place, [place.h / 2.0; 4]);
        self.fill(path.finish(), ink(colors.piece, shown));
        self.glass(
            (place.x + 26.0, place.y + place.h / 2.0),
            shown,
            colors.text,
        );
        if let Some(label) = labels.name(SEARCH, colors.text, self.scale) {
            let at = (place.x + 46.0 + label.width / 2.0, place.y + place.h / 2.0);
            self.put(&label.picture, at, None, shown);
        }
    }

    /// Draw a menu, which has the whole canvas.
    pub fn sheet(&mut self, labels: &mut Labels, sheet: &Sheet) -> Rows {
        let all = Rows {
            start: 0,
            end: self.pixels.height(),
        };
        self.clear(all);
        let colors = labels.colors;
        let width = f64::from(self.pixels.width()) / f64::from(self.scale);
        let whole = Rect {
            w: width,
            h: sheet.height(),
            ..Rect::default()
        };
        let mut path = PathBuilder::new();
        add_rounded(&mut path, whole, [CORNERS.2; 4]);
        // It can be over a card, so it needs a color and an edge of its own.
        self.fill(
            path.finish(),
            ink(mix(colors.piece, colors.text, 0.07), 1.0),
        );
        let inner = Rect {
            x: 0.5,
            y: 0.5,
            w: whole.w - 1.0,
            h: whole.h - 1.0,
        };
        let mut edge = PathBuilder::new();
        add_rounded(&mut edge, inner, [CORNERS.2 - 0.5; 4]);
        self.stroke(edge.finish(), 1.0, ink(colors.text, 0.18));
        let left = if has_marks(&sheet.rows) {
            SHEET_ENDS + SHEET_MARK
        } else {
            SHEET_ENDS
        };
        let room = width - beside(&sheet.rows);
        for (index, (row, (top, height))) in sheet.rows.iter().zip(sheet.places()).enumerate() {
            if top + height < 0.0 || top > whole.h {
                continue;
            }
            let middle = top + height / 2.0;
            if row.line {
                let mut line = PathBuilder::new();
                line.move_to(SHEET_ENDS as f32, middle as f32);
                line.line_to((width - SHEET_ENDS) as f32, middle as f32);
                debug_assert_eq!(height, LINE);
                self.stroke(line.finish(), 1.0, ink(colors.text, 0.2));
                continue;
            }
            if sheet.lit == Some(index) {
                let light = Rect {
                    x: PADDING,
                    y: top,
                    w: width - 2.0 * PADDING,
                    h: height,
                };
                let mut path = PathBuilder::new();
                add_rounded(&mut path, light, [CORNERS.0; 4]);
                self.fill(path.finish(), ink(colors.text, HIGHLIGHT));
            }
            let shown = if row.action.is_some() { 1.0 } else { FAINT };
            let color = ink(colors.text, shown);
            let mark = ((SHEET_ENDS + 6.0) as f32, middle as f32);
            match (row.mark, &row.action) {
                (_, Some(Action::Back)) => self.arrow(mark, -1.0, color),
                (Mark::Check(true), _) => {
                    let mut check = PathBuilder::new();
                    check.move_to(mark.0 - 5.0, mark.1);
                    check.line_to(mark.0 - 1.5, mark.1 + 4.0);
                    check.line_to(mark.0 + 5.5, mark.1 - 4.0);
                    self.stroke(check.finish(), 2.0, color);
                }
                (Mark::Choice(true), _) => {
                    let mut dot = PathBuilder::new();
                    dot.push_circle(mark.0, mark.1, 4.0);
                    self.fill(dot.finish(), color);
                }
                _ => {}
            }
            if matches!(row.action, Some(Action::Into(_))) {
                let at = ((width - SHEET_ENDS - 4.0) as f32, middle as f32);
                self.arrow(at, 1.0, color);
            }
            let name = labels.within(&tidy(&row.label), room);
            let label = name.and_then(|name| labels.name(&name, colors.text, self.scale));
            if let Some(label) = label {
                let at = (left + label.width / 2.0, middle);
                self.put(&label.picture, at, None, shown);
            }
        }
        all
    }

    /// `way` is 1 for one that points to the right.
    fn arrow(&mut self, (x, y): (f32, f32), way: f32, color: Ink) {
        let mut arrow = PathBuilder::new();
        arrow.move_to(x - 2.5 * way, y - 5.0);
        arrow.line_to(x + 2.5 * way, y);
        arrow.line_to(x - 2.5 * way, y + 5.0);
        self.stroke(arrow.finish(), 1.8, color);
    }

    fn hover(&mut self, labels: &mut Labels, window: &Window, at: &HoverPlaces, on_close: bool) {
        let colors = labels.colors;
        let mut path = PathBuilder::new();
        add_rounded(&mut path, at.card, [CORNERS.2; 4]);
        let corners = [PICTURE_CORNER, PICTURE_CORNER, 4.0, 4.0];
        add_rounded(&mut path, at.picture, corners);
        self.fill(path.finish(), ink(colors.piece, 1.0));
        let middle = at.close.y + at.close.h / 2.0;
        let x = at.card.x + RIM + ENDS / 2.0;
        if let Some(icon) = labels.icon(&window.app_id, ICON_FOOT, self.scale, false) {
            self.put(&icon, (x + ICON_FOOT / 2.0, middle), Some(ICON_FOOT), 1.0);
        }
        let left = x + ICON_FOOT + BETWEEN;
        let name = labels.title(window, (at.close.x - left).floor());
        let label = name.and_then(|name| labels.name(&name, colors.text, self.scale));
        if let Some(label) = label {
            self.put(
                &label.picture,
                (left + label.width / 2.0, middle),
                None,
                1.0,
            );
        }
        let (cx, cy) = ((at.close.x + at.close.w / 2.0) as f32, middle as f32);
        if on_close {
            let mut circle = PathBuilder::new();
            circle.push_circle(cx, cy, 13.0);
            self.fill(circle.finish(), ink(colors.text, 0.15));
        }
        let mut cross = PathBuilder::new();
        for side in [-4.5, 4.5] {
            cross.move_to(cx - side, cy - 4.5);
            cross.line_to(cx + side, cy + 4.5);
        }
        self.stroke(cross.finish(), 1.8, ink(colors.text, 1.0));
    }
}

/// What is on a piece.
struct Content {
    /// The height of its middle.
    middle: f64,
    name: Option<String>,
    /// How much of the name there is to see.
    shown: f64,
    glow: f64,
    /// Size of the icon.
    icon: f64,
}

fn corner(look: &Look) -> f64 {
    let small = CORNERS.0 + (CORNERS.1 - CORNERS.0) * look.grown;
    small + (CORNERS.2 - small) * look.open
}

/// Corners from the top left on, clockwise.
fn add_rounded(path: &mut PathBuilder, place: Rect, corners: [f64; 4]) {
    /// Makes a curve like a quarter of a circle.
    const ARC: f32 = 0.5523;
    if place.w <= 0.0 || place.h <= 0.0 {
        return;
    }
    let most = place.w.min(place.h) / 2.0;
    let [a, b, c, d] = corners.map(|corner| corner.clamp(0.0, most) as f32);
    let (l, t) = (place.x as f32, place.y as f32);
    let (r, u) = (place.right() as f32, (place.y + place.h) as f32);
    let rest = 1.0 - ARC;
    path.move_to(l + a, t);
    path.line_to(r - b, t);
    path.cubic_to(r - b * rest, t, r, t + b * rest, r, t + b);
    path.line_to(r, u - c);
    path.cubic_to(r, u - c * rest, r - c * rest, u, r - c, u);
    path.line_to(l + d, u);
    path.cubic_to(l + d * rest, u, l, u - d * rest, l, u - d);
    path.line_to(l, t + a);
    path.cubic_to(l, t + a * rest, l + a * rest, t, l + a, t);
    path.close();
}
