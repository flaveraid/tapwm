//! Draws the keyboard into memory. Shapes, sizes and symbols are like those of tap-shell.

use std::{collections::HashMap, time::Duration};

use tapdraw::{Library, Painter};

use crate::{
    board::Board,
    characters::capital,
    config::{mix, Color, Colors},
    layout::{Action, Area, Key, Modifier, Page, Part, Size},
    menu::Menu,
    picture::{paint_text, Damage, Picture, Shape},
};

/// For systems without fonts, and for what theirs do not have.
const SPARE_FONT: &[u8] = include_bytes!("../assets/DejaVuSans.ttf");

/// Space around each key, in logical pixels, and at most this part of its height.
const MARGIN: f64 = 4.0;
const MOST_MARGIN: f64 = 0.08;
/// Corners of the keys as a part of their height. They are rounder while they are on.
const CORNER: f64 = 0.28;
const CORNER_ON: f64 = 0.5;
/// Sizes as a part of the height of a key.
const CHARACTER: f64 = 0.42;
const WORD: f64 = 0.28;
const SYMBOL: f64 = 0.46;
const WIDE_SYMBOL: f64 = 0.8;
/// Words get smaller if they would take more than this part of the width.
const ROOM: f64 = 0.86;
/// What holding a key gives, in its corner, and how far that is from the edges.
const HINT: f64 = 0.24;
const HINT_GAP: f64 = 0.12;
/// It is not shown on keys that are narrower than this part of their height.
const HINT_ROOM: f64 = 0.9;
/// How much its color is that of the text.
const HINT_TEXT: f64 = 0.65;
/// How high the suggestions above the keys are, in logical pixels.
const STRIP: u32 = 44;
/// Sizes as a part of that, and how much the lines between them have the color of the text.
const SUGGESTION: f64 = 0.4;
const DIVIDER: f64 = 0.45;
const DIVIDER_TEXT: f64 = 0.25;
/// How much the menu of a held key, and the edge around it, have the color of keys that are on.
const MENU: f64 = 0.12;
const MENU_EDGE: f64 = 0.4;
/// How long the light on a key takes to go away after the finger left.
const FADE: Duration = Duration::from_millis(180);

/// Symbols are lines on a square with sides of 24.
const BACKSPACE: &str = "M9 5h11a1 1 0 011 1v12a1 1 0 01-1 1H9l-6-7zM12 9.5l5 5M17 9.5l-5 5";
const ENTER: &str = "M20 6v4a3 3 0 01-3 3H5M9 8.5L4.5 13 9 17.5";
const SHIFT: &str = "M12 4l8 9h-4.5v6h-7v-6H4z";
const SHIFT_LOCKED: &str = "M12 3l8 8.5h-4.5V16h-7v-4.5H4zM8.5 20.5h7";
const LEFT: &str = "M19 12H5M11 6l-6 6 6 6";
const RIGHT: &str = "M5 12h14M13 6l6 6-6 6";
const UP: &str = "M12 19V5M6 11l6-6 6 6";
const DOWN: &str = "M12 5v14M6 13l6 6 6-6";
const SPLIT: &str = "M3 7h6v10H3zM15 7h6v10h-6z";
const HIDE: &str = "M5 9l7 7 7-7";
const NEXT_LAYOUT: &str =
    "M3 12a9 9 0 1018 0a9 9 0 10-18 0M3 12h18M12 3c4.5 5 4.5 13 0 18M12 3c-4.5 5-4.5 13 0 18";
/// On Space while it moves the cursor.
const SLIDE: &str = "M7 12H1M4 9l-3 3 3 3M17 12h6M20 9l3 3-3 3M11 12a1 1 0 102 0a1 1 0 10-2 0";

/// What is on a key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Face {
    Symbol(&'static str),
    Text(String),
}

impl Face {
    fn of(key: &Key, shift: bool, locked: bool) -> Self {
        Self::Symbol(match key.name.as_str() {
            "backspace" => BACKSPACE,
            "enter" => ENTER,
            "shift" if locked => SHIFT_LOCKED,
            "shift" => SHIFT,
            "left" => LEFT,
            "right" => RIGHT,
            "up" => UP,
            "down" => DOWN,
            "next-layout" => NEXT_LAYOUT,
            "split" => SPLIT,
            "hide" => HIDE,
            _ => return Self::Text(key.label(shift).to_string()),
        })
    }
}

/// The size of what is on a key and the room for its width, in physical pixels.
type Fit = (u32, u32);

/// Everything about a key that can change how it looks.
#[derive(Debug, Clone, PartialEq)]
struct Look {
    area: Area,
    face: Face,
    fill: Color,
    text: Color,
    /// What holding it gives, in its corner.
    hint: Option<(Face, Color)>,
    corner: f64,
}

/// The light on a key.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Light {
    Off,
    On,
    /// Since then.
    Fading(Duration),
}

/// The words above the keys.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Strip {
    pub words: Vec<String>,
    /// The one with a finger on it.
    pub pressed: Option<usize>,
}

pub struct Canvas {
    colors: Colors,
    /// Logical size.
    size: (u32, u32),
    side_margin: u32,
    /// How wide the keys of a half are.
    half: u32,
    scale: u32,
    picture: Picture,
    /// How each key was last drawn.
    looks: Vec<Look>,
    lights: Vec<Light>,
    /// The keys that `lights` are about.
    page: Page,
    /// All that can be on the keys.
    shapes: HashMap<(Face, Fit), Shape>,
    /// `None` if there is no room for one.
    strip: Option<Strip>,
    drawn_strip: Option<Strip>,
    /// Keeps the list of fonts, which takes long to make. The files of fonts stay only as long
    /// as there are suggestions, because each of them has to be painted.
    painter: Option<Painter>,
}

impl Canvas {
    pub fn new(colors: Colors, side_margin: u32, half: u32) -> Self {
        Self {
            colors,
            size: (0, 0),
            side_margin,
            half,
            scale: 1,
            picture: Picture::default(),
            looks: Vec::new(),
            lights: Vec::new(),
            page: Page::default(),
            shapes: HashMap::new(),
            strip: None,
            drawn_strip: None,
            painter: None,
        }
    }

    /// What to show above the keys from the next drawing on. The keyboard gets higher by
    /// [`Canvas::strip_height`].
    pub fn set_strip(&mut self, strip: Option<Strip>) {
        if self.strip.is_some() != strip.is_some() {
            // The keys move.
            self.forget_keys();
        }
        self.strip = strip;
        if self.strip.is_none() {
            self.painter.iter_mut().for_each(Painter::rest);
        }
    }

    fn take_painter(&mut self) -> Painter {
        self.painter.take().unwrap_or_else(new_painter)
    }

    /// Done with it for now.
    fn keep_painter(&mut self, mut painter: Painter) {
        if self.strip.is_none() {
            painter.rest();
        }
        self.painter = Some(painter);
    }

    /// Paint the characters of a menu.
    pub fn menu_painter(&mut self, menu: &Menu, scale: u32) -> MenuPainter {
        let mut painter = self.take_painter();
        let painted = MenuPainter::new(&mut painter, menu, scale);
        self.keep_painter(painter);
        painted
    }

    /// The keys are not the ones that were there at the last drawing.
    pub fn forget_keys(&mut self) {
        self.size = (0, 0);
    }

    pub fn strip_height(&self) -> u32 {
        self.strip.as_ref().map_or(0, |_| STRIP)
    }

    /// Use other colors from the next drawing on.
    pub fn set_colors(&mut self, colors: Colors) {
        if self.colors != colors {
            self.colors = colors;
            // This has it paint everything again.
            self.looks.clear();
        }
    }

    pub fn colors(&self) -> &Colors {
        &self.colors
    }

    /// Use other widths from the next drawing on.
    pub fn set_widths(&mut self, side_margin: u32, half: u32) {
        if (self.side_margin, self.half) != (side_margin, half) {
            (self.side_margin, self.half) = (side_margin, half);
            // Labels can have to shrink, so this has it paint those again as well.
            self.size = (0, 0);
        }
    }

    /// Where the keys are for this size of the keyboard.
    pub fn key_space(&self, (width, height): (u32, u32)) -> Size {
        Size {
            width: f64::from(width),
            height: f64::from(height),
            strip: f64::from(self.strip_height()),
            side_margin: f64::from(self.side_margin),
            half: f64::from(self.half),
        }
    }

    /// Size in physical pixels.
    pub fn physical_size(&self) -> (u32, u32) {
        (self.size.0 * self.scale, self.size.1 * self.scale)
    }

    /// Rows of blue, green, red and alpha.
    pub fn pixels(&self) -> &[u8] {
        self.picture.pixels()
    }

    /// Whether it has to be drawn again soon although nothing happens.
    pub fn is_fading(&self) -> bool {
        self.lights
            .iter()
            .any(|light| matches!(light, Light::Fading(_)))
    }

    /// The corners of the keyboard, in logical pixels. They go around those of the keys.
    pub fn corner(&self) -> f64 {
        self.looks.first().map_or(0.0, |look| {
            let key = inside(look.area);
            key.height * CORNER + key.y - f64::from(self.strip_height())
        })
    }

    /// Bring the picture up to date. Returns the parts that changed. `now` is the time since
    /// any moment that stays the same.
    pub fn draw<P: Copy + PartialEq>(
        &mut self,
        board: &Board<P>,
        size: (u32, u32),
        scale: u32,
        now: Duration,
    ) -> Vec<Damage> {
        let is_new_size = (self.size, self.scale) != (size, scale);
        let is_other_part = self.page.has_other_keys(&board.page());
        if is_new_size || is_other_part {
            (self.size, self.scale) = (size, scale);
            self.paint_shapes(board);
        }
        self.update_lights(board, now);
        let keys = &board.layout().keys;
        let looks: Vec<_> = keys
            .iter()
            .zip(&self.lights)
            .enumerate()
            .map(|(index, (key, light))| {
                self.look(board, key, (*light, board.is_sliding(index)), now)
            })
            .collect();
        let everything = is_new_size
            || is_other_part
            || looks.len() != self.looks.len()
            || looks.iter().zip(&self.looks).any(|(a, b)| a.area != b.area);
        let before = std::mem::replace(&mut self.looks, looks.clone());
        if everything {
            self.draw_cards(board.layout().parts());
        }

        let mut damage = Vec::new();
        if everything || self.strip != self.drawn_strip {
            damage.extend(self.draw_strip(board.layout().parts()));
        }
        for (index, look) in looks.iter().enumerate() {
            if everything || before[index] != *look {
                damage.push(self.draw_key(look));
            }
        }
        if everything {
            let (width, height) = self.physical_size();
            damage = vec![Damage {
                x: 0,
                y: 0,
                width: width as i32,
                height: height as i32,
            }];
        }
        damage
    }

    fn update_lights<P: Copy + PartialEq>(&mut self, board: &Board<P>, now: Duration) {
        let count = board.layout().keys.len();
        if self.page != board.page() || self.lights.len() != count {
            self.page = board.page();
            self.lights = vec![Light::Off; count];
        }
        for (index, light) in self.lights.iter_mut().enumerate() {
            *light = match *light {
                _ if board.is_pressed(index) => Light::On,
                Light::On => Light::Fading(now),
                Light::Fading(since) if now.saturating_sub(since) >= FADE => Light::Off,
                same => same,
            };
        }
    }

    fn look<P: Copy + PartialEq>(
        &self,
        board: &Board<P>,
        key: &Key,
        (light, slides): (Light, bool),
        now: Duration,
    ) -> Look {
        let (on, locked) = match key.action {
            Action::Modifier(modifier) => (board.is_on(modifier), board.is_locked(modifier)),
            _ => (false, false),
        };
        let colors = &self.colors;
        let (fill, text) = if on {
            (colors.active, colors.active_text)
        } else if key.is_character() {
            (colors.key, None)
        } else {
            (colors.special(), colors.special_text)
        };
        let text = text.unwrap_or(colors.text);
        let light = match light {
            // The color of keys that are on is light enough.
            _ if on => 0.0,
            Light::Off => 0.0,
            Light::On => 1.0,
            Light::Fading(since) => {
                let passed = now.saturating_sub(since).as_secs_f64();
                // Fast at first.
                (1.0 - passed / FADE.as_secs_f64()).max(0.0).powi(2)
            }
        };
        let shift = board.is_on(Modifier::Shift);
        let fill = mix(fill, colors.pressed(), light);
        let text = mix(text, colors.pressed_text.unwrap_or(colors.text), light);
        let (face, text) = if slides {
            (Face::Symbol(SLIDE), colors.active)
        } else {
            (Face::of(key, shift, locked), text)
        };
        let area = key.area(self.key_space(self.size));
        let inner = inside(area);
        let hint = board
            .more(key)
            .first()
            .filter(|_| inner.width >= inner.height * HINT_ROOM)
            .map(|first| (hint(*first, shift), mix(fill, text, HINT_TEXT)));
        Look {
            area,
            face,
            fill,
            text,
            hint,
            corner: if on { CORNER_ON } else { CORNER },
        }
    }

    /// Paint all that can be on the keys. The files of fonts are only needed for this, and their
    /// memory is free afterwards.
    fn paint_shapes<P: Copy + PartialEq>(&mut self, board: &Board<P>) {
        self.shapes.clear();
        let mut painter = self.take_painter();
        for key in board.layouts().into_iter().flat_map(|layout| &layout.keys) {
            let area = key.area(self.key_space(self.size));
            let normal = [false, true].map(|shift| Face::of(key, shift, shift));
            let mut faces = normal
                .map(|face| (self.face_size(&face, area), face))
                .to_vec();
            if key.is_space() {
                let face = Face::Symbol(SLIDE);
                faces.push((self.face_size(&face, area), face));
            }
            if let Some(first) = key.more.first() {
                let size = self.hint_size(area);
                faces.extend([false, true].map(|shift| (size, hint(*first, shift))));
            }
            for (fit, face) in faces {
                if self.shapes.contains_key(&(face.clone(), fit)) {
                    continue;
                }
                let (size, room) = fit;
                let shape = match &face {
                    Face::Symbol(path) => tapdraw::symbol(path, size, [255; 3]).map(Shape::from),
                    Face::Text(text) => paint_text(&mut painter, text, size, room.into()),
                };
                if let Some(shape) = shape {
                    self.shapes.insert((face, fit), shape);
                }
            }
        }
        self.keep_painter(painter);
    }

    fn face_size(&self, face: &Face, area: Area) -> Fit {
        let share = match face {
            Face::Symbol(SLIDE) => WIDE_SYMBOL,
            Face::Symbol(_) => SYMBOL,
            Face::Text(text) if text.chars().count() > 1 => WORD,
            Face::Text(_) => CHARACTER,
        };
        let key = inside(area);
        let mut size = key.height * share;
        if let Face::Symbol(_) = face {
            size = size.min(key.width * ROOM);
        }
        self.fit(size, area)
    }

    fn hint_size(&self, area: Area) -> Fit {
        self.fit(inside(area).height * HINT, area)
    }

    fn fit(&self, size: f64, area: Area) -> Fit {
        let pixels = |length: f64| (length * f64::from(self.scale)).round().max(1.0) as u32;
        (pixels(size), pixels(inside(area).width * ROOM))
    }

    /// The keyboard without its keys. What is beside the halves stays clear.
    fn draw_cards(&mut self, parts: &[Part]) {
        let (width, height) = self.physical_size();
        self.picture = Picture::new((width, height));
        let scale = f64::from(self.scale);
        let radius = self.corner() * scale;
        for part in parts {
            let area = self.key_space(self.size).card(*part);
            let card = Damage {
                x: (area.x * scale).round() as i32,
                y: 0,
                width: (area.width * scale).round() as i32,
                height: height as i32,
            };
            self.picture
                .fill_rounded(card, radius, self.colors.background());
        }
    }

    /// The suggestions, each in its part of the width, with lines in between.
    fn draw_strip(&mut self, parts: &[Part]) -> Vec<Damage> {
        self.drawn_strip = self.strip.clone();
        let Some(strip) = self.strip.clone() else {
            return Vec::new();
        };
        let places = self.key_space(self.size).suggestions(parts);
        let scale = f64::from(self.scale);
        let background = self.colors.background();
        let mut painter = self.take_painter();
        let mut damage = Vec::new();
        for (index, area) in places.iter().enumerate() {
            let place = self.pixels_of(inside(*area));
            self.picture.fill_rounded(place, 0.0, background);
            damage.push(place);
            let is_pressed = strip.pressed == Some(index);
            if is_pressed {
                let corner = CORNER * f64::from(place.height);
                self.picture
                    .fill_rounded(place, corner, self.colors.pressed());
            }
            let Some(word) = strip.words.get(index) else {
                continue;
            };
            let size = (area.height * SUGGESTION * scale).round() as u32;
            let room = f64::from(place.width) * ROOM;
            if let Some(shape) = paint_text(&mut painter, word, size, room) {
                let pressed = self.colors.pressed_text.filter(|_| is_pressed);
                let color = pressed.unwrap_or(self.colors.text);
                self.picture.draw_centered(&shape, place, color);
            }
        }
        // They are between neighbors, and not beside the gap of a split keyboard.
        for pair in places.windows(2) {
            let (left, right) = (pair[0], pair[1]);
            let height = left.height * DIVIDER;
            let line = Area {
                x: right.x - 0.5,
                y: left.y + (left.height - height) / 2.0,
                width: 1.0,
                height,
            };
            if (left.x + left.width - right.x).abs() < 1.0 {
                let color = mix(background, self.colors.text, DIVIDER_TEXT);
                let line = self.pixels_of(line);
                self.picture.fill_rounded(line, 0.0, color);
                damage.push(line);
            }
        }
        self.keep_painter(painter);
        damage
    }

    /// Where something is in physical pixels.
    fn pixels_of(&self, area: Area) -> Damage {
        let scale = f64::from(self.scale);
        let (x, y) = ((area.x * scale).round(), (area.y * scale).round());
        Damage {
            x: x as i32,
            y: y as i32,
            width: (((area.x + area.width) * scale).round() - x) as i32,
            height: (((area.y + area.height) * scale).round() - y) as i32,
        }
    }

    fn draw_key(&mut self, look: &Look) -> Damage {
        let key = self.pixels_of(inside(look.area));
        // Its corners may have been less round before.
        self.picture
            .fill_rounded(key, 0.0, self.colors.background());
        self.picture
            .fill_rounded(key, look.corner * f64::from(key.height), look.fill);
        let size = self.face_size(&look.face, look.area);
        if let Some(shape) = self.shapes.get(&(look.face.clone(), size)) {
            self.picture.draw_centered(shape, key, look.text);
        }
        if let Some((hint, color)) = &look.hint {
            let size = self.hint_size(look.area);
            if let Some(shape) = self.shapes.get(&(hint.clone(), size)) {
                let gap = (HINT_GAP * f64::from(key.height)) as i32;
                let x = key.x + key.width - gap - shape.width;
                self.picture.draw(shape, x, key.y + gap / 2, *color);
            }
        }
        key
    }
}

fn new_painter() -> Painter {
    Painter::new(Library::system()).with_spare_font(SPARE_FONT)
}

/// The character in the corner of a key.
fn hint(first: char, shift: bool) -> Face {
    let character = if shift { capital(first) } else { first };
    Face::Text(character.to_string())
}

/// Draws the menu of a key that is held. The characters are painted once for each menu.
pub struct MenuPainter {
    shapes: Vec<Option<Shape>>,
    size: (u32, u32),
    scale: u32,
}

impl MenuPainter {
    fn new(painter: &mut Painter, menu: &Menu, scale: u32) -> Self {
        let pixels = |length: f64| (length * f64::from(scale)).round().max(1.0) as u32;
        let area = inside(menu.area);
        let room = menu.area.width / menu.characters.len() as f64 * ROOM * f64::from(scale);
        let paint = |c: &char| {
            let text = c.to_string();
            paint_text(painter, &text, pixels(area.height * CHARACTER), room)
        };
        Self {
            shapes: menu.characters.iter().map(paint).collect(),
            size: (pixels(menu.area.width), pixels(menu.area.height)),
            scale,
        }
    }

    pub fn draw(&self, menu: &Menu, colors: &Colors) -> Picture {
        let mut picture = Picture::new(self.size);
        let (width, height) = (self.size.0 as i32, self.size.1 as i32);
        let whole = Damage {
            x: 0,
            y: 0,
            width,
            height,
        };
        let corner = CORNER * f64::from(height);
        // A thin edge sets it apart from the keys, which can have a similar color.
        let edge = self.scale as i32;
        picture.fill_rounded(whole, corner, mix(colors.key, colors.active, MENU_EDGE));
        let fill = mix(colors.key, colors.active, MENU);
        picture.fill_rounded(shrunk(whole, edge), corner - f64::from(edge), fill);
        let count = self.shapes.len() as i32;
        let gap = (MARGIN * f64::from(self.scale)) as i32;
        for (index, shape) in self.shapes.iter().enumerate() {
            let left = width * index as i32 / count;
            let cell = Damage {
                x: left,
                width: width * (index as i32 + 1) / count - left,
                ..whole
            };
            let mut text = colors.text;
            if menu.chosen == Some(index) {
                let light = shrunk(cell, gap);
                let corner = corner - f64::from(gap);
                picture.fill_rounded(light, corner, colors.active);
                text = colors.active_text.unwrap_or(colors.text);
            }
            if let Some(shape) = shape {
                picture.draw_centered(shape, cell, text);
            }
        }
        picture
    }
}

fn shrunk(area: Damage, by: i32) -> Damage {
    Damage {
        x: area.x + by,
        y: area.y + by,
        width: area.width - 2 * by,
        height: area.height - 2 * by,
    }
}

/// The box that is drawn for a key.
fn inside(area: Area) -> Area {
    let margin = MARGIN.min(area.height * MOST_MARGIN);
    Area {
        x: area.x + margin,
        y: area.y + margin,
        width: area.width - 2.0 * margin,
        height: area.height - 2.0 * margin,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    const START: Duration = Duration::ZERO;

    fn find(board: &Board<u32>, name: &str) -> usize {
        let mut keys = board.layout().keys.iter();
        keys.position(|k| k.name == name).unwrap()
    }

    #[test]
    fn only_changed_keys_are_redrawn() {
        let config = Config::default();
        let mut board: Board<u32> = Board::new(config.layouts, 0, config.split);
        let mut canvas = Canvas::new(
            config.colors.clone(),
            config.side_margin,
            config.split_width,
        );
        let size = (1250, 300);
        let all = canvas.draw(&board, size, 2, START);
        assert_eq!((all.len(), all[0].width, all[0].height), (1, 2500, 600));
        assert_eq!(canvas.pixels().len(), 2500 * 600 * 4);
        assert_eq!(canvas.draw(&board, size, 2, START), []);

        board.press(0, find(&board, "q"), 0.0);
        let changed = canvas.draw(&board, size, 2, START);
        assert_eq!(changed.len(), 1);
        let start = ((changed[0].y + 50) * 2500 + changed[0].x + 20) as usize * 4;
        let at = |canvas: &Canvas| canvas.pixels()[start..start + 4].to_vec();
        assert_eq!(at(&canvas), config.colors.pressed());

        canvas.set_colors(config.light_colors.clone());
        assert_eq!(canvas.draw(&board, size, 2, START), all);
        assert_eq!(at(&canvas), config.light_colors.pressed());
        canvas.set_colors(config.light_colors);
        assert_eq!(canvas.draw(&board, size, 2, START), []);

        canvas.set_widths(200, 470);
        assert_eq!(canvas.draw(&board, size, 2, START), all);
        let beside = (300 * 2500 + 300) * 4;
        let pixel = &canvas.pixels()[beside..beside + 4];
        assert_eq!(pixel, canvas.colors.background());
        assert_eq!(canvas.draw(&board, size, 2, START), []);
    }

    #[test]
    fn the_light_on_a_key_fades_and_then_everything_rests() {
        let config = Config::default();
        let mut board: Board<u32> = Board::new(config.layouts, 0, config.split);
        let mut canvas = Canvas::new(
            config.colors.clone(),
            config.side_margin,
            config.split_width,
        );
        let q = find(&board, "q");
        let mut draw = |board: &Board<u32>, now: u64| {
            let changed = canvas.draw(board, (1250, 300), 1, Duration::from_millis(now));
            (changed.len(), canvas.is_fading(), canvas.looks[q].fill)
        };
        draw(&board, 0);
        board.press(0, q, 0.0);
        assert_eq!(draw(&board, 5000), (1, false, config.colors.pressed()));
        board.release(0);
        // The first picture after that is the same, but there have to be more.
        assert_eq!(draw(&board, 9000), (0, true, config.colors.pressed()));
        let (changed, fading, fill) = draw(&board, 9050);
        assert_eq!((changed, fading), (1, true));
        assert!(![config.colors.pressed(), config.colors.key].contains(&fill));
        assert_eq!(draw(&board, 9200), (1, false, config.colors.key));
        assert_eq!(draw(&board, 9300).0, 0);
    }

    #[test]
    fn the_corners_are_round() {
        let config = Config::default();
        let board: Board<u32> = Board::new(config.layouts, 0, config.split);
        let mut canvas = Canvas::new(
            config.colors.clone(),
            config.side_margin,
            config.split_width,
        );
        canvas.draw(&board, (1250, 300), 1, START);
        let at = |x: usize, y: usize| canvas.pixels()[(y * 1250 + x) * 4..][..4].to_vec();
        for x in [0, 1249] {
            assert_eq!(at(x, 0), [0; 4]);
            assert_eq!(at(x, 299), [0; 4]);
        }
        assert_eq!(at(625, 0), config.colors.background());
        // What the compositor is told to be solid has to be.
        let corner = canvas.corner().ceil() as usize;
        assert_eq!((at(corner, 0)[3], at(0, corner)[3]), (255, 255));
    }

    #[test]
    fn it_is_clear_between_the_halves() {
        let config = Config::default();
        let mut board: Board<u32> = Board::new(config.layouts, 0, true);
        let mut canvas = Canvas::new(config.colors.clone(), 30, 400);
        let all = canvas.draw(&board, (1250, 300), 1, START);
        let at = |canvas: &Canvas, x: usize| canvas.pixels()[(2 * 1250 + x) * 4..][..4].to_vec();
        let solid = config.colors.background().to_vec();
        for (x, wanted) in [(200, &solid), (625, &vec![0; 4]), (1050, &solid)] {
            assert_eq!(&at(&canvas, x), wanted, "{x}");
        }
        board.set_split(false);
        assert_eq!(canvas.draw(&board, (1250, 300), 1, START), all);
        assert_eq!(at(&canvas, 625), solid);
    }

    #[test]
    fn special_keys_can_have_their_own_text_color() {
        let mut config = Config::default();
        let red = [0, 0, 255, 255];
        config.colors.special_text = Some(red);
        let mut board: Board<u32> = Board::new(config.layouts, 0, config.split);
        let mut canvas = Canvas::new(
            config.colors.clone(),
            config.side_margin,
            config.split_width,
        );
        let (q, tab) = (find(&board, "q"), find(&board, "tab"));
        canvas.draw(&board, (1250, 300), 1, START);
        assert_eq!(canvas.looks[tab].text, red);
        assert_eq!(canvas.looks[q].text, config.colors.text);
        assert!(canvas.pixels().chunks(4).any(|pixel| pixel == red));
        // While pressed, a key has the text of pressed keys.
        board.press(0, tab, 0.0);
        canvas.draw(&board, (1250, 300), 1, START);
        assert_eq!(canvas.looks[tab].text, config.colors.text);
    }

    #[test]
    fn suggestions_are_drawn_above_the_keys() {
        let config = Config::default();
        let mut board: Board<u32> = Board::new(config.layouts, 0, false);
        let mut canvas = Canvas::new(config.colors.clone(), 30, 470);
        canvas.draw(&board, (1250, 300), 1, START);
        let q = find(&board, "q");
        let (before, corner) = (canvas.looks[q].area, canvas.corner());

        let strip = |words: &[&str], pressed| {
            let words = words.iter().map(|word| word.to_string()).collect();
            Some(Strip { words, pressed })
        };
        canvas.set_strip(strip(&[], None));
        let size = (1250, 300 + canvas.strip_height());
        assert_eq!(canvas.draw(&board, size, 1, START)[0].height, size.1 as i32);
        // The keys are as large as before.
        let after = canvas.looks[q].area;
        assert_eq!((after.height, after.y), (before.height, before.y + 44.0));
        assert!((canvas.corner() - corner).abs() < 0.001);

        let light = config.colors.pressed();
        let count = |canvas: &Canvas, color| {
            let rows = &canvas.pixels()[..1250 * 48 * 4];
            rows.chunks(4).filter(|pixel| *pixel == color).count()
        };
        assert_eq!(count(&canvas, config.colors.text), 0);
        canvas.set_strip(strip(&["the", "this"], None));
        let damage = canvas.draw(&board, size, 1, START);
        assert!(!damage.is_empty() && damage.iter().all(|part| part.y + part.height <= 48));
        assert!(count(&canvas, config.colors.text) > 10);
        assert_eq!(count(&canvas, light), 0);
        assert_eq!(canvas.draw(&board, size, 1, START), []);
        canvas.set_strip(strip(&["the", "this"], Some(1)));
        canvas.draw(&board, size, 1, START);
        assert!(count(&canvas, light) > 1000);

        // They have a place on halves, too, and go away without a trace.
        board.set_split(true);
        canvas.draw(&board, size, 1, START);
        assert!(count(&canvas, config.colors.text) > 10);
        canvas.set_strip(None);
        assert_eq!(canvas.draw(&board, (1250, 300), 1, START).len(), 1);
        assert_eq!(count(&canvas, light), 0);
    }

    #[test]
    fn everything_on_the_keys_can_be_drawn() {
        let config = Config::parse("layouts = ['en', 'uk']").0;
        let mut board: Board<u32> = Board::new(config.layouts, 1, config.split);
        // Narrow keys as well, where words have to shrink.
        let sizes = [(1250, 300), (400, 300), (1250, 100)];
        for (size, split) in sizes.into_iter().flat_map(|s| [(s, false), (s, true)]) {
            board.set_split(split);
            let mut canvas = Canvas::new(
                config.colors.clone(),
                config.side_margin,
                config.split_width,
            );
            for _side in 0..2 {
                canvas.draw(&board, size, 1, START);
                for (key, look) in board.layout().keys.iter().zip(&canvas.looks) {
                    for shift in [false, true] {
                        let face = Face::of(key, shift, shift);
                        let shape = (face.clone(), canvas.face_size(&face, look.area));
                        let Some(shape) = canvas.shapes.get(&shape) else {
                            assert_eq!(key.name, "space");
                            continue;
                        };
                        assert!(shape.cover.iter().any(|cover| *cover > 30), "{face:?}");
                        assert!(f64::from(shape.width) <= inside(look.area).width.ceil());
                    }
                }
                board.press(0, find(&board, "symbols"), 0.0);
                board.release(0);
            }
        }
    }

    #[test]
    fn held_keys_and_their_menu() {
        let config = Config::default();
        let colors = config.colors.clone();
        let mut board: Board<u32> = Board::new(config.layouts, 0, config.split);
        let mut canvas = Canvas::new(colors.clone(), config.side_margin, config.split_width);
        let size = (1250, 300);
        canvas.draw(&board, size, 1, START);
        let (e, space) = (find(&board, "e"), find(&board, "space"));
        assert!(canvas.looks[e].hint.is_some() && canvas.looks[space].hint.is_none());

        board.press(0, e, 0.0);
        board.hold(0, canvas.key_space(size));
        let menu = board.menu().unwrap();
        let picture = canvas.menu_painter(menu, 2).draw(menu, &colors);
        let (width, height) = picture.size();
        assert_eq!(f64::from(height), (menu.area.height * 2.0).round());
        let across = width as usize / menu.characters.len();
        for column in 0..menu.characters.len() {
            // To the left of the character.
            let at = (height as usize / 2 * width as usize + column * across + 14) * 4;
            let is_lit = picture.pixels()[at..at + 4] == colors.active;
            assert_eq!(is_lit, menu.chosen == Some(column), "{column}");
        }
        board.release(0);

        // Without them there is nothing in the corners either.
        board.set_extras(false, true);
        canvas.draw(&board, size, 1, START);
        assert!(canvas.looks[e].hint.is_none());

        board.press(0, space, 0.0);
        board.slide(0, (100.0, 0.0));
        canvas.draw(&board, size, 1, START);
        assert_eq!(canvas.looks[space].face, Face::Symbol(SLIDE));
        assert_eq!(canvas.looks[space].text, colors.active);
    }
}
