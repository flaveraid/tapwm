//! Text and symbols, which are painted once and then kept.

use std::{
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use tapdraw::{
    tiny_skia::{Color as Ink, Pixmap},
    Font, Library, Painter,
};

#[cfg(feature = "clock")]
use crate::clock::Now;
use crate::config::{Color, Colors, Config};

pub const TEXT: u32 = 14;
pub const WEIGHT: u32 = 600;
/// Space between an icon and a name, and at both ends of them.
pub const BETWEEN: f64 = 7.0;
pub const ENDS: f64 = 12.0;
/// How much lighter a piece gets under the mouse.
pub const HIGHLIGHT: f64 = 0.1;
/// The clock: space at both ends, and the size of the battery.
pub const CLOCK_ENDS: f64 = 14.0;
pub const BATTERY: (f64, f64) = (20.0, 11.0);
/// A battery with less than this gets another color.
pub const LOW: u32 = 15;
pub const BOLT: &str = "M13 3L6 13h5l-1 8 8-11h-6z";
pub const LIGHTNING: &str = "M13 3L5 14h6l-1 7 9-11h-7z";
pub const BACK: &str = "M15 5l-7 7 7 7";
pub const CROSS: &str = "M6 6l12 12M18 6L6 18";
pub const UNDO: &str = "M9 14L4 9l5-5M4 9h10a5.5 5.5 0 0 1 0 11h-3";

/// Upper bound on cached text bitmaps and truncated strings before clearing.
const MOST_TEXTS: usize = 700;

/// Size in logical pixels, and weight.
pub type Style = (u32, u32);
pub const NORMAL: Style = (TEXT, WEIGHT);

/// Text, color and scale.
pub type LabelKey = (String, Color, u32);

/// A name as a picture.
#[derive(Clone)]
pub struct Label {
    pub picture: Rc<Pixmap>,
    /// In logical pixels.
    pub width: f64,
}

pub struct Labels {
    library: Library,
    painter: Option<Painter>,
    /// It has painted something since `rest`.
    is_awake: bool,
    pub colors: Colors,
    /// tapwm blurs what is behind see-through surfaces.
    pub is_blurred: bool,
    /// The parts of the clock on the bar, and the shortcuts, so that a new minute or another app
    /// does not need any fonts.
    marks: HashMap<LabelKey, Option<Label>>,
    /// The width of the widest digit.
    digits: HashMap<Style, f64>,
    widths: HashMap<(String, Style), f64>,
    /// Text that does not stay for long.
    texts: HashMap<(LabelKey, Style), Option<Label>>,
    /// The part of it that fits into a room.
    fitting: HashMap<(String, Style, i32), Option<String>>,
    symbols: HashMap<(&'static str, u32, Color), Option<Rc<Pixmap>>>,
}

impl Labels {
    /// `library` is where the apps are installed.
    pub fn new(config: &Config, library: &Library) -> Self {
        Self::with_colors(config.colors, library)
    }

    pub fn with_library(library: &Library) -> Self {
        let black = [0; 3];
        Self::with_colors(
            Colors {
                piece: black,
                text: black,
                active: black,
                active_text: black,
                outline: black,
            },
            library,
        )
    }

    pub fn with_colors(colors: Colors, library: &Library) -> Self {
        Self {
            library: library.clone(),
            painter: None,
            is_awake: false,
            colors,
            is_blurred: false,
            marks: HashMap::new(),
            digits: HashMap::new(),
            widths: HashMap::new(),
            texts: HashMap::new(),
            fitting: HashMap::new(),
            symbols: HashMap::new(),
        }
    }

    /// Give memory back until there is something new to paint. Symbols stay: there are only so
    /// many, and each is small.
    pub fn rest(&mut self) {
        self.painter.iter_mut().for_each(Painter::rest);
        self.is_awake = false;
        self.texts.clear();
        self.fitting.clear();
    }

    /// Also drop cached symbol pixmaps.
    pub fn clear_symbols(&mut self) {
        self.symbols.clear();
    }

    /// Something else painted with the fonts.
    pub fn wake(&mut self) {
        self.is_awake = true;
    }

    pub fn painter(&mut self) -> &mut Painter {
        self.is_awake = true;
        self.painter
            .get_or_insert_with(|| Painter::new(self.library.clone()))
    }

    /// Measure `text` in logical pixels, caching up to `4 * MOST_TEXTS` entries.
    pub fn width(&mut self, text: &str, style: Style) -> f64 {
        let key = (text.to_string(), style);
        if let Some(width) = self.widths.get(&key) {
            return *width;
        }
        let font = Font {
            size: style.0,
            weight: style.1,
            color: [0; 3],
        };
        let width = self
            .painter()
            .fit(text, font, f64::INFINITY)
            .map_or(0.0, |text| text.width);
        if self.widths.len() > 4 * MOST_TEXTS {
            self.widths.clear();
        }
        self.widths.insert(key, width);
        width
    }

    /// Measure `text` preserving trailing spaces.
    pub fn length(&mut self, text: &str, style: Style) -> f64 {
        self.width(&format!("{}.", spaced(text)), style) - self.width(".", style)
    }

    /// Truncate `text` with an ellipsis to fit within `room`, cached by `(text, style, room)`.
    pub fn within(&mut self, text: &str, style: Style, room: f64) -> String {
        if self.width(text, style) <= room {
            return text.into();
        }
        let key = (text.to_string(), style, room as i32);
        if let Some(Some(cut)) = self.fitting.get(&key) {
            return cut.clone();
        }
        let letters: Vec<char> = text.chars().collect();
        let (mut fits, mut too_many) = (0, letters.len());
        while too_many - fits > 1 {
            let middle = (fits + too_many) / 2;
            if self.width(&cut(&letters, middle), style) <= room {
                fits = middle;
            } else {
                too_many = middle;
            }
        }
        let shortened = cut(&letters, fits);
        if self.fitting.len() > MOST_TEXTS {
            self.fitting.clear();
        }
        self.fitting.insert(key, Some(shortened.clone()));
        shortened
    }

    /// Text in any size, which is kept until `rest`.
    pub fn text(&mut self, text: &str, style: Style, color: Color, scale: u32) -> Option<Label> {
        let key = ((text.to_string(), color, scale), style);
        if let Some(label) = self.texts.get(&key) {
            return label.clone();
        }
        let label = self.paint_name(text, style, color, scale);
        if self.texts.len() > MOST_TEXTS {
            self.texts.clear();
        }
        self.texts.insert(key, label.clone());
        label
    }

    /// The same, but cut if it is wider than `room`. Returns what is left as well.
    pub fn text_within(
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
            let fits = match whole {
                Some(whole) if whole.width > room => self.shorten(text, font, (room, whole.width)),
                whole => whole.map(|_| text.to_string()),
            };
            if self.fitting.len() > MOST_TEXTS {
                self.fitting.clear();
            }
            self.fitting.insert(key.clone(), fits);
        }
        let fits = self.fitting.get(&key).cloned().flatten()?;
        let label = self.text(&fits, (size, weight), color, scale)?;
        Some((fits, label))
    }

    /// The same, unless it takes longer than there is `patience`, which is nothing then.
    pub fn text_in_time(
        &mut self,
        (text, style): (&str, Style),
        color: Color,
        (room, scale): (f64, u32),
        patience: &mut Option<Duration>,
    ) -> Option<Label> {
        let key = (text.to_string(), style, room as i32);
        let is_known = self.fitting.contains_key(&key);
        if !is_known && patience.is_none_or(|patience| patience.is_zero()) {
            *patience = None;
            return None;
        }
        let started = Instant::now();
        let label = self.text_within(text, style, color, (room, scale));
        if let Some(patience) = patience.as_mut().filter(|_| !is_known) {
            *patience = patience.saturating_sub(started.elapsed());
        }
        label.map(|(_, label)| label)
    }

    /// One of the drawings in `symbols`.
    pub fn symbol(
        &mut self,
        path: &'static str,
        size: f64,
        color: Color,
        scale: u32,
    ) -> Option<Rc<Pixmap>> {
        let size = (size * f64::from(scale)).round() as u32;
        let new = || {
            let mut symbol = tapdraw::symbol(path, size, color);
            symbol.iter_mut().for_each(swap);
            symbol.map(Rc::new)
        };
        let known = self.symbols.entry((path, size, color));
        known.or_insert_with(new).clone()
    }

    /// The width of the clock with the battery. It has room for any time and any level, so that
    /// it stays the same, and the bar beside it stays where it is.
    #[cfg(feature = "clock")]
    pub fn clock_width(&mut self, now: &Now, scale: u32) -> f64 {
        let time = self.time_width(now, scale);
        let battery = now.battery.map_or(0.0, |_| {
            let percent = self.steady("100%", NORMAL, scale).1;
            BETWEEN + BATTERY.0 + 2.0 + BETWEEN + percent
        });
        (time + battery + 2.0 * CLOCK_ENDS).ceil()
    }

    /// What the widest time needs.
    #[cfg(feature = "clock")]
    pub fn time_width(&mut self, now: &Now, scale: u32) -> f64 {
        let is_twelve = now.time.ends_with('M');
        let widest: &[_] = if is_twelve {
            &["12:00 AM", "12:00 PM"]
        } else {
            &["12:00"]
        };
        let widths = widest.iter().map(|time| self.steady(time, NORMAL, scale).1);
        widths.fold(0.0, f64::max)
    }

    /// Where the parts of a text go if all digits take the same room, so that the others stay
    /// where they are when one changes. These are the middles of the parts, from where the
    /// text starts. Returns the whole width as well.
    pub fn steady(&mut self, text: &str, style: Style, scale: u32) -> (Vec<(String, f64)>, f64) {
        let mut parts: Vec<String> = Vec::new();
        for letter in text.chars() {
            let is_digit = |letter: char| letter.is_ascii_digit() || letter == ' ';
            match parts.last_mut() {
                Some(part) if !is_digit(letter) && !part.ends_with(is_digit) => part.push(letter),
                _ => parts.push(letter.into()),
            }
        }
        let mut x = 0.0;
        let mut placed = Vec::new();
        for part in parts {
            let width = if part == " " {
                f64::from(style.0) * 0.28
            } else if part.starts_with(|letter: char| letter.is_ascii_digit()) {
                self.digit_width(style)
            } else {
                self.mark(&part, style, scale)
                    .map_or(0.0, |label| label.width)
            };
            if part != " " {
                placed.push((part, x + width / 2.0));
            }
            x += width;
        }
        (placed, x)
    }

    pub fn digit_width(&mut self, style: Style) -> f64 {
        if let Some(width) = self.digits.get(&style) {
            return *width;
        }
        let font = Font {
            size: style.0,
            weight: style.1,
            color: [0; 3],
        };
        let widths = ('0'..='9').map(|digit| {
            let text = self.painter().fit(&digit.to_string(), font, f64::INFINITY);
            text.map_or(0.0, |text| text.width)
        });
        let width = widths.fold(0.0, f64::max);
        self.digits.insert(style, width);
        width
    }

    /// A part of a text from `steady`. Those of the bar are kept.
    pub fn mark(&mut self, text: &str, style: Style, scale: u32) -> Option<Label> {
        let color = self.colors.text;
        if style != NORMAL {
            return self.text(text, style, color, scale);
        }
        let key = (text.to_string(), color, scale);
        if let Some(label) = self.marks.get(&key) {
            return label.clone();
        }
        let label = self.paint_name(text, style, color, scale);
        self.marks.insert(key, label.clone());
        label
    }

    pub fn normal_width(&mut self, text: &str, scale: u32) -> f64 {
        let label = self.mark(text, NORMAL, scale);
        label.map_or(0.0, |label| label.width)
    }

    /// The width of what `Canvas::battery` draws.
    #[cfg(feature = "clock")]
    pub fn battery_width(&mut self, now: &Now, scale: u32) -> f64 {
        now.battery.map_or(0.0, |battery| {
            let text = format!("{}%", battery.percent);
            BATTERY.0 + 2.0 + BETWEEN + self.normal_width(&text, scale)
        })
    }

    pub fn is_awake(&self) -> bool {
        self.is_awake
    }

    pub fn paint_name(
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
            picture: Rc::new(picture),
            width: text.width,
        })
    }

    /// The start of a title that is `whole` wide, as much of it as there is room for.
    pub fn shorten(
        &mut self,
        title: &str,
        font: Font,
        (room, whole): (f64, f64),
    ) -> Option<String> {
        let letters: Vec<char> = title.chars().collect();
        let (mut fits, mut too_many) = (0, letters.len());
        // Every try takes a while, so begin where it probably ends.
        let mut next = (letters.len() as f64 * room / whole) as usize;
        let mut step = 1;
        while too_many - fits > 1 {
            let count = next.clamp(fits + 1, too_many - 1);
            let start = cut(&letters, count);
            let text = self.painter().fit(&start, font, f64::INFINITY);
            if text.is_some_and(|text| text.width <= room) {
                (fits, next) = (count, count + step);
            } else {
                (too_many, next) = (count, count.saturating_sub(step));
            }
            step *= 2;
        }
        (fits > 0).then(|| cut(&letters, fits))
    }
}

/// The canvas has red and blue the other way around, as screens want it.
pub fn ink(color: Color, alpha: f64) -> Ink {
    let part = |value: u8| f32::from(value) / 255.0;
    let [r, g, b] = color.map(part);
    Ink::from_rgba(b, g, r, alpha.clamp(0.0, 1.0) as f32).unwrap_or(Ink::BLACK)
}

pub fn mix(a: Color, b: Color, part: f64) -> Color {
    std::array::from_fn(|i| {
        let (a, b) = (f64::from(a[i]), f64::from(b[i]));
        (a + (b - a) * part.clamp(0.0, 1.0)).round() as u8
    })
}

pub fn swap(picture: &mut Pixmap) {
    for pixel in picture.data_mut().chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
}

pub fn cut(letters: &[char], count: usize) -> String {
    let start: String = letters[..count].iter().collect();
    format!("{}…", start.trim_end())
}

/// Replace ASCII spaces with non-breaking spaces so consecutive spaces keep their width.
pub fn spaced(text: &str) -> String {
    text.replace(' ', "\u{a0}")
}

/// Whether `colors` represents a light palette (darker text than pieces).
pub fn is_light(colors: &Colors) -> bool {
    let sum = |color: Color| color.iter().map(|part| u32::from(*part)).sum::<u32>();
    sum(colors.text) < sum(colors.piece)
}

/// The color of the panel itself, which is further away from the text than that of the pieces.
pub fn behind_colors(colors: Colors) -> Color {
    let sum = |color: Color| color.iter().map(|part| u32::from(*part)).sum::<u32>();
    let away = if sum(colors.text) > sum(colors.piece) {
        [0; 3]
    } else {
        [255; 3]
    };
    mix(colors.piece, away, 0.35)
}

/// The color of the panel itself, which is further away from the text than that of the pieces.
pub fn behind(labels: &Labels) -> Color {
    behind_colors(labels.colors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_stay_after_a_rest() {
        let mut labels = Labels::new(&Config::default(), &Library::of(Vec::new()));
        labels.symbol("M0 0h9", 16.0, [0; 3], 2);
        labels.rest();
        assert_eq!(labels.symbols.len(), 1);
    }
}
