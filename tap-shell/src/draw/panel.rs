//! Draws the control panel.

use tapdraw::tiny_skia::PathBuilder;

use super::{add_rounded, ink, mix, Canvas, Labels, Rows, Style, BETWEEN, HIGHLIGHT, NORMAL};
use crate::{
    config::Color,
    map::Rect,
    panel::{Line, Places, Plan, Thing},
    tray::Status,
};

const SUN: &str =
    "M12 8a4 4 0 100 8 4 4 0 000-8M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1 1M18 18l1 1M19 \
     5l-1 1M6 18l-1 1";
const SPEAKER: &str = "M4 9v6h4l5 4V5L8 9zM17 9a4 4 0 010 6";
const WIFI: &str = "M3 9a13 13 0 0118 0M6 13a8.5 8.5 0 0112 0M9.5 16.5a4 4 0 015 0M12 20h.01";
const BLUETOOTH: &str = "M7 7l10 10-5 4V3l5 4L7 17";
const TURN: &str = "M4 12a8 8 0 0114-5l2 2M20 4v5h-5M20 12a8 8 0 01-14 5l-2-2M4 20v-5h5";

const BELL: &str = "M6 16V11a6 6 0 0112 0v5l2 2H4zM10 21h4M4 4l16 16";

const SMALL: Style = (13, 500);
/// How much less secondary text stands out.
const DIM: f64 = 0.7;
/// A slider is filled at least this far, in its own heights, so that its symbol is on it.
const LEAST: f64 = 1.16;
const SYMBOL: f64 = 22.0;
/// How strongly a switch that is on has the color of the active window.
const ON: f64 = 0.32;

impl Canvas {
    /// Draw the panel, which has the whole canvas.
    pub fn panel(&mut self, labels: &mut Labels, plan: &Plan, places: &Places) -> Rows {
        let all = Rows {
            start: 0,
            end: self.pixels.height(),
        };
        self.clear(all);
        let colors = labels.colors;
        let sizes = plan.sizes();
        let whole = Rect {
            w: plan.width(),
            h: places.height,
            ..Rect::default()
        };
        let behind = behind(labels);
        let mut path = PathBuilder::new();
        add_rounded(&mut path, whole, [sizes.corner; 4]);
        if let Some(lines) = plan.status.notes.as_ref().filter(|lines| !lines.is_empty()) {
            self.block(places.list, [0.0; 4], behind);
            self.list(labels, plan, places, lines, behind);
            // A hole for the list, so that what sticks out of it does not show.
            add_rounded(&mut path, places.list, [0.0; 4]);
        }
        self.fill(path.finish(), ink(behind, 1.0));
        self.header(labels, plan, places.header);
        if let Some(place) = places.running {
            let at = (place.x + 4.0, place.y + place.h / 2.0);
            self.write(labels, ("Running in the background", SMALL), at, DIM);
        }
        if let (Some(place), Some(notes)) = (places.notes, &plan.status.notes) {
            let at = (place.x + 4.0, place.y + place.h / 2.0);
            let text = if notes.is_empty() {
                "Nothing waiting for you"
            } else {
                "Notifications"
            };
            self.write(labels, (text, SMALL), at, DIM);
        }
        let lit = plan.lit();
        let levels = &plan.status.levels;
        for (thing, place) in &places.things {
            let is_lit = lit == Some(*thing);
            match thing {
                Thing::Brightness => self.slider(labels, *place, levels.brightness, SUN),
                Thing::Volume => self.slider(labels, *place, levels.volume, SPEAKER),
                Thing::Wifi => {
                    let on = levels.wifi == Some(true);
                    self.switch(labels, *place, ("Wi-Fi", WIFI), on, is_lit);
                }
                Thing::Bluetooth => {
                    let on = levels.bluetooth == Some(true);
                    self.switch(labels, *place, ("Bluetooth", BLUETOOTH), on, is_lit);
                }
                Thing::Rotation => {
                    let on = plan.status.rotation_locked;
                    self.switch(labels, *place, ("Rotation lock", TURN), on, is_lit);
                }
                Thing::App(index) => {
                    let item = &plan.status.running[*index];
                    let light = if is_lit { HIGHLIGHT } else { 0.0 };
                    let color = mix(colors.piece, colors.text, light);
                    self.block(*place, [place.h * 0.32; 4], color);
                    let middle = (place.x + place.w / 2.0, place.y + place.h / 2.0);
                    let size = (place.h / 2.0).round();
                    if let Some(icon) = labels.tray_icon(item, size, self.scale) {
                        self.put(&icon, middle, Some(size), 1.0);
                    } else {
                        let letter = item.title.trim().chars().next().unwrap_or('?');
                        let letter = letter.to_uppercase().to_string();
                        let style = ((size * 0.8) as u32, 600);
                        if let Some(label) = labels.text(&letter, style, colors.text, self.scale) {
                            self.put(&label.picture, middle, None, 1.0);
                        }
                    }
                    if item.status == Status::NeedsAttention {
                        let mut dot = PathBuilder::new();
                        let (x, y) = (place.right() - 10.0, place.y + 10.0);
                        dot.push_circle(x as f32, y as f32, 4.0);
                        self.fill(dot.finish(), ink(colors.active, 1.0));
                    }
                }
                Thing::Quiet => {
                    let on = plan.status.is_quiet;
                    self.switch(labels, *place, ("Do not disturb", BELL), on, is_lit);
                }
                Thing::Clear => {
                    let light = if is_lit { 2.0 * HIGHLIGHT } else { 0.0 };
                    self.block(*place, [place.h / 2.0; 4], mix(behind, colors.text, light));
                    let label = labels.text("Clear all", SMALL, colors.text, self.scale);
                    if let Some(label) = label {
                        let at = (place.x + place.w / 2.0, place.y + place.h / 2.0);
                        self.put(&label.picture, at, None, 1.0);
                    }
                }
                Thing::Note(_) => {}
                Thing::Grip => {
                    let grip = Rect {
                        x: place.w / 2.0 - 18.0,
                        y: place.y + place.h / 2.0,
                        w: 36.0,
                        h: 4.0,
                    };
                    self.block(grip, [2.0; 4], mix(behind, colors.text, 0.4));
                }
            }
        }
        all
    }

    fn list(
        &mut self,
        labels: &mut Labels,
        plan: &Plan,
        places: &Places,
        lines: &[Line],
        behind: Color,
    ) {
        let colors = labels.colors;
        for (thing, place) in &places.things {
            let Thing::Note(id) = thing else { continue };
            let Some(line) = lines.iter().find(|line| line.note.id == *id) else {
                continue;
            };
            let aside = plan.aside.filter(|(known, _)| known == id);
            let way = aside.map_or(0.0, |(_, way)| way);
            let place = Rect {
                x: place.x + way,
                ..*place
            };
            let light = if plan.lit() == Some(*thing) {
                HIGHLIGHT
            } else {
                0.0
            };
            let shown = 1.0 - (way.abs() / place.w).min(1.0);
            let color = mix(colors.piece, colors.text, light);
            self.line(labels, line, place, (mix(behind, color, 0.8), shown));
        }
    }

    pub(super) fn block(&mut self, place: Rect, corners: [f64; 4], color: Color) {
        let mut path = PathBuilder::new();
        add_rounded(&mut path, place, corners);
        self.fill(path.finish(), ink(color, 1.0));
    }

    fn header(&mut self, labels: &mut Labels, plan: &Plan, place: Rect) {
        let Some(now) = &plan.status.now else { return };
        let left = place.x + 4.0;
        let time = (plan.sizes().time, 500);
        let middle = place.y + place.h / 2.0 - 4.0;
        let width = self.write(labels, (&now.time, time), (left, middle), 1.0);
        // On the same line.
        let lower = middle + f64::from(plan.sizes().time) * 0.35 - 5.0;
        let date = (left + width + 12.0, lower);
        self.write(labels, (&now.date, (15, 500)), date, DIM);
        self.battery(labels, (place.right() - 4.0, lower), now, 1.0);
    }

    fn slider(
        &mut self,
        labels: &mut Labels,
        place: Rect,
        level: Option<f64>,
        symbol: &'static str,
    ) {
        let colors = labels.colors;
        let corner = place.h * 0.375;
        self.block(place, [corner; 4], colors.piece);
        let least = LEAST * place.h;
        let filled = Rect {
            w: (level.unwrap_or_default() * place.w).max(least),
            ..place
        };
        // It gets round there where it reaches the end.
        let end = corner.min(place.h / 6.0 + (filled.w - place.w + corner).max(0.0));
        self.block(filled, [corner, end, end, corner], colors.active);
        let at = (place.x + least / 2.0, place.y + place.h / 2.0);
        if let Some(symbol) = labels.symbol(symbol, SYMBOL, colors.active_text, self.scale) {
            self.put(&symbol, at, None, 1.0);
        }
    }

    fn switch(
        &mut self,
        labels: &mut Labels,
        place: Rect,
        (name, symbol): (&str, &'static str),
        on: bool,
        lit: bool,
    ) {
        let colors = labels.colors;
        let on = if on { ON } else { 0.0 };
        let mut color = mix(colors.piece, colors.active, on);
        if lit {
            color = mix(color, colors.text, HIGHLIGHT);
        }
        // Rounder while it is on.
        let corner = if on > 0.0 { 0.5 } else { 0.3 };
        self.block(place, [corner * place.h; 4], color);
        let middle = place.y + place.h / 2.0;
        let x = place.x + place.h * 0.32 + SYMBOL / 2.0;
        if let Some(symbol) = labels.symbol(symbol, SYMBOL, colors.text, self.scale) {
            self.put(&symbol, (x, middle), None, 1.0);
        }
        let left = x + SYMBOL / 2.0 + BETWEEN + 2.0;
        self.write(labels, (name, NORMAL), (left, middle), 1.0);
    }
}

/// The color of the panel itself, which is further away from the text than that of the pieces.
pub(super) fn behind(labels: &Labels) -> Color {
    let colors = labels.colors;
    let sum = |color: Color| color.iter().map(|part| u32::from(*part)).sum::<u32>();
    let away = if sum(colors.text) > sum(colors.piece) {
        [0; 3]
    } else {
        [255; 3]
    };
    mix(colors.piece, away, 0.35)
}
