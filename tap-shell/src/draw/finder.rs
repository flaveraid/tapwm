//! Draws the list of apps and windows with its search field directly onto the canvas.

use std::time::{Duration, Instant};

use tapdraw::tiny_skia::PathBuilder;

use super::{add_rounded, behind, ink, mix, Canvas, Labels, Style, BETWEEN, HIGHLIGHT};
use crate::{
    config::Color,
    finder::{Finder, Found, Places, Thing},
    map::Rect,
};

const NAME: Style = (15, 500);
const TYPED: Style = (18, 500);
const CARD_CORNER: f64 = 30.0;
/// How much of the color of the active window the first match has.
const CHOSEN: f64 = 0.32;
/// Icons take a while to read, so the rest of them comes with the next frames.
pub const PATIENCE: Duration = Duration::from_millis(5);
/// For a window among the apps.
const FRAME: &str = "M4 6h16v12H4zM4 10h16";
const CROSS: &str = "M7 7l10 10M17 7L7 17";

impl Canvas {
    /// Draw the finder and its scrolled results directly on the canvas.
    /// Returns whether all visible icons finished painting within `PATIENCE`.
    pub fn finder(&mut self, labels: &mut Labels, finder: &Finder, places: &Places) -> bool {
        let colors = labels.colors;
        let card = finder.is_over.then(|| behind(labels));
        if let Some(color) = card {
            self.block(places.list, [0.0; 4], color);
        }
        let list = places.list;
        let mut patience = Some(PATIENCE);
        self.with_vertical_clip(list, |canvas| {
            for (found, place) in &places.found {
                if place.y + place.h <= list.y || place.y >= list.y + list.h {
                    continue;
                }
                let color = if finder.is_lit(*found) {
                    mix(colors.piece, colors.active, CHOSEN)
                } else {
                    colors.piece
                };
                canvas.block(*place, [place.h * 0.28; 4], color);
                canvas.found(labels, finder, *found, *place, &mut patience);
            }
        });
        if let Some(color) = card {
            let mut path = PathBuilder::new();
            add_rounded(&mut path, places.card, [CARD_CORNER; 4]);
            add_rounded(&mut path, places.list, [0.0; 4]);
            self.fill(path.finish(), ink(color, 1.0));
        }
        if let (Some(place), Some(now)) = (places.clock, &finder.now) {
            let size = 60;
            let width = |labels: &mut Labels, text: &str, style| {
                let label = labels.text(text, style, colors.text, self.scale);
                label.map_or(0.0, |label| label.width)
            };
            let (_, time) = labels.steady(&now.time, (size, 500), self.scale);
            let date = width(labels, &now.date, (17, 500));
            // On something of its own, because the background can have any color.
            let block = Rect {
                w: (time + date + 58.0).min(place.w),
                h: place.h - 16.0,
                ..place
            };
            self.block(block, [28.0; 4], colors.piece);
            let middle = block.y + block.h / 2.0;
            self.write_steady(
                labels,
                (&now.time, (size, 500)),
                (place.x + 22.0, middle),
                1.0,
            );
            let lower = middle + f64::from(size) * 0.35 - 6.0;
            let left = place.x + 22.0 + time + 14.0;
            self.write(labels, (&now.date, (17, 500)), (left, lower), 0.8);
        }
        self.field(labels, finder, places);
        patience.is_some()
    }

    /// The icon and the name of an app, or the title of a window. `patience` is how long to
    /// wait for icons that are new, and `None` once there was one too many.
    fn found(
        &mut self,
        labels: &mut Labels,
        finder: &Finder,
        found: Found,
        place: Rect,
        patience: &mut Option<Duration>,
    ) {
        let (app_id, name) = match found {
            Found::App(app) => (&finder.apps[app].id, &finder.apps[app].name),
            Found::Window(window) => {
                let window = &finder.windows()[window];
                (&window.app_id, &window.title)
            }
        };
        let size = finder.sizes().icon;
        let middle = place.y + place.h / 2.0;
        let x = place.x + (place.h - size) / 2.0;
        let at = (x + size / 2.0, middle);
        self.listed(labels, (app_id, size), (at, size), patience);
        let left = x + size + BETWEEN + 3.0;
        let mut room = place.right() - left - 10.0;
        if let Found::Window(_) = found {
            // It is there already, so that is not about starting the app.
            room -= 22.0;
            let color = labels.colors.text;
            let symbol = labels.symbol(FRAME, 16.0, color, self.scale);
            if let Some(symbol) = symbol {
                self.put(&symbol, (place.right() - 20.0, middle), None, 0.7);
            }
        }
        let name = tapdraw::tidy(name);
        let color = labels.colors.text;
        let text = labels.text_within(&name, NAME, color, (room, self.scale));
        if let Some((_, label)) = text {
            let at = (left + label.width / 2.0, middle);
            self.put(&label.picture, at, None, 1.0);
        }
    }

    /// The icon of an app, painted in one size and shown in another.
    pub(super) fn listed(
        &mut self,
        labels: &mut Labels,
        (app_id, painted): (&str, f64),
        (at, size): ((f64, f64), f64),
        patience: &mut Option<Duration>,
    ) {
        let sizes = (painted, size);
        // Icons that are there already do not count, or a slow computer would never finish.
        if let Some(icon) = labels.scaled_icon(app_id, sizes, self.scale, false) {
            if let Some(icon) = icon {
                self.put(&icon, at, None, 1.0);
            }
            return;
        }
        if labels.has_worker() {
            labels.request_listed_icon(app_id, painted, self.scale);
            return;
        }
        let Some(left) = patience.filter(|patience| !patience.is_zero()) else {
            *patience = None;
            return;
        };
        let started = Instant::now();
        if let Some(icon) = labels
            .scaled_icon(app_id, sizes, self.scale, true)
            .flatten()
        {
            self.put(&icon, at, None, 1.0);
        }
        // There is at least one more each time, however long it takes.
        *patience = Some(left.saturating_sub(started.elapsed()));
    }

    /// Where the next letter goes.
    fn caret(&mut self, color: Color, (x, middle): (f64, f64)) {
        let caret = Rect {
            x,
            y: middle - 12.0,
            w: 2.0,
            h: 24.0,
        };
        self.block(caret, [1.0; 4], color);
    }

    fn field(&mut self, labels: &mut Labels, finder: &Finder, places: &Places) {
        let (colors, place) = (labels.colors, places.field);
        let color = if finder.is_field_lit() {
            mix(colors.piece, colors.text, HIGHLIGHT)
        } else {
            colors.piece
        };
        self.block(place, [place.h / 2.0; 4], color);
        if finder.is_active() {
            let line = 2.0;
            let inside = Rect {
                x: place.x + line / 2.0,
                y: place.y + line / 2.0,
                w: place.w - line,
                h: place.h - line,
            };
            let mut ring = PathBuilder::new();
            add_rounded(&mut ring, inside, [inside.h / 2.0; 4]);
            self.stroke(ring.finish(), line, ink(colors.active, 1.0));
        }
        self.magnifier((place.x + 28.0, place.y + place.h / 2.0), 1.0, colors.text);
        let (left, middle) = (place.x + 52.0, place.y + place.h / 2.0);
        if finder.can_clear() {
            let at = (places.clear.x + places.clear.w / 2.0, middle);
            if finder.pointed == Some(Thing::Clear) {
                let mut round = PathBuilder::new();
                round.push_circle(at.0 as f32, at.1 as f32, 17.0);
                let light = mix(colors.piece, colors.text, HIGHLIGHT);
                self.fill(round.finish(), ink(light, 1.0));
            }
            if let Some(cross) = labels.symbol(CROSS, 20.0, colors.text, self.scale) {
                self.put(&cross, at, None, 1.0);
            }
        }
        if finder.text.is_empty() && finder.draft.is_empty() {
            let hint = if finder.is_over {
                "Search windows and apps"
            } else {
                "Search apps"
            };
            let mut at = left;
            if finder.has_caret() {
                self.caret(colors.active, (left, middle));
                at += 8.0;
            }
            self.write(labels, (hint, TYPED), (at, middle), 0.7);
            return;
        }
        let room = (places.clear.x - left - 60.0, self.scale);
        let mut x = left;
        for (text, shown) in [(&finder.text, 1.0), (&finder.draft, 0.7)] {
            // A space at the end has a width, too, but nothing to paint.
            let spaces = text.len() - text.trim_end().len();
            if let Some((_, label)) = labels.text_within(text.trim_end(), TYPED, colors.text, room)
            {
                self.put(&label.picture, (x + label.width / 2.0, middle), None, shown);
                x += label.width;
            }
            x += spaces as f64 * 5.0;
        }
        self.caret(colors.active, (x + 2.0, middle));
    }
}
