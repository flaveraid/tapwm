//! Draws the bar into memory.

use std::{
    collections::{HashMap, HashSet},
    ops::{Deref, DerefMut},
    rc::Rc,
    time::{Duration, Instant},
};

use tapui::{
    canvas::{add_rounded, Canvas as Base_},
    labels::{
        behind, ink, mix, swap, Label, LabelKey, Labels as Base, Style, BATTERY, BETWEEN,
        CLOCK_ENDS, ENDS, HIGHLIGHT, NORMAL, TEXT, WEIGHT,
    },
};

use tapdraw::{
    tidy,
    tiny_skia::{Color as Ink, FilterQuality, PathBuilder, Pixmap, PixmapPaint, Transform},
    App, Font, Library,
};

use crate::{
    clock::Now,
    config::{Color, Colors, Config, Icons},
    glass::Shape,
    map::{self, Corner, Look, Piece, Rect, Strip, Window, FOOT, RIM},
    pills::{Face, Pill},
    progress::Progress,
    sheet::{Action, Row, Sheet, LINE, PADDING},
    tray::{Icon, Item, Mark, Status},
};

mod finder;
mod home;
mod note;
mod panel;
mod radios;
#[cfg(test)]
mod tests_canvas;

pub use finder::PATIENCE;
pub use note::BubbleText;
pub(crate) use radios::PLUS;
pub use tapui::canvas::Rows;

/// What the bar draws on.
pub struct Canvas(Base_);

impl Canvas {
    /// The size is in logical pixels.
    pub fn new(width: f64, height: f64, scale: u32) -> Self {
        Self(Base_::new(width, height, scale))
    }

    /// Describe a new picture. Returns whether it differs from the last one that was painted.
    pub fn describe(&mut self, draw: impl FnOnce(&mut Self)) -> bool {
        let _span = tap_profile::span("describe");
        self.0.begin();
        draw(self);
        self.0.is_new()
    }

    /// Paint this picture whole, whatever the last one was.
    pub fn paint_anew(&mut self, draw: impl FnOnce(&mut Self)) -> Vec<Rows> {
        self.0.forget();
        self.describe(draw);
        self.0.paint()
    }
}

impl Deref for Canvas {
    type Target = Base_;

    fn deref(&self) -> &Base_ {
        &self.0
    }
}

impl DerefMut for Canvas {
    fn deref_mut(&mut self) -> &mut Base_ {
        &mut self.0
    }
}

/// Sizes in logical pixels.
const ICON: f64 = 16.0;
const ICON_GROWN: f64 = 24.0;
const ICON_FOOT: f64 = 18.0;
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
/// How much what is done differs from the rest of a piece, and how wide stripes are.
const PROGRESS: f64 = 0.35;
const STRIPE: f64 = 7.0;

/// The symbol on the button for the on-screen keyboard.
const KEYS: f64 = 20.0;
/// Tray icons on the bar.
const TRAY: f64 = 20.0;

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
    pub pills: &'a [Pill],
    /// Tray icons that are pinned.
    pub tray: &'a [Item],
    /// What has a finger on it.
    pub pressed: Option<Corner>,
}

/// Icons and names, which are painted once and then kept. Shared by all screens.
/// Icons and names, besides the text that `tapui` keeps. Shared by all screens.
pub struct Labels {
    base: Base,
    icons: Icons,
    icon_theme: String,
    app_names: HashMap<String, String>,
    names: HashMap<LabelKey, Option<Label>>,
    /// Icons from the tray, by size.
    others: HashMap<(Icon, u32), Option<Rc<Pixmap>>>,
    /// Longest names that fit, by name and room.
    cut: HashMap<(String, i32), Option<String>>,
    /// The icons in the list of apps, by app and size. These stay, so that the list is whole at
    /// once when it shows again.
    listed: HashMap<(String, u32), Option<Rc<Pixmap>>>,
    /// The same in other sizes, by app, own size and new size. These do not stay for long.
    scaled: HashMap<(String, u32, u32), Option<Rc<Pixmap>>>,
    /// By app, size and whether it is the active one.
    pictures: HashMap<(String, u32, bool), Option<Rc<Pixmap>>>,
}

impl Deref for Labels {
    type Target = Base;

    fn deref(&self) -> &Base {
        &self.base
    }
}

impl DerefMut for Labels {
    fn deref_mut(&mut self) -> &mut Base {
        &mut self.base
    }
}

/// Whether an icon is a plain shape, by the name that such icons have in all themes. Programs are
/// expected to paint these in the color of their own text.
fn is_symbol(name: &str) -> bool {
    let name = name.strip_suffix(".svg").unwrap_or(name);
    name.ends_with("-symbolic")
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
        Self::with_colors(config, config.colors, library)
    }

    /// Like [`Self::new`], using an explicit resolved palette.
    pub fn with_colors(config: &Config, colors: Colors, library: &Library) -> Self {
        Self {
            base: Base::with_colors(colors, library),
            icons: config.icons,
            icon_theme: config.icon_theme.clone(),
            app_names: HashMap::new(),
            names: HashMap::new(),
            others: HashMap::new(),
            cut: HashMap::new(),
            listed: HashMap::new(),
            scaled: HashMap::new(),
            pictures: HashMap::new(),
        }
    }

    /// Give memory back until there is something new to paint. What the bar shows stays, so that
    /// a new minute does not read any files. `pinned` are the tray icons on it.
    pub fn rest(&mut self, pinned: &[Item]) {
        self.base.rest();
        self.others
            .retain(|(icon, _), _| pinned.iter().any(|item| item.icon == *icon));
        self.scaled.clear();
    }

    /// The width of a pill with this text.
    pub fn pill_width(&mut self, text: &str, scale: u32) -> f64 {
        let text = self.mark(text, NORMAL, scale);
        (text.map_or(0.0, |text| text.width) + 2.0 * ENDS).ceil()
    }

    /// The icon of an app in the tray.
    fn tray_icon(&mut self, item: &Item, size: f64, scale: u32) -> Option<Rc<Pixmap>> {
        let owner = &item.owner;
        let names = [owner.sandbox.as_deref(), owner.program.as_deref()];
        let app = names.into_iter().flatten().next().unwrap_or(&owner.id);
        self.loose_icon(&item.icon, size, scale)
            .or_else(|| self.icon(app, size, scale, false))
    }

    fn loose_icon(&mut self, icon: &Icon, size: f64, scale: u32) -> Option<Rc<Pixmap>> {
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
            if self.icons == Icons::Themed || is_symbol(&icon.name) {
                tint(painted, self.colors.piece, self.colors.text);
            }
            swap(painted);
        }
        let painted = painted.map(Rc::new);
        self.others.insert(key, painted.clone());
        painted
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
            .retain(|(name, ..), _| [HOME, SEARCH].contains(&&**name) || known.contains(&name));
    }

    /// What to call the app of a window.
    fn app_name(&mut self, window: &Window) -> String {
        if window.app_id.is_empty() {
            return window.title.clone();
        }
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
        let width = |labels: &mut Self, name: &str| {
            let text = labels.painter().fit(name, font, f64::INFINITY);
            text.map_or(f64::INFINITY, |text| text.width)
        };
        let whole = width(self, &title);
        let fitting = if whole <= room {
            Some(title)
        } else if room >= LEAST_TITLE {
            self.shorten(&title, font, (room, whole))
        } else {
            (width(self, &app) <= room).then_some(app)
        };
        self.cut.insert(key, fitting.clone());
        fitting
    }

    /// The width that a piece needs to show a name, for each window and then the empty screen.
    pub fn needs(&mut self, strip: &Strip, scale: u32) -> Vec<f64> {
        let mut names: Vec<_> = strip.windows.iter().map(|w| self.app_name(w)).collect();
        names.push(HOME.into());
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
            Some(whole) if whole.width > room => self.shorten(name, font, (room, whole.width)),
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

    /// Whether `listed_icon` has it at once.
    fn has_listed_icon(&self, app_id: &str, size: f64, scale: u32) -> bool {
        let size = (size * f64::from(scale)).round() as u32;
        self.listed.contains_key(&(app_id.to_string(), size))
    }

    /// An icon for the list of apps.
    fn listed_icon(&mut self, app_id: &str, size: f64, scale: u32) -> Option<Rc<Pixmap>> {
        let key = (app_id.to_string(), (size * f64::from(scale)).round() as u32);
        if let Some(icon) = self.listed.get(&key) {
            return icon.clone();
        }
        let icon = self.paint_icon(app_id, key.1, false).map(Rc::new);
        self.listed.insert(key, icon.clone());
        icon
    }

    /// The icon that `listed_icon` has in one size, scaled to another one. `None` means that this
    /// is not known yet, unless `may_paint` says to find out.
    fn scaled_icon(
        &mut self,
        app_id: &str,
        (own, wanted): (f64, f64),
        scale: u32,
        may_paint: bool,
    ) -> Option<Option<Rc<Pixmap>>> {
        let pixels = |size: f64| (size * f64::from(scale)).round().max(1.0) as u32;
        let (own_pixels, side) = (pixels(own), pixels(wanted));
        if own_pixels == side {
            let is_known = self.has_listed_icon(app_id, own, scale);
            return (is_known || may_paint).then(|| self.listed_icon(app_id, own, scale));
        }
        let key = (app_id.to_string(), own_pixels, side);
        if let Some(icon) = self.scaled.get(&key) {
            return Some(icon.clone());
        }
        if !may_paint {
            return None;
        }
        self.wake();
        let icon = self.listed_icon(app_id, own, scale).and_then(|icon| {
            let mut scaled = Pixmap::new(side, side)?;
            let zoom = side as f32 / icon.height() as f32;
            let paint = PixmapPaint {
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            };
            let to = Transform::from_scale(zoom, zoom);
            scaled.draw_pixmap(0, 0, icon.as_ref().as_ref(), &paint, to, None);
            Some(Rc::new(scaled))
        });
        self.scaled.insert(key, icon.clone());
        Some(icon)
    }

    /// Have the icons of these apps ready, for as long as `patience` lasts. Returns whether all
    /// are there.
    pub fn prepare_listed(
        &mut self,
        apps: &[App],
        size: f64,
        scale: u32,
        patience: Duration,
    ) -> bool {
        let started = Instant::now();
        for app in apps {
            if !self.has_listed_icon(&app.id, size, scale) {
                if started.elapsed() >= patience {
                    return false;
                }
                self.listed_icon(&app.id, size, scale);
            }
        }
        true
    }

    pub fn forget_listed(&mut self) {
        self.listed.clear();
        self.scaled.clear();
    }

    /// Only keep the icons for a list of these apps, in these sizes.
    pub fn keep_listed(&mut self, apps: &[App], sizes: &[f64], scale: u32) {
        let pixels = |size: &f64| (size * f64::from(scale)).round() as u32;
        let sizes: Vec<u32> = sizes.iter().map(pixels).collect();
        let apps: HashSet<&str> = apps.iter().map(|app| app.id.as_str()).collect();
        self.listed
            .retain(|(app, of), _| sizes.contains(of) && apps.contains(app.as_str()));
    }

    fn icon(&mut self, app_id: &str, size: f64, scale: u32, active: bool) -> Option<Rc<Pixmap>> {
        let size = (size * f64::from(scale)).round() as u32;
        let key = (app_id.to_string(), size, active);
        if let Some(icon) = self.pictures.get(&key) {
            return icon.clone();
        }
        let icon = self.paint_icon(app_id, size, active).map(Rc::new);
        self.pictures.insert(key, icon.clone());
        icon
    }

    fn paint_icon(&mut self, app_id: &str, size: u32, active: bool) -> Option<Pixmap> {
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

const HOME: &str = "Home";
const SEARCH: &str = "Search apps";

impl Canvas {
    /// Draw a bar.
    pub fn bar(&mut self, labels: &mut Labels, scene: &Scene) {
        let look = &scene.look;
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
        let corners = map::corners(look, scene.pills);
        let shown = map::corner_shown(look);
        if let Some(place) = map::tray(&corners) {
            self.corner_piece(labels, place, labels.colors.piece, shown);
        }
        for (corner, place) in corners {
            let is_pressed = scene.pressed == Some(corner);
            match (corner, scene.now) {
                (Corner::Clock, Some(now)) => self.clock(labels, place, now, shown),
                (Corner::Clock, None) => {
                    self.corner_piece(labels, place, labels.colors.piece, shown)
                }
                (Corner::Keys, _) => self.keys_button(labels, place, shown),
                (Corner::Tray(index), _) => {
                    self.tray_button(labels, &scene.tray[index], (place, is_pressed), shown);
                }
                (Corner::Pill(index), _) => {
                    let shown = shown * look.pills_shown;
                    self.pill(labels, &scene.pills[index], (place, is_pressed), shown);
                }
            }
        }
        if look.open > 0.0 {
            self.search(labels, map::search(look), look.open);
        }
        if let Some(hover) = &scene.hover {
            let windows = &scene.strip.windows;
            if let Some(window) = windows.iter().find(|w| w.id == hover.window) {
                let places = hover_places(look, hover.x);
                self.hover(labels, window, &places, hover.on_close);
            }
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
        let picture = picture(piece, look);
        let hole = picture.map(|picture| {
            let top = |joined| if joined { INNER_CORNER } else { PICTURE_CORNER };
            Shape {
                place: picture,
                corners: [top(piece.joined.0), top(piece.joined.1), 4.0, 4.0],
            }
        });
        let shape = Shape {
            place,
            corners: [left, right, right, left],
        };
        // The one in use stands out more this way.
        let look_of = (labels.is_blurred, piece.glow, 1.0);
        self.fill_glass(shape, hole, color, look_of);
        if let Some(progress) = window.progress {
            let text = mix(colors.active, colors.active_text, piece.glow);
            self.progress(place, progress, ink(mix(color, text, PROGRESS), 1.0));
        }

        let middle = match picture {
            Some(picture) => (picture.y + picture.h + place.y + place.h) / 2.0,
            None => place.y + place.h / 2.0,
        };
        let is_open = look.open > 0.5;
        let (name, shown) = if is_open {
            let button = map::menu_button(place).filter(|_| window.in_tray);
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
        let button = map::menu_button(place).filter(|_| window.in_tray && is_open);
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

    /// Fill as much of a piece as an app is done with. Stripes are for when nobody knows. They do
    /// not move, as that would keep the processor busy for as long as the app is.
    fn progress(&mut self, place: Rect, progress: Progress, color: Ink) {
        let mut path = PathBuilder::new();
        let (top, end) = (place.y, place.y + place.h);
        match progress {
            Progress::Percent(percent) => {
                let w = place.w * f64::from(percent) / 100.0;
                add_rounded(&mut path, Rect { w, ..place }, [0.0; 4]);
            }
            Progress::Busy => {
                // They lean to the right. At the ends of the piece, there is only part of one.
                let mut x = place.x - place.h;
                while x < place.right() {
                    let across = [x, x + place.h, x + place.h + STRIPE, x + STRIPE];
                    let corners: Vec<_> = across.into_iter().zip([end, top, top, end]).collect();
                    let corners = cut_off(&corners, |x| x - place.x);
                    let corners = cut_off(&corners, |x| place.right() - x);
                    for (index, (x, y)) in corners.iter().enumerate() {
                        let (x, y) = (*x as f32, *y as f32);
                        if index == 0 {
                            path.move_to(x, y);
                        } else {
                            path.line_to(x, y);
                        }
                    }
                    path.close();
                    x += 2.0 * STRIPE;
                }
            }
        }
        self.fill_over(path.finish(), color);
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
        let label = labels.name(HOME, colors.outline, self.scale);
        let shown = piece.name.max(((look.open - 0.5) * 2.0).max(0.0));
        let width = label.as_ref().map_or(0.0, |label| label.width);
        let shown = if place.w < width + 34.0 { 0.0 } else { shown };
        let size = 12.0 + 4.0 * look.grown.max(look.open);
        let whole = size + (BETWEEN + width) * shown;
        let (x, y) = (
            place.x + (place.w - whole + size) / 2.0,
            place.y + place.h / 2.0,
        );
        let mut house = PathBuilder::new();
        let at = |across: f64, down: f64| ((x + across * size) as f32, (y + down * size) as f32);
        for line in [
            [at(-0.5, 0.02), at(0.0, -0.46), at(0.5, 0.02)].as_slice(),
            &[
                at(-0.34, -0.1),
                at(-0.34, 0.46),
                at(0.34, 0.46),
                at(0.34, -0.1),
            ],
        ] {
            house.move_to(line[0].0, line[0].1);
            for (x, y) in &line[1..] {
                house.line_to(*x, *y);
            }
        }
        self.stroke(house.finish(), 1.6, ink(color, 1.0));
        let at = (x + size / 2.0 + BETWEEN + width / 2.0, y);
        for (color, alpha) in [
            (colors.outline, 1.0 - piece.glow),
            (colors.active_text, piece.glow),
        ] {
            if let Some(label) = labels.name(HOME, color, self.scale) {
                self.put(&label.picture, at, None, alpha * shown * shown);
            }
        }
    }

    /// What is behind each of the things in the corner.
    fn corner_piece(&mut self, labels: &Labels, place: Rect, color: Color, shown: f64) {
        let corners = [CORNERS.0; 4];
        let shape = Shape { place, corners };
        self.fill_glass(shape, None, color, (labels.is_blurred, 0.0, shown));
    }

    /// The same with a light while a finger is on it.
    fn corner_button(&mut self, labels: &Labels, place: Rect, is_pressed: bool, shown: f64) {
        let light = if is_pressed { 0.3 } else { 0.0 };
        let color = mix(labels.colors.piece, labels.colors.text, light);
        self.corner_piece(labels, place, color, shown);
    }

    fn tray_button(
        &mut self,
        labels: &mut Labels,
        item: &Item,
        (place, is_pressed): (Rect, bool),
        shown: f64,
    ) {
        // The pill that it is in is there already.
        if is_pressed {
            self.corner_button(labels, place, true, shown);
        }
        self.tray_picture(labels, item, place, (TRAY, shown));
    }

    /// The icon of an app in the tray, or else the first letter of its name, and a dot if it wants
    /// to be looked at.
    fn tray_picture(
        &mut self,
        labels: &mut Labels,
        item: &Item,
        place: Rect,
        (size, shown): (f64, f64),
    ) {
        let colors = labels.colors;
        let middle = (place.x + place.w / 2.0, place.y + place.h / 2.0);
        if let Some(icon) = labels.tray_icon(item, size, self.scale) {
            self.put(&icon, middle, Some(size), shown);
        } else {
            let letter = item.title.trim().chars().next().unwrap_or('?');
            let letter = letter.to_uppercase().to_string();
            let style = ((size * 0.8) as u32, 600);
            if let Some(label) = labels.text(&letter, style, colors.text, self.scale) {
                self.put(&label.picture, middle, None, shown);
            }
        }
        if item.status == Status::NeedsAttention {
            let mut dot = PathBuilder::new();
            let inset = (place.h * 0.23).round();
            let (x, y) = (place.right() - inset, place.y + inset);
            dot.push_circle(x as f32, y as f32, (place.h * 0.09) as f32);
            self.fill(dot.finish(), ink(colors.active, shown));
        }
    }

    /// A shortcut, which is faint if the app in use does not have it.
    fn pill(
        &mut self,
        labels: &mut Labels,
        pill: &Pill,
        (place, is_pressed): (Rect, bool),
        shown: f64,
    ) {
        let colors = labels.colors;
        self.corner_button(labels, place, is_pressed && pill.works, shown);
        let shown = if pill.works { shown } else { shown * FAINT };
        let middle = (place.x + place.w / 2.0, place.y + place.h / 2.0);
        let picture = match &pill.face {
            Face::Text(text) => labels
                .mark(text, NORMAL, self.scale)
                .map(|label| label.picture),
            Face::Symbol(path) => labels.symbol(path, KEYS, colors.text, self.scale),
        };
        if let Some(picture) = picture {
            self.put(&picture, middle, None, shown);
        }
    }

    fn keys_button(&mut self, labels: &mut Labels, place: Rect, shown: f64) {
        self.corner_piece(labels, place, labels.colors.piece, shown);
        let color = labels.colors.text;
        if let Some(symbol) = labels.symbol(radios::KEYBOARD, KEYS, color, self.scale) {
            let middle = (place.x + place.w / 2.0, place.y + place.h / 2.0);
            self.put(&symbol, middle, None, shown);
        }
    }

    fn clock(&mut self, labels: &mut Labels, place: Rect, now: &Now, shown: f64) {
        self.corner_piece(labels, place, labels.colors.piece, shown);
        let middle = place.y + place.h / 2.0;
        // The time ends at the same place whatever it is, and the battery stays beside it.
        let room = labels.time_width(now, self.scale);
        let (_, width) = labels.steady(&now.time, NORMAL, self.scale);
        let end = place.x + CLOCK_ENDS + room;
        self.write_steady(labels, (&now.time, NORMAL), (end - width, middle), shown);
        if let Some(battery) = now.battery {
            let x = end + BETWEEN;
            self.battery_symbol(labels, (x, middle), battery, shown);
            let at = (x + BATTERY.0 + 2.0 + BETWEEN, middle);
            let text = format!("{}%", battery.percent);
            self.write_steady(labels, (&text, NORMAL), at, shown);
        }
    }

    /// One pixel for a cover.
    pub fn shade(&mut self, shade: f64) {
        self.fill_all(ink([0; 3], shade));
    }

    /// What stands for searching.
    fn magnifier(&mut self, (x, y): (f64, f64), shown: f64, color: Color) {
        let (x, y) = (x as f32, y as f32);
        let mut glass = PathBuilder::new();
        glass.push_circle(x - 1.5, y - 1.5, 6.0);
        glass.move_to(x + 3.0, y + 3.0);
        glass.line_to(x + 7.5, y + 7.5);
        self.stroke(glass.finish(), 2.0, ink(color, shown));
    }

    fn search(&mut self, labels: &mut Labels, place: Rect, shown: f64) {
        let colors = labels.colors;
        let corners = [place.h / 2.0; 4];
        let shape = Shape { place, corners };
        self.fill_glass(shape, None, colors.piece, (labels.is_blurred, 0.0, shown));
        self.magnifier(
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
    pub fn sheet(&mut self, labels: &mut Labels, sheet: &Sheet) {
        let colors = labels.colors;
        let width = f64::from(self.size().0) / f64::from(self.scale);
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
        let shape = Shape {
            place: at.card,
            corners: [CORNERS.2; 4],
        };
        let hole = Shape {
            place: at.picture,
            corners: [PICTURE_CORNER, PICTURE_CORNER, 4.0, 4.0],
        };
        let look_of = (labels.is_blurred, 0.0, 1.0);
        self.fill_glass(shape, Some(hole), colors.piece, look_of);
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
/// The part of a shape without holes or dents where `inside` is positive, which depends on how far
/// to the right a point is.
fn cut_off(corners: &[(f64, f64)], inside: impl Fn(f64) -> f64) -> Vec<(f64, f64)> {
    let mut left = Vec::new();
    for (index, a) in corners.iter().enumerate() {
        let b = corners[(index + 1) % corners.len()];
        let (from, to) = (inside(a.0), inside(b.0));
        if from >= 0.0 {
            left.push(*a);
        }
        if (from < 0.0) != (to < 0.0) {
            let part = from / (from - to);
            left.push((a.0 + (b.0 - a.0) * part, a.1 + (b.1 - a.1) * part));
        }
    }
    left
}

#[cfg(test)]
mod tests {
    use tapui::{clock::Battery, labels::cut};

    use super::*;

    #[test]
    fn what_is_cut_off_ends_at_the_line() {
        let square = [(0.0, 0.0), (0.0, 4.0), (4.0, 4.0), (4.0, 0.0)];
        let right = [(1.0, 4.0), (4.0, 4.0), (4.0, 0.0), (1.0, 0.0)];
        assert_eq!(cut_off(&square, |x| x - 1.0), right);
        assert_eq!(cut_off(&square, |x| x + 1.0), square);
        assert_eq!(cut_off(&square, |x| x - 5.0), []);
    }

    fn labels() -> Labels {
        Labels::new(&Config::default(), &Library::of(Vec::new()))
    }

    #[test]
    fn as_much_of_a_title_shows_as_there_is_room_for() {
        let mut labels = labels();
        let title = "Wiki: iiiiiiiiiiiiii and WWWWWWWWWWWW, about letters";
        let letters: Vec<char> = title.chars().collect();
        let font = Font {
            size: 14,
            weight: 600,
            color: [0; 3],
        };
        let width = |labels: &mut Labels, text: &str| {
            let text = labels.painter().fit(text, font, f64::INFINITY);
            text.unwrap().width
        };
        let whole = width(&mut labels, title);
        for room in [5.0, 40.0, 90.0, 150.0, 220.0, whole - 1.0] {
            let fits = |count: &usize| width(&mut labels, &cut(&letters, *count)) <= room;
            let count = (1..letters.len()).take_while(fits).last();
            let wanted = count.map(|count| cut(&letters, count));
            assert_eq!(labels.shorten(title, font, (room, whole)), wanted);
        }
    }

    #[test]
    fn the_clock_is_as_wide_at_any_time() {
        let mut labels = labels();
        let mut width = |time: &str, percent: u32, charging: bool| {
            let now = Now {
                time: time.into(),
                date: String::new(),
                battery: Some(Battery { percent, charging }),
            };
            labels.clock_width(&now, 2)
        };
        let twelve = width("11:11 AM", 11, false);
        assert_eq!(width("9:59 AM", 9, true), twelve);
        assert_eq!(width("10:00 PM", 100, false), twelve);
        let whole = width("11:11", 11, false);
        assert_eq!(width("8:08", 100, true), whole);
        assert_eq!(width("20:48", 5, false), whole);
    }

    #[test]
    fn a_new_minute_only_moves_what_changes() {
        let mut labels = labels();
        let mut places = |time| labels.steady(time, NORMAL, 1).0;
        let (before, after) = (places("11:11 PM"), places("12:48 PM"));
        assert_eq!(before.len(), 6);
        assert_eq!(before[5].0, "PM");
        let only_places = |parts: Vec<(String, f64)>| -> Vec<f64> {
            parts.into_iter().map(|(_, place)| place).collect()
        };
        assert_eq!(only_places(before), only_places(after));
    }

    #[test]
    fn icons_in_the_list_stay_for_the_next_time() {
        let mut labels = labels();
        let app = |id: &str| App {
            id: id.into(),
            ..App::default()
        };
        for (id, size) in [("a", 34.0), ("a", 28.0), ("gone", 34.0)] {
            labels.listed_icon(id, size, 2);
        }
        labels.keep(std::iter::empty());
        labels.keep_listed(&[app("a"), app("b")], &[34.0], 2);
        let tray = |name: &str| {
            let mut item = Item::default();
            item.icon.name = name.into();
            item
        };
        for name in ["pinned", "loose"] {
            labels.loose_icon(&tray(name).icon, 16.0, 2);
        }
        labels.rest(&[tray("pinned")]);
        let kept: Vec<_> = labels.others.keys().map(|(icon, _)| &*icon.name).collect();
        assert_eq!(kept, ["pinned"]);
        assert!(labels.has_listed_icon("a", 34.0, 2));
        assert!(!labels.has_listed_icon("a", 28.0, 2));
        assert!(!labels.has_listed_icon("gone", 34.0, 2));
        assert!(!labels.has_listed_icon("b", 34.0, 2));
    }

    #[test]
    fn icons_keep_their_colors_except_plain_shapes() {
        let dir = tempfile::tempdir().unwrap();
        let icons = dir.path().join("icons/hicolor/scalable/apps");
        std::fs::create_dir_all(&icons).unwrap();
        let red = "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'>\
            <rect width='16' height='16' fill='#f00'/></svg>";
        for name in ["app", "wifi-symbolic"] {
            std::fs::write(icons.join(format!("{name}.svg")), red).unwrap();
        }
        let library = Library::of(vec![dir.path().into()]);
        // In the middle, in the order that the screen wants.
        let color = |icon: Option<Rc<Pixmap>>| {
            let pixel = icon.unwrap().pixel(8, 8).unwrap();
            [pixel.blue(), pixel.green(), pixel.red()]
        };
        let named = |name: String| Icon {
            name,
            ..Icon::default()
        };
        let path = icons.join("wifi-symbolic.svg").display().to_string();
        for (settings, is_themed) in [("", false), ("icons = 'themed'", true)] {
            let (config, _) = Config::parse(settings, "");
            let (own, text) = ([255, 0, 0], config.colors.text);
            let app = if is_themed { text } else { own };
            let mut labels = Labels::new(&config, &library);
            assert_eq!(color(labels.icon("app", 16.0, 1, false)), app);
            assert_eq!(color(labels.listed_icon("app", 16.0, 1)), app);
            assert_eq!(color(labels.loose_icon(&named("app".into()), 16.0, 1)), app);
            for name in ["wifi-symbolic", &path] {
                let icon = labels.loose_icon(&named(name.into()), 16.0, 1);
                assert_eq!(color(icon), text, "{name}");
            }
        }
    }
}
