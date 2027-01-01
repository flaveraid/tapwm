//! Draws notifications, in a bubble and in the control panel.

use std::rc::Rc;

use tapdraw::{
    tiny_skia::{PathBuilder, Pixmap},
    Font,
};

use super::{add_rounded, ink, mix, Canvas, Label, Labels, Style, CORNERS, HIGHLIGHT};
use crate::{
    bubble::{Look, LINE, TITLE},
    config::{Color, Icons},
    map::Rect,
    notices::Note,
    panel::Line,
};

const HEAD: Style = (15, 600);
const BODY: Style = (14, 450);
const SMALL: Style = (12, 500);
/// How much less secondary text stands out.
const DIM: f64 = 0.72;
/// The text of a bubble has no more lines than this below its title.
const MOST_LINES: usize = 3;

/// What a bubble says, in lines that fit.
pub struct BubbleText {
    pub title: String,
    pub lines: Vec<String>,
}

impl Labels {
    pub fn bubble_text(&mut self, note: &Note, room: f64, scale: u32) -> BubbleText {
        let title = if note.title.is_empty() {
            &note.app
        } else {
            &note.title
        };
        let color = self.colors.text;
        let fits = self.text_within(title, HEAD, color, (room, scale));
        BubbleText {
            title: fits.map_or(String::new(), |(text, _)| text),
            lines: self.wrap(&note.body, BODY, room, MOST_LINES),
        }
    }

    /// Break text into lines. What does not fit into `most` of them is cut.
    fn wrap(&mut self, text: &str, (size, weight): Style, room: f64, most: usize) -> Vec<String> {
        let font = Font {
            size,
            weight,
            color: [0; 3],
        };
        let mut fits = |line: &str| {
            let text = self.painter().fit(line, font, f64::INFINITY);
            text.is_none_or(|text| text.width <= room)
        };
        let mut lines: Vec<String> = Vec::new();
        let mut rest: Vec<&str> = text.split_whitespace().rev().collect();
        while let Some(word) = rest.pop() {
            if let Some(line) = lines.last_mut() {
                let longer = format!("{line} {word}");
                if fits(&longer) {
                    *line = longer;
                    continue;
                }
                if lines.len() == most {
                    // The rest shares the last line, which is cut.
                    rest.push(word);
                    let line = lines.pop().unwrap_or_default();
                    rest.push(&line);
                    let words: Vec<&str> = rest.iter().rev().copied().collect();
                    let whole = words.join(" ");
                    let width = self.painter().fit(&whole, font, f64::INFINITY);
                    let width = width.map_or(room, |text| text.width);
                    lines.extend(self.shorten(&whole, font, (room, width)));
                    return lines;
                }
            }
            lines.push(word.into());
        }
        lines
    }

    /// The picture that an app sent, or its icon.
    fn note_icon(&mut self, note: &Note, size: f64, scale: u32) -> Option<Rc<Pixmap>> {
        // Photos and the like keep their colors.
        let is_photo = note.icon.picture.is_some() || note.icon.name.starts_with('/');
        let icons = self.icons;
        if is_photo {
            self.icons = Icons::Color;
        }
        let own = self.loose_icon(&note.icon, size, scale);
        self.icons = icons;
        own.or_else(|| {
            let owner = &note.owner;
            let app = owner.sandbox.as_deref().unwrap_or(&owner.id);
            self.icon((app, None), size, scale, false)
        })
    }
}

impl Canvas {
    /// Draw a bubble, which has the whole canvas.
    pub fn bubble(&mut self, labels: &mut Labels, look: &Look) {
        let colors = labels.colors;
        let (width, height) = (look.places.width, look.places.height);
        let out = look.out.clamp(0.0, 1.0);
        // From the piece below it, to all of it.
        let from = look.from.1.min(width);
        let w = from + (width - from) * out;
        let x = (look.from.0 - from / 2.0).clamp(0.0, width - from) * (1.0 - out);
        let h = height * out;
        let place = Rect {
            x,
            y: height - h,
            w,
            h,
        };
        let color = mix(colors.piece, colors.text, 0.07);
        let mut path = PathBuilder::new();
        add_rounded(&mut path, place, [CORNERS.2; 4]);
        self.fill(path.finish(), ink(color, out * 2.0));
        let inner = Rect {
            x: place.x + 0.5,
            y: place.y + 0.5,
            w: place.w - 1.0,
            h: place.h - 1.0,
        };
        let mut edge = PathBuilder::new();
        add_rounded(&mut edge, inner, [CORNERS.2 - 0.5; 4]);
        self.stroke(edge.finish(), 1.0, ink(colors.text, 0.18 * out));

        // The rest comes when there is space for it.
        let shown = (out * 2.0 - 1.0).max(0.0);
        if shown <= 0.0 {
            return;
        }
        let icon = look.places.icon;
        self.note_icon(labels, look.note, icon, shown);
        let (x, y) = look.places.text;
        let title = (look.text.title.as_str(), HEAD);
        self.write(labels, title, (x, y + TITLE / 2.0), shown);
        for (index, line) in look.text.lines.iter().enumerate() {
            let y = y + TITLE + (index as f64 + 0.5) * LINE;
            self.write(labels, (line, BODY), (x, y), DIM * shown);
        }
        for (index, place) in look.places.buttons.iter().enumerate() {
            let light = if look.lit == Some(index) {
                HIGHLIGHT
            } else {
                0.0
            };
            let color = mix(mix(color, colors.active, 0.22), colors.text, light);
            let mut path = PathBuilder::new();
            add_rounded(&mut path, *place, [place.h / 2.0; 4]);
            self.fill(path.finish(), ink(color, shown));
            let label = &look.note.actions[index].label;
            let room = (place.w - 20.0, self.scale);
            if let Some((_, label)) = labels.text_within(label, (14, 600), colors.text, room) {
                self.middle(&label, *place, shown);
            }
        }
    }

    /// Text in the middle of a place.
    fn middle(&mut self, label: &Label, place: Rect, shown: f64) {
        let at = (place.x + place.w / 2.0, place.y + place.h / 2.0);
        self.put(&label.picture, at, None, shown);
    }

    fn note_icon(&mut self, labels: &mut Labels, note: &Note, place: Rect, shown: f64) {
        let middle = (place.x + place.w / 2.0, place.y + place.h / 2.0);
        if let Some(icon) = labels.note_icon(note, place.w, self.scale) {
            return self.put(&icon, middle, Some(place.w), shown);
        }
        let colors = labels.colors;
        let mut path = PathBuilder::new();
        add_rounded(&mut path, place, [place.w * 0.32; 4]);
        self.fill(path.finish(), ink(colors.active, 0.25 * shown));
        let letter = note.app.chars().next().unwrap_or('?');
        let letter = letter.to_uppercase().to_string();
        let style = ((place.w * 0.5) as u32, 600);
        if let Some(label) = labels.text(&letter, style, colors.text, self.scale) {
            self.middle(&label, place, shown);
        }
    }

    /// Draw a notification in the panel, over `behind`.
    pub(super) fn line(
        &mut self,
        labels: &mut Labels,
        line: &Line,
        place: Rect,
        (color, shown): (Color, f64),
    ) {
        let colors = labels.colors;
        let mut path = PathBuilder::new();
        add_rounded(&mut path, place, [16.0; 4]);
        self.fill(path.finish(), ink(color, shown));
        let size = place.h - 28.0;
        let icon = Rect {
            x: place.x + 12.0,
            y: place.y + 14.0,
            w: size,
            h: size,
        };
        self.note_icon(labels, &line.note, icon, shown);
        let left = icon.right() + 12.0;
        let right = place.right() - 14.0;
        let (upper, lower) = (place.y + place.h * 0.32, place.y + place.h * 0.69);
        let mut end = right;
        if let Some(age) = labels.text(&line.age, SMALL, colors.text, self.scale) {
            end -= age.width;
            let at = (end + age.width / 2.0, upper);
            self.put(&age.picture, at, None, DIM * shown);
            end -= 10.0;
        }
        let note = &line.note;
        let has_title = !note.title.is_empty();
        let title = if has_title { &note.title } else { &note.app };
        let body = if note.body.is_empty() {
            &note.app
        } else {
            &note.body
        };
        for (text, style, y, end, alpha) in [
            (title, (14, 600), upper, end, 1.0),
            (body, (13, 450), lower, right, DIM),
        ] {
            let room = (end - left, self.scale);
            if let Some((_, label)) = labels.text_within(text, style, colors.text, room) {
                let at = (left + label.width / 2.0, y);
                self.put(&label.picture, at, None, alpha * shown);
            }
        }
    }
}
