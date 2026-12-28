//! Draws the window into memory.

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use tapdraw::{
    tiny_skia::{
        Color as Ink, FillRule, FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder,
        Pattern, Pixmap, PixmapPaint, SpreadMode, Stroke, Transform,
    },
    Font, Library, Painter,
};
use tapui::{
    config::{Color, Colors},
    rect::Rect,
};

use crate::{
    pages::{Control, Item, Page},
    pictures::Pictures,
    regions::Area,
    search,
    view::{
        self, Body, Cell, Entry, Pick, Style, Thing, View, HEADER, HEADING, LABEL, NOTE, PAD, TITLE,
    },
};

/// So many texts are remembered.
const MOST_TEXTS: usize = 700;
/// How much less secondary text stands out.
const DIM: f64 = 0.68;
const HIGHLIGHT: f64 = 0.1;
const SMALL: Style = (12, 600);
/// How strongly something chosen has the color of the active window.
const ON: f64 = 0.32;
/// How much of its color something has that cannot be used.
const FADED: f64 = 0.5;
/// Corners of rows, at the ends of a group and between two.
const CORNERS: (f64, f64) = (20.0, 5.0);
const PICTURE_CORNER: f64 = 14.0;

/// Symbols of pages, on a square with sides of 24.
fn symbol(page: Page) -> &'static str {
    match page {
        Page::Wallpaper => "M4 5h16v14H4zM4 16l5-5 4 4 2-2 5 5M15.5 9h.01",
        Page::Bar => "M3 5h18v14H3zM8 16h8",
        Page::Shortcuts => "M9 9h6v6H9zM9 9V6.500A2.500 2.500 0 106.500 9zM15 9h2.500A2.500 2.500 0 1015 6.500zM15 15v2.500a2.500 2.500 0 102.500-2.500zM9 15H6.500A2.500 2.500 0 109 17.500z",
        Page::Gestures => "M9 12V5a1.5 1.5 0 013 0v6M12 10a1.5 1.5 0 013 0v1M15 11a1.5 1.5 0 013 0v4a6 6 0 01-6 6c-3 0-4-1-6-4l-2-3a1.5 1.5 0 012.500-1.500L9 15v-3",
        Page::Regions => "M4 5h16v14H4zM12 5v7h8",
        Page::Windows => "M4 5h16v14H4zM12 5v14",
        Page::Animations => "M4 12h9M4 7h5M4 17h5M12 6l6 6-6 6",
        Page::Screen => "M4 4h16v12H4zM9 20h6M12 16v4",
        Page::Power => "M13 3L5 14h6l-1 7 9-11h-7z",
        Page::Touchpad => "M4 5h16v14H4zM4 14h16M12 14v5",
        Page::Typing => "M3 6h18v12H3zM7 10h.01M11 10h.01M15 10h.01M8 14h8",
        Page::Size => "M3 6h18v12H3zM12 6v12M7 12h.01M17 12h.01",
        Page::Languages => "M12 3a9 9 0 100 18 9 9 0 000-18zM3 12h18M12 3c-5 5-5 13 0 18M12 3c5 5 5 13 0 18",
        Page::Locking => "M6 11h12v9H6zM8 11V8a4 4 0 018 0v3",
        Page::Programs => "M4 5h16v14H4zM8 10l3 2.500L8 15M13 15h3",
    }
}

const CROSS: &str = "M6 6l12 12M18 6L6 18";
/// Before the reason why something cannot be used.
const OFF: &str = "M12 3a9 9 0 100 18 9 9 0 000-18zM6 6l12 12";

/// A text as a picture.
#[derive(Clone)]
struct Label {
    picture: Arc<Pixmap>,
    width: f64,
}

/// Text, size and weight, color and scale.
type Key = (String, Style, Color, u32);

/// Paints texts and keeps them.
pub struct Texts {
    library: Library,
    painter: Option<Painter>,
    labels: HashMap<Key, Option<Label>>,
    widths: HashMap<(String, Style), f64>,
    /// Cut to a room.
    cut: HashMap<(String, Style, i32), String>,
    /// By path, size in pixels and color.
    symbols: HashMap<(&'static str, u32, Color), Option<Arc<Pixmap>>>,
}

impl Texts {
    pub fn new(library: Library) -> Self {
        Self {
            library,
            painter: None,
            labels: HashMap::new(),
            widths: HashMap::new(),
            cut: HashMap::new(),
            symbols: HashMap::new(),
        }
    }

    /// Give the memory for fonts and texts back until there is something new to paint.
    pub fn rest(&mut self) {
        self.painter.iter_mut().for_each(Painter::rest);
        self.labels.clear();
        self.symbols.clear();
    }

    fn symbol(&mut self, path: &'static str, size: u32, color: Color) -> Option<Arc<Pixmap>> {
        let new = || tapdraw::symbol(path, size, color).map(Arc::new);
        let known = self.symbols.entry((path, size, color));
        known.or_insert_with(new).clone()
    }

    fn painter(&mut self) -> &mut Painter {
        self.painter
            .get_or_insert_with(|| Painter::new(self.library.clone()))
    }

    pub fn width(&mut self, text: &str, (size, weight): Style) -> f64 {
        let key = (text.to_string(), (size, weight));
        if let Some(width) = self.widths.get(&key) {
            return *width;
        }
        let font = Font {
            size,
            weight,
            color: [0; 3],
        };
        let text = self.painter().fit(text, font, f64::INFINITY);
        let width = text.map_or(0.0, |text| text.width);
        if self.widths.len() > 4 * MOST_TEXTS {
            self.widths.clear();
        }
        self.widths.insert(key, width);
        width
    }

    /// The same, but with the spaces at the end.
    fn length(&mut self, text: &str, style: Style) -> f64 {
        self.width(&format!("{}.", spaced(text)), style) - self.width(".", style)
    }

    /// What fits into a room.
    fn within(&mut self, text: &str, style: Style, room: f64) -> String {
        if self.width(text, style) <= room {
            return text.into();
        }
        let key = (text.to_string(), style, room as i32);
        if let Some(cut) = self.cut.get(&key) {
            return cut.clone();
        }
        let letters: Vec<char> = text.chars().collect();
        let (mut fits, mut too_many) = (0, letters.len());
        let shorter = |count: usize| {
            let start: String = letters[..count].iter().collect();
            format!("{}…", start.trim_end())
        };
        while too_many - fits > 1 {
            let middle = (fits + too_many) / 2;
            if self.width(&shorter(middle), style) <= room {
                fits = middle;
            } else {
                too_many = middle;
            }
        }
        if self.cut.len() > MOST_TEXTS {
            self.cut.clear();
        }
        self.cut.insert(key, shorter(fits));
        shorter(fits)
    }

    fn label(&mut self, text: &str, style: Style, color: Color, scale: u32) -> Option<Label> {
        let key = (text.to_string(), style, color, scale);
        if let Some(label) = self.labels.get(&key) {
            return label.clone();
        }
        let label = self.paint(text, style, color, scale);
        if self.labels.len() > MOST_TEXTS {
            self.labels.clear();
        }
        self.labels.insert(key, label.clone());
        label
    }

    fn paint(
        &mut self,
        text: &str,
        (size, weight): Style,
        color: Color,
        scale: u32,
    ) -> Option<Label> {
        let [r, g, b] = color;
        let font = Font {
            size,
            weight,
            // Screens want red and blue the other way around.
            color: [b, g, r],
        };
        let text = self.painter().fit(text, font, f64::INFINITY)?;
        let factor = f64::from(scale);
        // Letters can reach a little outside.
        let width = ((text.width + 2.0) * factor).ceil() as u32;
        let height = f64::from(size) * 1.6;
        let mut picture = Pixmap::new(width, (height * factor).ceil() as u32)?;
        let line = height / 2.0 + f64::from(size) * 0.35;
        text.draw(&mut picture.as_mut(), 1.0, line, factor);
        Some(Label {
            picture: Arc::new(picture),
            width: text.width,
        })
    }
}

/// Several spaces would become one otherwise.
fn spaced(text: &str) -> String {
    text.replace(' ', "\u{a0}")
}

fn mix(a: Color, b: Color, part: f64) -> Color {
    std::array::from_fn(|i| {
        let (a, b) = (f64::from(a[i]), f64::from(b[i]));
        (a + (b - a) * part.clamp(0.0, 1.0)).round() as u8
    })
}

pub fn is_light(colors: &Colors) -> bool {
    let sum = |color: Color| color.iter().map(|part| u32::from(*part)).sum::<u32>();
    sum(colors.text) < sum(colors.piece)
}

/// The color of the window, which is that of the panel of tap-shell.
fn behind(colors: &Colors) -> Color {
    let away = if is_light(colors) { [255; 3] } else { [0; 3] };
    mix(colors.piece, away, 0.35)
}

fn ink([r, g, b]: Color, alpha: f64) -> Ink {
    let part = |value: u8| f32::from(value) / 255.0;
    Ink::from_rgba(part(b), part(g), part(r), alpha.clamp(0.0, 1.0) as f32).unwrap_or(Ink::BLACK)
}

/// A shape with corners as large as they are said to be, if there is room for them.
fn rounded(place: Rect, corners: [f64; 4]) -> Option<Path> {
    let most = (place.w / 2.0).min(place.h / 2.0).max(0.0);
    outline(place, corners.map(|corner| corner.min(most)))
}

fn outline(place: Rect, [a, b, c, d]: [f64; 4]) -> Option<Path> {
    /// How far the handles of a curve are from its ends, for a quarter of a circle.
    const HANDLE: f64 = 0.552_284_8;
    let mut path = PathBuilder::new();
    let (l, t, r, e) = (place.x, place.y, place.right(), place.y + place.h);
    let at = |x: f64, y: f64| (x as f32, y as f32);
    let curve = |path: &mut PathBuilder, from: (f64, f64), corner: (f64, f64), to: (f64, f64)| {
        let near = |p: (f64, f64)| {
            at(
                p.0 + (corner.0 - p.0) * HANDLE,
                p.1 + (corner.1 - p.1) * HANDLE,
            )
        };
        let ((x1, y1), (x2, y2), (x, y)) = (near(from), near(to), at(to.0, to.1));
        path.cubic_to(x1, y1, x2, y2, x, y);
    };
    let line = |path: &mut PathBuilder, x: f64, y: f64| path.line_to(x as f32, y as f32);
    path.move_to((l + a) as f32, t as f32);
    line(&mut path, r - b, t);
    curve(&mut path, (r - b, t), (r, t), (r, t + b));
    line(&mut path, r, e - c);
    curve(&mut path, (r, e - c), (r, e), (r - c, e));
    line(&mut path, l + d, e);
    curve(&mut path, (l + d, e), (l, e), (l, e - d));
    line(&mut path, l, t + a);
    curve(&mut path, (l, t + a), (l, t), (l + a, t));
    path.close();
    path.finish()
}

/// Where the text of a line starts.
#[derive(Clone, Copy)]
enum Align {
    Left,
    Middle,
    Right,
}

pub struct Canvas {
    pixels: Pixmap,
    scale: u32,
}

/// What there is to draw besides the view.
#[derive(Clone)]
pub struct Scene<'a> {
    pub view: &'a View,
    pub colors: Colors,
    pub pictures: &'a Pictures,
    /// A switch that is on its way, and how far it is, from 0 to 1.
    pub flip: Option<(usize, f64)>,
}

impl Canvas {
    pub fn new((width, height): (u32, u32), scale: u32) -> Option<Self> {
        Some(Self {
            pixels: Pixmap::new(width * scale, height * scale)?,
            scale,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.pixels.width(), self.pixels.height())
    }

    pub fn pixels(&self) -> &[u8] {
        self.pixels.data()
    }

    fn to_pixels(&self) -> Transform {
        Transform::from_scale(self.scale as f32, self.scale as f32)
    }

    fn fill(&mut self, path: Option<Path>, color: Ink) {
        let Some(path) = path else { return };
        let mut paint = Paint::default();
        paint.set_color(color);
        let to = self.to_pixels();
        self.pixels
            .fill_path(&path, &paint, FillRule::Winding, to, None);
    }

    /// To the edge of a pixel.
    fn snap(&self, length: f64) -> f64 {
        let scale = f64::from(self.scale);
        (length * scale).round() / scale
    }

    /// A block without round corners. In whole pixels, this is a lot quicker than a path.
    fn flat(&mut self, place: Rect, color: Color) {
        let scale = f64::from(self.scale);
        let [left, top, right, bottom] =
            [place.x, place.y, place.right(), place.y + place.h].map(|at| (at * scale).round());
        let rect = tapdraw::tiny_skia::Rect::from_ltrb(
            left as f32,
            top as f32,
            right as f32,
            bottom as f32,
        );
        let mut paint = Paint {
            anti_alias: false,
            ..Paint::default()
        };
        paint.set_color(ink(color, 1.0));
        if let Some(rect) = rect.filter(|rect| rect.width() > 0.0 && rect.height() > 0.0) {
            self.pixels
                .fill_rect(rect, &paint, Transform::identity(), None);
        }
    }

    fn block(&mut self, place: Rect, corner: f64, color: Color) {
        self.shape(place, [corner; 4], color);
    }

    /// A block with round corners, from the top left one on. Only those are drawn as a path.
    fn shape(&mut self, place: Rect, corners: [f64; 4], color: Color) {
        let (x, y) = (self.snap(place.x), self.snap(place.y));
        let place = Rect {
            x,
            y,
            w: self.snap(place.right()) - x,
            h: self.snap(place.y + place.h) - y,
        };
        let largest = corners.into_iter().fold(0.0, f64::max);
        let edge = largest.ceil();
        let color_of = ink(color, 1.0);
        if place.w <= 4.0 * edge || place.h <= 2.0 * edge {
            self.fill(rounded(place, corners), color_of);
            return;
        }
        let [a, b, c, d] = corners;
        let middle = Rect {
            y: place.y + edge,
            h: place.h - 2.0 * edge,
            ..place
        };
        self.flat(middle, color);
        let bottom = place.y + place.h - edge;
        for (y, left, right) in [
            (place.y, [a, 0.0, 0.0, 0.0], [0.0, b, 0.0, 0.0]),
            (bottom, [0.0, 0.0, 0.0, d], [0.0, 0.0, c, 0.0]),
        ] {
            let between = Rect {
                x: place.x + 2.0 * edge,
                y,
                w: place.w - 4.0 * edge,
                h: edge,
            };
            self.flat(between, color);
            for (x, corners) in [(place.x, left), (place.right() - 2.0 * edge, right)] {
                let end = Rect {
                    x,
                    y,
                    w: 2.0 * edge,
                    h: edge,
                };
                self.fill(outline(end, corners), color_of);
            }
        }
    }

    fn stroke(&mut self, path: Option<Path>, width: f64, color: Color) {
        let Some(path) = path else { return };
        let mut paint = Paint::default();
        paint.set_color(ink(color, 1.0));
        let stroke = Stroke {
            width: width as f32,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        let to = self.to_pixels();
        self.pixels.stroke_path(&path, &paint, &stroke, to, None);
    }

    fn put(&mut self, picture: &Pixmap, (x, y): (f64, f64)) {
        let scale = f64::from(self.scale);
        let (x, y) = ((x * scale).round() as i32, (y * scale).round() as i32);
        let paint = PixmapPaint::default();
        self.pixels
            .draw_pixmap(x, y, picture.as_ref(), &paint, Transform::identity(), None);
    }

    /// Write something with the middle of its line at `y`.
    fn write(
        &mut self,
        texts: &mut Texts,
        (text, style, color): (&str, Style, Color),
        (x, y): (f64, f64),
        align: Align,
    ) {
        let Some(label) = texts.label(text, style, color, self.scale) else {
            return;
        };
        let x = match align {
            Align::Left => x,
            Align::Middle => x - label.width / 2.0,
            Align::Right => x - label.width,
        };
        let height = f64::from(label.picture.height()) / f64::from(self.scale);
        self.put(&label.picture, (x - 1.0, y - height / 2.0));
    }

    fn symbol(
        &mut self,
        texts: &mut Texts,
        path: &'static str,
        size: f64,
        (x, y): (f64, f64),
        [r, g, b]: Color,
    ) {
        let pixels = (size * f64::from(self.scale)).round() as u32;
        if let Some(symbol) = texts.symbol(path, pixels, [b, g, r]) {
            self.put(&symbol, (x - size / 2.0, y - size / 2.0));
        }
    }

    pub fn draw(&mut self, texts: &mut Texts, scene: &Scene) {
        let view = scene.view;
        let colors = scene.colors;
        let behind = behind(&colors);
        self.pixels.fill(ink(behind, 1.0));
        if view.shows_page() {
            self.page(texts, scene, behind);
        }
        if view.shows_list() {
            self.list(texts, view, &colors, behind);
        }
        self.close(texts, view, &colors, behind);
        if view.sheet.is_some() {
            self.sheet(texts, view, &colors, behind);
        }
        if let Some(problem) = &view.problem {
            self.problem(texts, view, &colors, problem);
        }
    }

    fn list(&mut self, texts: &mut Texts, view: &View, colors: &Colors, behind: Color) {
        let place = view.list_place();
        let color = if view.is_narrow() {
            behind
        } else {
            // A little away from the page.
            mix(behind, colors.piece, 0.4)
        };
        self.flat(place, color);
        let asked = search::words(&view.query.text());
        for (index, line, row) in view.shown_lines() {
            let mut back = if view.is_here(&line.entry) {
                mix(colors.piece, colors.active, ON)
            } else {
                color
            };
            if view.lit() == Some(Thing::Entry(index)) {
                back = mix(back, colors.text, HIGHLIGHT);
            }
            if back != color {
                self.block(row, (row.h / 2.0).min(CORNERS.0), back);
            }
            let y = row.y + row.h / 2.0;
            let accent = mix(color, colors.active, 0.95);
            let dim = mix(back, colors.text, DIM);
            // The page and whether it can be used.
            let sign = |page: Page, is_off: bool| {
                let share = if is_off { FADED } else { 1.0 };
                (symbol(page), mix(back, colors.text, share))
            };
            let (page, is_off) = match &line.entry {
                Entry::Section(section) => {
                    let mut at = (row.x + 18.0, y);
                    let title = section.title;
                    self.write(texts, (title, HEADING, accent), at, Align::Left);
                    at.0 += texts.width(title, HEADING) + 8.0;
                    if section.is_missing(&view.missing) {
                        self.chip(
                            texts,
                            "Not installed",
                            (row.right() - 6.0, y),
                            color,
                            colors,
                        );
                    } else {
                        self.write(texts, (section.program, NOTE, dim), at, Align::Left);
                    }
                    continue;
                }
                Entry::Count(count) => {
                    let at = (row.x + 18.0, y);
                    self.write(texts, (count, NOTE, dim), at, Align::Left);
                    continue;
                }
                Entry::Page(page) => {
                    let (symbol, color) = sign(*page, page.section().is_missing(&view.missing));
                    self.symbol(texts, symbol, 22.0, (row.x + 28.0, y), color);
                    let title = texts.within(page.title(), LABEL, row.w - 66.0);
                    let at = (row.x + view::FOUND_PAD.0, y);
                    self.write(texts, (&title, LABEL, color), at, Align::Left);
                    continue;
                }
                Entry::Found(found) => (Some(found.spot.page), found.is_off),
                Entry::Elsewhere(_) => (None, false),
            };
            let mut x = row.x + 18.0;
            let mut ink = colors.text;
            if let Some(page) = page {
                let (symbol, color) = sign(page, is_off);
                self.symbol(texts, symbol, 22.0, (row.x + 28.0, y), color);
                x = row.x + view::FOUND_PAD.0;
                ink = color;
            }
            let mut y = row.y + 10.0;
            for title in &line.title {
                let mut x = x;
                for (piece, is_asked) in search::pieces(title, &asked) {
                    let color = if is_asked { accent } else { ink };
                    let at = (x, y + view::FOUND_LINE / 2.0);
                    self.write(texts, (&spaced(&piece), LABEL, color), at, Align::Left);
                    x += texts.length(&piece, LABEL);
                }
                y += view::FOUND_LINE;
            }
            self.lines(texts, &line.path, (x, y), dim);
        }
        let top = Rect {
            h: view::LIST_TOP,
            ..place
        };
        self.flat(top, color);
        self.search(texts, view, colors, color);
        let at = (place.x + 24.0, HEADER / 2.0);
        self.write(texts, ("Settings", (22, 600), colors.text), at, Align::Left);
    }

    /// A short remark that ends at a place.
    fn chip(
        &mut self,
        texts: &mut Texts,
        text: &str,
        (right, y): (f64, f64),
        behind: Color,
        colors: &Colors,
    ) {
        let w = texts.width(text, SMALL) + 18.0;
        let place = Rect {
            x: right - w,
            y: y - 12.0,
            w,
            h: 24.0,
        };
        self.framed(place, 12.0, mix(behind, colors.text, FADED), behind);
        let at = (place.x + 9.0, y);
        self.write(texts, (text, SMALL, colors.text), at, Align::Left);
    }

    /// A block with a thin line around it.
    fn framed(&mut self, place: Rect, corner: f64, line: Color, color: Color) {
        self.block(place, corner, line);
        let inside = Rect {
            x: place.x + 1.0,
            y: place.y + 1.0,
            w: place.w - 2.0,
            h: place.h - 2.0,
        };
        self.block(inside, corner - 1.0, color);
    }

    fn search(&mut self, texts: &mut Texts, view: &View, colors: &Colors, behind: Color) {
        let place = view.search_place();
        let mut back = mix(behind, colors.text, 0.1);
        if view.lit() == Some(Thing::Search) {
            back = mix(back, colors.text, HIGHLIGHT);
        }
        self.block(place, place.h / 2.0, back);
        let y = place.y + place.h / 2.0;
        let dim = mix(back, colors.text, DIM);
        let glass = "M11 5a6 6 0 100 12 6 6 0 000-12zM15.500 15.500L20 20";
        self.symbol(texts, glass, 22.0, (place.x + 28.0, y), dim);
        let query = &view.query;
        let inside = Rect {
            // What is written has a margin of its own.
            x: place.x + view::FOUND_PAD.0 - 14.0,
            w: place.w - view::FOUND_PAD.0 - place.h + 28.0,
            ..place
        };
        if query.text.is_empty() {
            let at = (inside.x + 14.0, y);
            self.write(texts, ("Search settings", TITLE, dim), at, Align::Left);
        }
        if query.is_open {
            self.typed(texts, (&query.text, query.cursor), inside, colors);
        } else {
            let text = texts.within(&query.text(), TITLE, inside.w - 28.0);
            let at = (inside.x + 14.0, y);
            self.write(texts, (&text, TITLE, colors.text), at, Align::Left);
        }
        if let Some(clear) = view.clear() {
            let middle = (clear.x + clear.w / 2.0, y);
            if view.lit() == Some(Thing::Clear) {
                let place = Rect {
                    x: middle.0 - 20.0,
                    y: y - 20.0,
                    w: 40.0,
                    h: 40.0,
                };
                self.block(place, 20.0, mix(back, colors.text, HIGHLIGHT));
            }
            self.symbol(texts, CROSS, 18.0, middle, dim);
        }
    }

    /// Tell that a program is not there, and where to read about it.
    fn missing(
        &mut self,
        texts: &mut Texts,
        scene: &Scene,
        (index, cell, place): (usize, &Cell, Rect),
    ) {
        let Item::Missing(part) = &cell.item else {
            return;
        };
        let colors = &scene.colors;
        let behind = behind(colors);
        self.framed(place, CORNERS.0, mix(behind, colors.text, FADED), behind);
        let (x, y) = (place.x + PAD.0, place.y + PAD.0);
        let title = format!("{} is not installed", part.program());
        let at = (x, y + view::TITLE_LINE / 2.0);
        self.write(texts, (&title, TITLE, colors.text), at, Align::Left);
        let dim = mix(behind, colors.text, DIM);
        self.lines(texts, &cell.lines, (x, y + view::TITLE_LINE), dim);
        let link = scene.view.control(index);
        let mut color = mix(behind, colors.active, 0.95);
        if scene.view.lit() == Some(Thing::Item(index)) {
            color = mix(color, behind, FADED);
        }
        let at = (link.x, link.y + link.h / 2.0);
        self.write(texts, (view::GUIDE, LABEL, color), at, Align::Left);
    }

    fn page(&mut self, texts: &mut Texts, scene: &Scene, behind: Color) {
        let view = scene.view;
        let colors = &scene.colors;
        // What a finger holds is above the others.
        let is_held = |index| view.held_row() == Some(index);
        let others = view.shown().filter(|(index, ..)| !is_held(*index));
        let held = view.shown().filter(|(index, ..)| is_held(*index));
        for (index, cell, place) in others.chain(held) {
            match &cell.item {
                Item::Heading(title) => {
                    let color = mix(behind, colors.active, 0.95);
                    let at = (place.x + 4.0, place.y + place.h - 16.0);
                    self.write(texts, (title, HEADING, color), at, Align::Left);
                }
                Item::Text(_) => {
                    let at = (place.x + 4.0, place.y);
                    self.lines(texts, &cell.lines, at, mix(behind, colors.text, DIM));
                }
                Item::Picture { path, chosen } => {
                    self.picture(texts, scene, place, (path.as_ref(), *chosen, index));
                }
                Item::Missing(_) => self.missing(texts, scene, (index, cell, place)),
                Item::Row { .. } => self.row(texts, scene, index, cell, place),
            }
        }
        let header = Rect {
            h: HEADER,
            ..view.page_place()
        };
        self.flat(header, behind);
        let mut x = view.cells.first().map_or(24.0, |cell| cell.place.x) + 4.0;
        let y = HEADER / 2.0;
        if let Some(back) = view.back() {
            if view.lit() == Some(Thing::Back) {
                let round = Rect {
                    x: back.x + 8.0,
                    y: y - 22.0,
                    w: 44.0,
                    h: 44.0,
                };
                self.block(round, 22.0, mix(behind, colors.text, HIGHLIGHT));
            }
            self.symbol(
                texts,
                "M15 5l-7 7 7 7",
                26.0,
                (back.x + 28.0, y),
                colors.text,
            );
            x = back.right();
        }
        let title = view.page.title();
        self.write(texts, (title, (22, 600), colors.text), (x, y), Align::Left);
        if view.scroll.at > 0.0 {
            let line = Rect {
                y: HEADER,
                h: 1.0,
                ..header
            };
            self.flat(line, mix(behind, colors.text, 0.12));
        }
    }

    /// The cross in the corner.
    fn close(&mut self, texts: &mut Texts, view: &View, colors: &Colors, behind: Color) {
        let place = view.close();
        let share = match view.lit() {
            Some(Thing::Close) => 0.2,
            _ => 0.08,
        };
        self.block(place, place.h / 2.0, mix(behind, colors.text, share));
        let middle = (place.x + place.w / 2.0, place.y + place.h / 2.0);
        self.symbol(texts, CROSS, 20.0, middle, colors.text);
    }

    fn lines(&mut self, texts: &mut Texts, lines: &[String], (x, y): (f64, f64), color: Color) {
        for (index, line) in lines.iter().enumerate() {
            let y = y + (index as f64 + 0.5) * view::NOTE_LINE;
            self.write(texts, (line, NOTE, color), (x, y), Align::Left);
        }
    }

    fn row(&mut self, texts: &mut Texts, scene: &Scene, index: usize, cell: &Cell, place: Rect) {
        let Item::Row {
            title,
            control,
            back,
            ..
        } = &cell.item
        else {
            return;
        };
        let mut color = mix(behind(&scene.colors), scene.colors.piece, 0.75);
        let plain = scene.colors;
        let mut scene = scene.clone();
        if cell.off.is_some() {
            for part in [
                &mut scene.colors.text,
                &mut scene.colors.active,
                &mut scene.colors.active_text,
            ] {
                *part = mix(color, *part, FADED);
            }
        }
        let scene = &scene;
        let colors = &scene.colors;
        if scene.view.marked == Some(index) {
            color = mix(color, colors.active, ON);
        }
        let is_held = scene.view.held_row() == Some(index);
        let lit = scene.view.lit();
        if is_held
            || [Thing::Item(index), Thing::Handle(index)]
                .map(Some)
                .contains(&lit)
        {
            color = mix(color, colors.text, HIGHLIGHT);
        }
        let corner = |is_end| {
            if is_end || is_held {
                CORNERS.0
            } else {
                CORNERS.1
            }
        };
        let (top, bottom) = (corner(cell.ends.0), corner(cell.ends.1));
        self.shape(place, [top, top, bottom, bottom], color);
        let at = scene.view.control(index);
        let is_below = at.w > 0.0 && at.y > place.y + PAD.1 + view::TITLE_LINE;
        let text = view::TITLE_LINE + cell.lines.len() as f64 * view::NOTE_LINE;
        let top = if is_below {
            place.y + PAD.1
        } else {
            place.y + (place.h - text) / 2.0
        };
        let handle = scene.view.handle(index);
        let x = place.x + handle.w + PAD.0;
        if back.is_some() {
            let mark = Rect {
                x: place.x + 7.0,
                y: top + 1.0,
                w: 3.0,
                h: text - 2.0,
            };
            self.block(mark, 1.5, colors.active);
        }
        let title_color = match control {
            Control::Button => mix(color, colors.active, 0.95),
            _ => colors.text,
        };
        let title = texts.within(title, TITLE, cell.title_room);
        let y = top + view::TITLE_LINE / 2.0;
        self.write(texts, (&title, TITLE, title_color), (x, y), Align::Left);
        let dim = mix(color, colors.text, DIM);
        let revert = scene.view.revert(index);
        if revert.w > 0.0 {
            let middle = (revert.x + revert.w / 2.0, revert.y + revert.h / 2.0);
            if scene.view.lit() == Some(Thing::Revert(index)) {
                self.block(revert, revert.h / 2.0, mix(color, colors.text, HIGHLIGHT));
            }
            let arrow = "M9 14L4 9l5-5M4 9h10a5.500 5.500 0 010 11h-3";
            self.symbol(texts, arrow, 16.0, middle, dim);
        }
        if handle.w > 0.0 {
            let middle = (handle.x + PAD.0 + 12.0, handle.y + handle.h / 2.0);
            self.symbol(texts, "M5 9h14M5 15h14", 22.0, middle, dim);
        }
        let mut at_lines = (x, top + view::TITLE_LINE);
        let mut ink = dim;
        if cell.says_why() {
            ink = mix(color, plain.text, 0.85);
            let middle = (x + 7.0, at_lines.1 + view::NOTE_LINE / 2.0);
            self.symbol(texts, OFF, 14.0, middle, ink);
            at_lines.0 += view::OFF_SIGN;
        }
        self.lines(texts, &cell.lines, at_lines, ink);

        match control {
            Control::Switch(on) => {
                let on = f64::from(u8::from(*on));
                let flip = scene.flip.filter(|(flips, _)| *flips == index);
                let part = flip.map_or(on, |(_, part)| if on > 0.0 { part } else { 1.0 - part });
                self.switch(at, part, colors, color);
            }
            Control::Slider {
                value,
                from,
                to,
                text,
                ..
            } => {
                let held = scene.view.slider_value(index);
                let shown = held.map(|held| scene.view.slider_text(index, held));
                let shown = shown.as_deref().unwrap_or(text);
                let right = (place.right() - PAD.0, y);
                self.write(texts, (shown, LABEL, colors.text), right, Align::Right);
                let part = (held.unwrap_or(*value) - from) / (to - from);
                self.slider(at, part.clamp(0.0, 1.0), held.is_some(), colors);
            }
            Control::Choice { labels, chosen } => {
                self.choice(texts, scene, index, (at, labels, *chosen), color);
            }
            Control::Open(value) => {
                let value = texts.within(value, LABEL, at.w - 24.0);
                let y = at.y + at.h / 2.0;
                let end = (at.right() - 22.0, y);
                self.write(texts, (&value, LABEL, dim), end, Align::Right);
                self.symbol(texts, "M9 6l6 6-6 6", 18.0, (at.right() - 6.0, y), dim);
            }
            Control::Area { area, .. } => {
                let held = scene.view.held_area(index);
                let area = held.unwrap_or(*area);
                let right = (place.right() - PAD.0, y);
                let label = area.label();
                self.write(texts, (&label, LABEL, colors.text), right, Align::Right);
                self.area(at, area, held.is_some(), colors);
            }
            Control::Remove => {
                let middle = (at.right() - 14.0, at.y + at.h / 2.0);
                self.symbol(texts, CROSS, 20.0, middle, dim);
            }
            Control::Button | Control::Nothing => {}
        }
    }

    fn switch(&mut self, at: Rect, on: f64, colors: &Colors, row: Color) {
        let off = mix(row, colors.text, 0.2);
        self.block(at, at.h / 2.0, mix(off, colors.active, on));
        let radius = 9.0 + 3.0 * on;
        let x = at.x + at.h / 2.0 + on * (at.w - at.h);
        let mut knob = PathBuilder::new();
        knob.push_circle(x as f32, (at.y + at.h / 2.0) as f32, radius as f32);
        let color = mix(mix(row, colors.text, 0.75), colors.active_text, on);
        self.fill(knob.finish(), ink(color, 1.0));
    }

    fn slider(&mut self, at: Rect, part: f64, held: bool, colors: &Colors) {
        let track = Rect {
            y: at.y + at.h / 2.0 - 7.0,
            h: 14.0,
            ..at
        };
        let empty = mix(colors.piece, colors.active, ON);
        self.block(track, 7.0, empty);
        let x = at.x + part * at.w;
        let filled = Rect {
            w: (x - at.x).max(14.0),
            ..track
        };
        self.block(filled, 7.0, colors.active);
        let w = if held { 4.0 } else { 6.0 };
        let x = x.clamp(at.x + 3.0, at.right() - 3.0);
        // A gap on both sides of the handle, as Material has it.
        let gap = Rect {
            x: x - w / 2.0 - 4.0,
            w: w + 8.0,
            ..track
        };
        let row = mix(behind(colors), colors.piece, 0.75);
        self.flat(gap, row);
        let handle = Rect {
            x: x - w / 2.0,
            y: at.y + 4.0,
            w,
            h: at.h - 8.0,
        };
        self.block(handle, w / 2.0, colors.active);
    }

    /// A region on a small picture of the screen, with something to hold in its corners.
    fn area(&mut self, screen: Rect, area: Area, held: bool, colors: &Colors) {
        let row = mix(behind(colors), colors.piece, 0.75);
        self.block(screen, 6.0, mix(row, colors.text, 0.12));
        let place = Rect {
            x: screen.x + screen.w * area.x / 100.0,
            y: screen.y + screen.h * area.y / 100.0,
            w: screen.w * area.width / 100.0,
            h: screen.h * area.height / 100.0,
        };
        self.block(place, 3.0, colors.active);
        let inside = Rect {
            x: place.x + 2.0,
            y: place.y + 2.0,
            w: (place.w - 4.0).max(0.0),
            h: (place.h - 4.0).max(0.0),
        };
        let share = if held { 0.6 } else { ON };
        self.block(inside, 2.0, mix(colors.piece, colors.active, share));
        for x in [place.x, place.right()] {
            for y in [place.y, place.y + place.h] {
                let mut round = PathBuilder::new();
                round.push_circle(x as f32, y as f32, 6.0);
                self.fill(round.finish(), ink(colors.active, 1.0));
            }
        }
    }

    fn choice(
        &mut self,
        texts: &mut Texts,
        scene: &Scene,
        index: usize,
        (at, labels, chosen): (Rect, &[&str], Option<usize>),
        row: Color,
    ) {
        let colors = &scene.colors;
        let w = at.w / labels.len() as f64;
        for (choice, label) in labels.iter().enumerate() {
            let place = Rect {
                x: at.x + choice as f64 * w,
                w: w - 3.0,
                ..at
            };
            let is_on = chosen == Some(choice);
            let mut color = if is_on {
                colors.active
            } else {
                mix(row, colors.text, 0.1)
            };
            if scene.view.lit() == Some(Thing::Choice(index, choice)) {
                color = mix(color, colors.text, HIGHLIGHT);
            }
            let round = at.h / 2.0;
            let outer = |is_outer| if is_outer || is_on { round } else { 6.0 };
            let (left, right) = (outer(choice == 0), outer(choice + 1 == labels.len()));
            self.shape(place, [left, right, right, left], color);
            let text = if is_on {
                colors.active_text
            } else {
                colors.text
            };
            let label = texts.within(label, LABEL, place.w - 8.0);
            let middle = (place.x + place.w / 2.0, place.y + place.h / 2.0);
            self.write(texts, (&label, LABEL, text), middle, Align::Middle);
        }
    }

    fn picture(
        &mut self,
        texts: &mut Texts,
        scene: &Scene,
        place: Rect,
        (path, chosen, index): (Option<&PathBuf>, bool, usize),
    ) {
        let colors = &scene.colors;
        let row = mix(behind(colors), colors.piece, 0.75);
        let shape = rounded(place, [PICTURE_CORNER; 4]);
        let middle = (place.x + place.w / 2.0, place.y + place.h / 2.0);
        let known = path.and_then(|path| scene.pictures.get(path));
        if let Some(Some(picture)) = &known {
            let scale = 1.0 / self.scale as f32;
            let to =
                Transform::from_scale(scale, scale).post_translate(place.x as f32, place.y as f32);
            let paint = Paint {
                shader: Pattern::new(
                    picture.as_ref().as_ref(),
                    SpreadMode::Pad,
                    FilterQuality::Nearest,
                    1.0,
                    to,
                ),
                ..Paint::default()
            };
            if let Some(shape) = &shape {
                let to = self.to_pixels();
                self.pixels
                    .fill_path(shape, &paint, FillRule::Winding, to, None);
            }
        } else {
            self.fill(shape.clone(), ink(row, 1.0));
            let text = match (path, known) {
                (None, _) => "None",
                (_, Some(None)) => "Unreadable file",
                _ => "",
            };
            let color = mix(row, colors.text, DIM);
            self.write(texts, (text, LABEL, color), middle, Align::Middle);
        }
        if scene.view.lit() == Some(Thing::Item(index)) {
            self.fill(shape, ink(colors.text, 0.15));
        }
        if chosen {
            let inside = |by: f64| {
                let place = Rect {
                    x: place.x + by,
                    y: place.y + by,
                    w: place.w - 2.0 * by,
                    h: place.h - 2.0 * by,
                };
                rounded(place, [PICTURE_CORNER - by; 4])
            };
            self.stroke(inside(2.0), 4.0, colors.active);
            let at = (place.right() - 20.0, place.y + 20.0);
            let mut round = PathBuilder::new();
            round.push_circle(at.0 as f32, at.1 as f32, 12.0);
            self.fill(round.finish(), ink(colors.active, 1.0));
            self.symbol(texts, "M6 12.500l4 4 8-9", 16.0, at, colors.active_text);
        }
    }

    fn sheet(&mut self, texts: &mut Texts, view: &View, colors: &Colors, behind: Color) {
        let Some(sheet) = &view.sheet else { return };
        let (w, h) = (self.pixels.width() as f32, self.pixels.height() as f32);
        if let Some(all) = tapdraw::tiny_skia::Rect::from_xywh(0.0, 0.0, w, h) {
            let mut paint = Paint::default();
            paint.set_color(ink([0; 3], 0.5));
            self.pixels
                .fill_rect(all, &paint, Transform::identity(), None);
        }
        let places = view.sheet_places();
        let card = places.card;
        let color = mix(behind, colors.piece, 0.75);
        self.block(card, 28.0, color);
        if let Body::List { options, chosen } = &sheet.body {
            // The rows are cut where the list ends.
            for (index, (label, pick)) in options.iter().enumerate() {
                let row = view.option_place(index);
                if row.y + row.h <= places.list.y || row.y >= places.list.y + places.list.h {
                    continue;
                }
                let is_on = *chosen == Some(index);
                let mut back = if is_on {
                    mix(colors.piece, colors.active, ON)
                } else {
                    color
                };
                if view.lit() == Some(Thing::Option(index)) {
                    back = mix(back, colors.text, HIGHLIGHT);
                }
                if back != color {
                    self.block(row, 16.0, back);
                }
                let y = row.y + row.h / 2.0;
                let label = texts.within(label, TITLE, row.w - 64.0);
                let at = (row.x + 16.0, y);
                let share = match pick {
                    Pick::Missing(_) => FADED,
                    _ => 1.0,
                };
                let ink = mix(back, colors.text, share);
                self.write(texts, (&label, TITLE, ink), at, Align::Left);
                if is_on {
                    let at = (row.right() - 24.0, y);
                    self.symbol(texts, "M5 12.500l5 5 9-11", 20.0, at, colors.active);
                }
            }
        }
        if let Body::Keys(pad) = &sheet.body {
            for (index, (button, place)) in pad.buttons.iter().zip(view.key_places()).enumerate() {
                if place.y + place.h <= places.list.y || place.y >= places.list.y + places.list.h {
                    continue;
                }
                let (mut back, text) = if pad.is_on(button) {
                    (colors.active, colors.active_text)
                } else {
                    (mix(color, colors.text, 0.1), colors.text)
                };
                if view.lit() == Some(Thing::Key(index)) {
                    back = mix(back, colors.text, HIGHLIGHT);
                }
                self.block(place, 12.0, back);
                let label = texts.within(button.label(), LABEL, place.w - 8.0);
                let at = (place.x + place.w / 2.0, place.y + place.h / 2.0);
                self.write(texts, (&label, LABEL, text), at, Align::Middle);
            }
        }
        if let Body::Folder(picker) = &sheet.body {
            const FOLDER: &str =
                "M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z";
            const UP: &str = "M12 19V5M5 12l7-7 7 7";
            let rows = picker.rows();
            if rows == 0 {
                let dim = mix(color, colors.text, DIM);
                let at = (
                    places.list.x + places.list.w / 2.0,
                    places.list.y + places.list.h / 2.0,
                );
                self.write(texts, ("No subfolders", TITLE, dim), at, Align::Middle);
            } else {
                let has_parent = usize::from(picker.parent.is_some());
                for index in 0..rows {
                    let row = view.option_place(index);
                    if row.y + row.h <= places.list.y || row.y >= places.list.y + places.list.h {
                        continue;
                    }
                    let back = if view.lit() == Some(Thing::Option(index)) {
                        mix(color, colors.text, HIGHLIGHT)
                    } else {
                        color
                    };
                    if back != color {
                        self.block(row, 16.0, back);
                    }
                    let y = row.y + row.h / 2.0;
                    let (icon, label) = if has_parent == 1 && index == 0 {
                        (UP, "Parent folder")
                    } else {
                        (FOLDER, picker.children[index - has_parent].0.as_str())
                    };
                    self.symbol(texts, icon, 20.0, (row.x + 24.0, y), colors.text);
                    let label = texts.within(label, TITLE, row.w - 64.0);
                    self.write(
                        texts,
                        (&label, TITLE, colors.text),
                        (row.x + 48.0, y),
                        Align::Left,
                    );
                }
            }
        }
        let top = Rect {
            h: places.list.y - card.y,
            ..card
        };
        self.shape(top, [28.0, 28.0, 0.0, 0.0], color);
        let end = Rect {
            y: card.y + card.h - view::SHEET_END,
            h: view::SHEET_END,
            ..card
        };
        self.shape(end, [0.0, 0.0, 28.0, 28.0], color);
        let name = texts.within(&sheet.title, (18, 600), card.w - 56.0);
        let at = (card.x + 28.0, card.y + view::SHEET_TITLE / 2.0);
        self.write(texts, (&name, (18, 600), colors.text), at, Align::Left);
        if let Body::Keys(pad) = &sheet.body {
            let (text, color) = match pad.text() {
                none if none.is_empty() => ("Select a key".into(), mix(color, colors.text, DIM)),
                text => (text, colors.active),
            };
            let text = texts.within(&text, (20, 600), card.w - 56.0);
            let y = places.list.y - view::CHOSEN / 2.0 - 4.0;
            let at = (card.x + 28.0, y);
            self.write(texts, (&text, (20, 600), color), at, Align::Left);
        }
        if let Body::Folder(picker) = &sheet.body {
            let text = crate::pages::shorten_home(&picker.dir);
            let text = texts.within(&text, NOTE, card.w - 56.0);
            let y = places.list.y - view::CHOSEN / 2.0 - 4.0;
            let at = (card.x + 28.0, y);
            self.write(texts, (&text, NOTE, colors.active), at, Align::Left);
        }
        if let Body::Field { text, cursor, .. } = &sheet.body {
            self.field(texts, (text, *cursor), places.field, colors, color);
            let hint = "On-screen keyboard: swipe up from the bottom edge with 2 fingers.";
            let hint = texts.within(hint, NOTE, places.field.w);
            let at = (places.field.x + 4.0, places.list.y + places.list.h - 6.0);
            let dim = mix(color, colors.text, DIM);
            self.write(texts, (&hint, NOTE, dim), at, Align::Left);
        }
        let save_label = match &sheet.body {
            Body::Folder(_) => "Select",
            _ => "Save",
        };
        for (place, label, thing) in [
            (places.cancel, "Cancel", Thing::Cancel),
            (places.save, save_label, Thing::Save),
        ] {
            if place.w == 0.0 {
                continue;
            }
            let is_main = thing == Thing::Save;
            let (mut back, text) = if is_main {
                (colors.active, colors.active_text)
            } else {
                (color, colors.active)
            };
            if view.lit() == Some(thing) {
                back = mix(back, colors.text, HIGHLIGHT);
            }
            self.block(place, place.h / 2.0, back);
            let at = (place.x + place.w / 2.0, place.y + place.h / 2.0);
            self.write(texts, (label, LABEL, text), at, Align::Middle);
        }
    }

    fn field(
        &mut self,
        texts: &mut Texts,
        (text, cursor): (&[char], usize),
        place: Rect,
        colors: &Colors,
        card: Color,
    ) {
        self.block(place, 14.0, colors.active);
        let inside = Rect {
            x: place.x + 2.0,
            y: place.y + 2.0,
            w: place.w - 4.0,
            h: place.h - 4.0,
        };
        let back = mix(card, behind(colors), 0.8);
        self.block(inside, 12.0, back);
        self.typed(texts, (text, cursor), inside, colors);
    }

    /// What is written in a field, and the cursor.
    fn typed(
        &mut self,
        texts: &mut Texts,
        (text, cursor): (&[char], usize),
        inside: Rect,
        colors: &Colors,
    ) {
        let show = |letters: &[char]| spaced(&letters.iter().collect::<String>());
        let mut width = |letters: &[char]| texts.length(&show(letters), TITLE);
        let room = inside.w - 28.0;
        // The part around the cursor shows if there is too much.
        let mut first = 0;
        while first < cursor && width(&text[first..cursor]) > room {
            first += 1;
        }
        let mut last = text.len();
        while last > cursor && width(&text[first..last]) > room {
            last -= 1;
        }
        let x = inside.x + 14.0;
        let y = inside.y + inside.h / 2.0;
        let cursor = x + width(&text[first..cursor]);
        let shown = show(&text[first..last]);
        self.write(texts, (&shown, TITLE, colors.text), (x, y), Align::Left);
        let line = Rect {
            x: cursor,
            y: y - 12.0,
            w: 2.0,
            h: 24.0,
        };
        self.flat(line, colors.active);
    }

    /// Say what went wrong, at the bottom of the window.
    fn problem(&mut self, texts: &mut Texts, view: &View, colors: &Colors, problem: &str) {
        let page = view.page_place();
        let w = (page.w - 32.0).min(620.0);
        let place = Rect {
            x: page.x + (page.w - w) / 2.0,
            y: page.h - 72.0,
            w,
            h: 52.0,
        };
        self.block(place, 16.0, colors.text);
        let text = texts.within(problem, NOTE, w - 40.0);
        let at = (place.x + 20.0, place.y + place.h / 2.0);
        self.write(texts, (&text, NOTE, behind(colors)), at, Align::Left);
    }
}
