//! Draws the lock screen, which is the program `tap-lock`.

use tapdraw::tiny_skia::PathBuilder;

use super::{add_rounded, ink, mix, panel::behind, Canvas, Labels, Rows, Style, HIGHLIGHT};
use crate::{clock::Now, map::Rect};

const PADLOCK: &str = "M6 11h12v9H6zM8.5 11V7.5a3.5 3.5 0 017 0V11";
const EYE: &str = "M2 12s3.6-6.5 10-6.5S22 12 22 12s-3.6 6.5-10 6.5S2 12 2 12zM12 9.2a2.8 2.8 0 \
                   100 5.6 2.8 2.8 0 000-5.6";
const ARROW: &str = "M5 12h14M13 6l6 6-6 6";
const SYMBOL: f64 = 22.0;

/// Room for the time with the date below it, in logical pixels.
pub const LOCK_CLOCK: (f64, f64) = (620.0, 230.0);
/// The time: its size at most, and where the middle of the two lines is.
const TIME: u32 = 136;
const TIME_AT: f64 = 90.0;
const DATE_AT: f64 = 194.0;
const DATE: Style = (20, 500);

/// Room for the field, with a line of text below it.
pub const FIELD: (f64, f64) = (400.0, 104.0);
/// The field while it is closed, and while it is open.
const CLOSED: (f64, f64) = (132.0, 44.0);
const OPEN: (f64, f64) = (360.0, 60.0);
const NOTE: Style = (15, 500);
/// Letters are as far apart as the dots that stand for them.
const LETTER: Style = (20, 500);
const STEP: f64 = 19.0;
const DOT: f64 = 5.0;
/// Space for a button at each end.
const BUTTON: f64 = 60.0;

/// The field for the password.
#[derive(Debug, Clone, Copy, Default)]
pub struct Field<'a> {
    /// From 0, a button at the bottom of the screen, to 1.
    pub open: f64,
    /// How many letters there are.
    pub count: usize,
    /// The letters, if they are to be shown.
    pub letters: Option<&'a str>,
    /// What goes below it, if there is anything to say.
    pub note: &'a str,
    /// The password is being checked.
    pub is_busy: bool,
    pub on_eye: bool,
    pub on_enter: bool,
}

impl Field<'_> {
    fn place(&self) -> Rect {
        let between = |from: f64, to: f64| from + (to - from) * self.open;
        let (w, h) = (between(CLOSED.0, OPEN.0), between(CLOSED.1, OPEN.1));
        Rect {
            x: (FIELD.0 - w) / 2.0,
            y: (OPEN.1 - h) / 2.0 + 4.0,
            w,
            h,
        }
    }

    /// The buttons to show the password and to send it off, when it is open.
    pub fn buttons() -> [Rect; 2] {
        let open = Field {
            open: 1.0,
            ..Field::default()
        };
        let place = open.place();
        let button = |x| Rect {
            x,
            w: BUTTON,
            ..place
        };
        [button(place.x), button(place.right() - BUTTON)]
    }

    /// The middle of the field.
    pub fn middle() -> f64 {
        OPEN.1 / 2.0 + 4.0
    }
}

impl Canvas {
    fn everything(&mut self) -> Rows {
        let all = Rows {
            start: 0,
            end: self.pixels.height(),
        };
        self.clear(all);
        all
    }

    /// One pixel for what is over the wallpaper, so that text can be read on it.
    pub fn veil(&mut self, labels: &Labels, shown: f64) -> Rows {
        self.pixels.fill(ink(behind(labels), shown));
        Rows { start: 0, end: 1 }
    }

    /// The time, the date and the battery.
    pub fn lock_clock(&mut self, labels: &mut Labels, now: &Now) -> Rows {
        let all = self.everything();
        let color = labels.colors.text;
        let middle = LOCK_CLOCK.0 / 2.0;
        if let Some(time) = labels.text(&now.time, (TIME, 500), color, self.scale) {
            self.put(&time.picture, (middle, TIME_AT), None, 1.0);
        }
        let width = |labels: &mut Labels, text: &str, scale| {
            let label = labels.text(text, DATE, color, scale);
            label.map_or(0.0, |label| label.width)
        };
        let date = width(labels, &now.date, self.scale);
        let battery = now
            .battery
            .map_or(0.0, |_| labels.battery_width(now, self.scale));
        let gap = if battery > 0.0 { 16.0 } else { 0.0 };
        let left = middle - (date + gap + battery) / 2.0;
        self.write(labels, (&now.date, DATE), (left, DATE_AT), 1.0);
        let right = left + date + gap + battery;
        self.battery(labels, (right, DATE_AT), now, 1.0);
        all
    }

    pub fn lock_field(&mut self, labels: &mut Labels, field: &Field) -> Rows {
        let all = self.everything();
        let colors = labels.colors;
        let place = field.place();
        let middle = (place.x + place.w / 2.0, place.y + place.h / 2.0);
        let color = mix(colors.active, colors.piece, field.open);
        self.block(place, [place.h / 2.0; 4], color);

        let closed = 1.0 - 2.0 * field.open;
        if let Some(lock) = labels.symbol(PADLOCK, SYMBOL, colors.active_text, self.scale) {
            self.put(&lock, middle, None, closed);
        }
        let shown = 2.0 * field.open - 1.0;
        if shown <= 0.0 {
            return all;
        }
        self.typed(labels, field, middle, shown);
        let [eye, enter] = Field::buttons().map(|button| button.x + button.w / 2.0);
        if field.count > 0 {
            let part = if field.on_eye { 1.0 } else { 0.7 };
            if let Some(symbol) = labels.symbol(EYE, SYMBOL, colors.text, self.scale) {
                self.put(&symbol, (eye, middle.1), None, part * shown);
            }
        }
        // It looks like something to press once there is something to send.
        let is_ready = field.count > 0 && !field.is_busy;
        if is_ready {
            let light = if field.on_enter { 2.0 * HIGHLIGHT } else { 0.0 };
            let mut round = PathBuilder::new();
            round.push_circle(enter as f32, middle.1 as f32, 23.0);
            let color = mix(colors.active, colors.active_text, light);
            self.fill(round.finish(), ink(color, shown));
        }
        let (color, part) = if is_ready {
            (colors.active_text, 1.0)
        } else {
            (colors.text, 0.4)
        };
        if let Some(arrow) = labels.symbol(ARROW, SYMBOL, color, self.scale) {
            self.put(&arrow, (enter, middle.1), None, part * shown);
        }
        self.below(labels, field.note, shown);
        all
    }

    /// What was typed, or what to type.
    fn typed(&mut self, labels: &mut Labels, field: &Field, (middle, y): (f64, f64), shown: f64) {
        let colors = labels.colors;
        if field.count == 0 {
            let label = labels.text("Password", (17, 500), colors.text, self.scale);
            if let Some(label) = label {
                self.put(&label.picture, (middle, y), None, 0.6 * shown);
            }
            return;
        }
        let shown = if field.is_busy { 0.45 * shown } else { shown };
        // The last ones, if there is not enough room.
        let most = ((OPEN.0 - 2.0 * BUTTON) / STEP) as usize;
        let count = field.count.min(most);
        let left = middle - (count - 1) as f64 / 2.0 * STEP;
        let mut dots = PathBuilder::new();
        for index in 0..count {
            let x = left + index as f64 * STEP;
            let letter = field.letters.and_then(|letters| {
                let letter = letters.chars().nth(field.count - count + index)?;
                // One by one, so that the password is nowhere in what is kept of texts.
                labels.text(
                    letter.encode_utf8(&mut [0; 4]),
                    LETTER,
                    colors.text,
                    self.scale,
                )
            });
            match letter {
                Some(letter) => self.put(&letter.picture, (x, y), None, shown),
                None => dots.push_circle(x as f32, y as f32, DOT as f32),
            }
        }
        self.fill(dots.finish(), ink(colors.text, shown));
    }

    /// A line below the field, on something that makes it easy to read.
    fn below(&mut self, labels: &mut Labels, note: &str, shown: f64) {
        let room = FIELD.0 - 32.0;
        let color = labels.colors.text;
        let Some((_, label)) = labels.text_within(note, NOTE, color, (room, self.scale)) else {
            return;
        };
        let place = Rect {
            x: (FIELD.0 - label.width) / 2.0 - 14.0,
            y: 74.0,
            w: label.width + 28.0,
            h: 28.0,
        };
        let mut path = PathBuilder::new();
        add_rounded(&mut path, place, [14.0; 4]);
        self.fill(path.finish(), ink(labels.colors.piece, 0.8 * shown));
        let at = (FIELD.0 / 2.0, place.y + place.h / 2.0);
        self.put(&label.picture, at, None, shown);
    }
}
