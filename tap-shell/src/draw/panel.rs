//! Draws the control panel and power page.

use std::rc::Rc;

use tapdraw::tiny_skia::IntRect;

use super::{
    behind, mix, Canvas, Labels, Shape, Style, BETWEEN, FAINT, HIGHLIGHT, KEYBOARD, NORMAL,
};
use crate::{
    backend::ShowKeys,
    config::Color,
    map::Rect,
    panel::{Deed, Line, Places, Plan, Thing, SYMBOL_PART},
    profiles::Profile,
    sound::{Device, Kind},
};

const SUN: &str =
    "M12 8a4 4 0 100 8 4 4 0 000-8M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1 1M18 18l1 1M19 \
     5l-1 1M6 18l-1 1";
const SPEAKER: &str = "M4 9v6h4l5 4V5L8 9zM17 9a4 4 0 010 6";
const SPEAKER_OFF: &str = "M4 9v6h4l5 4V5L8 9zM17 9.5l4.5 5M21.5 9.5l-4.5 5";
const MICROPHONE: &str =
    "M12 3a3 3 0 00-3 3v5a3 3 0 006 0V6a3 3 0 00-3-3M5.5 11a6.5 6.5 0 0013 0M12 17.5V21M8.5 21h7";
const MICROPHONE_OFF: &str =
    "M12 3a3 3 0 00-3 3v5a3 3 0 006 0V6a3 3 0 00-3-3M5.5 11a6.5 6.5 0 0013 0M12 17.5V21M8.5 21h7\
     M4 4l16 16";
const DOWN: &str = "M6 9l6 6 6-6";
const UP: &str = "M6 15l6-6 6 6";
const CHECK: &str = "M5 12.5l4.5 4.5L19 7.5";
const WIFI: &str = "M3 9a13 13 0 0118 0M6 13a8.5 8.5 0 0112 0M9.5 16.5a4 4 0 015 0M12 20h.01";
const BLUETOOTH: &str = "M7 7l10 10-5 4V3l5 4L7 17";
const TURN: &str = "M4 12a8 8 0 0114-5l2 2M20 4v5h-5M20 12a8 8 0 01-14 5l-2-2M4 20v-5h5";
const LEAF: &str = "M5 19c0-9 5-14 15-14 0 10-5 14-12 14-1 0-2 0-3-1M4 21c2-5 5-8 10-10";
const GAUGE: &str = "M5 18a9 9 0 1114 0M12 14l4-5";
const BELL: &str = "M6 16V11a6 6 0 0112 0v5l2 2H4zM10 21h4M4 4l16 16";
const LOCK: &str = "M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 017 0v3";
const MOON: &str = "M20 14A8.5 8.5 0 0110 4a8.5 8.5 0 1010 10z";
const LEAVE: &str = "M10 4H5v16h5M9 12h11M16 8l4 4-4 4";
const AGAIN: &str = "M20 12a8 8 0 11-2.4-5.7L20 8.5M20 4v4.5h-4.5";
const POWER: &str = "M12 3v9M6.5 6.5a8 8 0 1011 0";

const TITLE: Style = (18, 600);
const SMALL: Style = (13, 500);
const DIM: f64 = 0.7;
const SYMBOL: f64 = 22.0;
const ON: f64 = 0.32;
/// Sets the button beside a slider apart from it.
const BESIDE: f64 = 0.14;
/// The corners of a slider, for each pixel of its height.
const ROUND: f64 = 0.375;

fn deed_label(deed: Deed) -> (&'static str, &'static str) {
    match deed {
        Deed::Lock => ("Lock", LOCK),
        Deed::Sleep => ("Sleep", MOON),
        Deed::LogOut => ("Log out", LEAVE),
        Deed::Reboot => ("Reboot", AGAIN),
        Deed::PowerOff => ("Power off", POWER),
    }
}

fn middle(place: Rect) -> (f64, f64) {
    (place.x + place.w / 2.0, place.y + place.h / 2.0)
}

impl Canvas {
    /// Draw the panel, which has the whole canvas.
    pub fn panel(&mut self, labels: &mut Labels, plan: &Plan, places: &Places) {
        let colors = labels.colors;
        let sizes = plan.sizes();
        let whole = Shape {
            place: Rect {
                w: plan.width(),
                h: places.height,
                ..Rect::default()
            },
            corners: [sizes.corner; 4],
        };
        let behind = behind(labels);
        let list = Shape {
            place: places.list,
            corners: [0.0; 4],
        };
        let is_home = places.title.w == 0.0;
        let mut hole = None;
        let notes = plan.status.notes.as_ref().filter(|_| is_home);
        if let Some(lines) = notes.filter(|lines| !lines.is_empty()) {
            self.fill_shape(list, None, behind, 1.0);
            self.list(labels, plan, places, lines, behind);
            hole = Some(list);
        }
        // Covers anything that scrolled past the edges of the list.
        self.fill_shape(whole, hole, behind, 1.0);

        if !is_home {
            self.power_page(labels, plan, places, behind);
        } else {
            self.header(labels, plan, places.header);
        }
        if let (Some(place), Some(notes)) = (places.notes, &plan.status.notes) {
            let at = (place.x + 4.0, place.y + place.h / 2.0);
            let text = if notes.is_empty() {
                "No notifications"
            } else {
                "Notifications"
            };
            self.write(labels, (text, SMALL), at, DIM);
        }
        let lit = plan.lit();
        for (thing, place) in &places.things {
            let is_lit = lit == Some(*thing);
            match thing {
                Thing::Brightness => {
                    let level = plan.status.levels.brightness.unwrap_or_default();
                    self.slider(labels, *place, level, SUN, [ROUND * place.h; 2]);
                }
                Thing::Volume(kind) => self.volume(labels, plan, *kind, *place),
                Thing::Devices(kind) => {
                    let is_open = plan.listed == Some(*kind);
                    let part = if is_open { ON } else { BESIDE };
                    let light = if is_lit { HIGHLIGHT } else { 0.0 };
                    let color = mix(colors.piece, colors.active, part);
                    let corner = ROUND * place.h;
                    let corners = [0.0, corner, corner, 0.0];
                    self.block(*place, corners, mix(color, colors.text, light));
                    let symbol = if is_open { UP } else { DOWN };
                    self.sign(labels, symbol, middle(*place), 1.0);
                }
                Thing::Device(kind, index) => {
                    self.device(labels, plan, (*kind, *index), *place, is_lit);
                }
                Thing::PowerMenu => {
                    let light = if is_lit { HIGHLIGHT } else { 0.0 };
                    let color = mix(colors.piece, colors.text, light);
                    self.block(*place, [place.h / 2.0; 4], color);
                    let symbol = labels.symbol(POWER, SYMBOL * 0.9, colors.text, self.scale);
                    if let Some(symbol) = symbol {
                        self.put(&symbol, middle(*place), None, 1.0);
                    }
                }
                Thing::Rotation => {
                    let on = plan.status.rotation_locked;
                    self.switch(labels, *place, ("Rotation lock", TURN), Some(on), is_lit);
                }
                Thing::ShowKeys => {
                    let on = plan.status.show_keys != Some(ShowKeys::Never);
                    self.switch(
                        labels,
                        *place,
                        ("Auto keyboard", KEYBOARD),
                        Some(on),
                        is_lit,
                    );
                }
                Thing::Wifi => {
                    if let Some(wifi) = &plan.status.levels.wifi {
                        let is_lit = is_lit && wifi.flipped().is_some();
                        let on = Some(wifi.is_on());
                        self.switch(labels, *place, (wifi.title(), WIFI), on, is_lit);
                    }
                }
                Thing::Bluetooth => {
                    if let Some(bluetooth) = &plan.status.bluetooth {
                        let on = bluetooth.flipped().map(|turns_on| !turns_on);
                        let name = (bluetooth.title(), BLUETOOTH);
                        self.switch(labels, *place, name, on, is_lit);
                    }
                }
                Thing::Profile => {
                    let active = plan
                        .status
                        .levels
                        .profiles
                        .as_ref()
                        .and_then(|profiles| profiles.active);
                    let symbol = match active {
                        Some(Profile::PowerSaver) => LEAF,
                        Some(Profile::Performance) => tapui::labels::LIGHTNING,
                        _ => GAUGE,
                    };
                    let name = active.map_or("Power profile", Profile::title);
                    let on = active.is_some_and(|active| active != Profile::Balanced);
                    self.switch(labels, *place, (name, symbol), Some(on), is_lit);
                }
                Thing::Quiet => {
                    let on = plan.status.is_quiet;
                    self.switch(labels, *place, ("Do not disturb", BELL), Some(on), is_lit);
                }
                Thing::Clear => {
                    if is_lit {
                        let light = mix(behind, colors.text, 2.0 * HIGHLIGHT);
                        self.block(*place, [place.h / 2.0; 4], light);
                    }
                    let label = labels.text("Clear all", SMALL, colors.text, self.scale);
                    if let Some(label) = label {
                        self.put(&label.picture, middle(*place), None, 1.0);
                    }
                }
                Thing::Grip => {
                    let grip = Rect {
                        x: place.w / 2.0 - 18.0,
                        y: place.y + place.h / 2.0,
                        w: 36.0,
                        h: 4.0,
                    };
                    self.block(grip, [2.0; 4], mix(behind, colors.text, 0.4));
                }
                Thing::Mute(_) | Thing::Note(_) | Thing::Back | Thing::Deed(_) => {}
            }
        }
    }

    fn power_page(&mut self, labels: &mut Labels, plan: &Plan, places: &Places, behind: Color) {
        let colors = labels.colors;
        let lit = plan.lit();
        for (thing, place) in &places.things {
            let is_lit = lit == Some(*thing);
            match thing {
                Thing::Back => {
                    if is_lit {
                        let light = mix(behind, colors.text, 2.0 * HIGHLIGHT);
                        self.block(*place, [place.h / 2.0; 4], light);
                    }
                    self.sign(labels, tapui::labels::BACK, middle(*place), 1.0);
                }
                Thing::Deed(what) => self.deed(labels, plan, *what, *place, behind),
                _ => {}
            }
        }
        let title = (places.title.x, places.title.y + places.title.h / 2.0);
        self.write_within(labels, ("Power", TITLE), title, places.title.w, 1.0);
    }

    fn deed(&mut self, labels: &mut Labels, plan: &Plan, what: Deed, place: Rect, behind: Color) {
        let colors = labels.colors;
        let is_lit = plan.lit() == Some(Thing::Deed(what));
        let inner = Rect {
            y: place.y + 2.0,
            h: place.h - 4.0,
            ..place
        };
        let corner = inner.h * 0.35;
        let mut state = "";
        if what.takes_a_hold() {
            state = "Press and hold";
            self.block(inner, [corner; 4], mix(behind, colors.piece, 0.8));
            if let Some((_, part)) = plan.held_for.filter(|(held, _)| *held == what) {
                let filled = Rect {
                    w: (inner.w * part).max(2.0 * corner),
                    ..inner
                };
                self.block(filled, [corner; 4], mix(colors.piece, colors.active, ON));
            }
        } else if is_lit {
            self.block(inner, [corner; 4], mix(behind, colors.text, HIGHLIGHT));
        }
        let (name, symbol) = deed_label(what);
        let at = (place.x + 24.0, place.y + place.h / 2.0);
        self.sign(labels, symbol, at, 1.0);
        let left = place.x + 48.0;
        let room = place.w - 58.0;
        let mid = place.y + place.h / 2.0;
        if state.is_empty() {
            self.write_within(labels, (name, NORMAL), (left, mid), room, 1.0);
        } else {
            let apart = place.h * 0.17;
            self.write_within(labels, (name, NORMAL), (left, mid - apart), room, 1.0);
            if let Some((_, label)) =
                labels.text_within(state, SMALL, colors.text, (room, self.scale))
            {
                self.put(
                    &label.picture,
                    (left + label.width / 2.0, mid + apart),
                    None,
                    DIM,
                );
            }
        }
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

    fn header(&mut self, labels: &mut Labels, plan: &Plan, place: Rect) {
        let Some(now) = &plan.status.now else { return };
        let left = place.x + 4.0;
        let time = (plan.sizes().time, 500);
        let upper = place.y + f64::from(plan.sizes().time) * 0.5 - 2.0;
        self.write_steady(labels, (&now.time, time), (left, upper), 1.0);
        let lower = upper + f64::from(plan.sizes().time) * 0.5 + 13.0;
        let width = self.write(labels, (&now.date, SMALL), (left, lower), DIM);
        if let Some(battery) = now.battery {
            let charging = if battery.charging { ", charging" } else { "" };
            let text = format!("· Battery {}%{charging}", battery.percent);
            self.write(labels, (&text, SMALL), (left + width + 4.0, lower), DIM);
        }
    }

    /// `ends` are the corners at the start and at the end. Returns where the filled part ends.
    fn slider(
        &mut self,
        labels: &mut Labels,
        place: Rect,
        level: f64,
        symbol: &'static str,
        [start, end]: [f64; 2],
    ) -> f64 {
        let colors = labels.colors;
        self.block(place, [start, end, end, start], colors.piece);
        let least = SYMBOL_PART * place.h;
        let filled = Rect {
            w: (level * place.w).max(least),
            ..place
        };
        // It turns into the end of the slider on the last bit of the way.
        let (inner, left) = (place.h / 6.0, place.w - filled.w);
        let end = if end > inner {
            end.min(inner + (end - left).max(0.0))
        } else {
            inner.min(end + left)
        };
        self.block(filled, [start, end, end, start], colors.active);
        let at = (place.x + least / 2.0, place.y + place.h / 2.0);
        if let Some(symbol) = labels.symbol(symbol, SYMBOL, colors.active_text, self.scale) {
            self.put(&symbol, at, None, 1.0);
        }
        filled.right()
    }

    /// A slider with the name of the device on it.
    fn volume(&mut self, labels: &mut Labels, plan: &Plan, kind: Kind, place: Rect) {
        let devices = plan.status.sound.of(kind);
        let Some(device) = devices.active() else {
            return;
        };
        let symbol = match (kind, device.is_muted) {
            (Kind::Output, false) => SPEAKER,
            (Kind::Output, true) => SPEAKER_OFF,
            (Kind::Input, false) => MICROPHONE,
            (Kind::Input, true) => MICROPHONE_OFF,
        };
        let has_button = devices.choices().nth(1).is_some();
        let corner = ROUND * place.h;
        let ends = [corner, if has_button { 0.0 } else { corner }];
        let edge = self.slider(labels, place, device.level(), symbol, ends);
        let left = place.x + SYMBOL_PART * place.h + BETWEEN;
        let room = place.right() - left - corner;
        self.write_across(labels, &device.title, (left, middle(place).1), room, edge);
    }

    /// Text that has another color up to `edge`, where the filled part of a slider ends.
    fn write_across(
        &mut self,
        labels: &mut Labels,
        text: &str,
        (x, y): (f64, f64),
        room: f64,
        edge: f64,
    ) {
        let scale = f64::from(self.scale);
        let start = (x * scale).round();
        let colors = labels.colors;
        for (color, is_filled) in [(colors.active_text, true), (colors.text, false)] {
            let label = labels.text_within(text, NORMAL, color, (room, self.scale));
            let Some((_, label)) = label else { return };
            let (width, height) = (label.picture.width(), label.picture.height());
            let split = (edge * scale - start).round().clamp(0.0, f64::from(width)) as u32;
            let (from, to) = if is_filled {
                (0, split)
            } else {
                (split, width)
            };
            let part = IntRect::from_xywh(from as i32, 0, to - from, height)
                .and_then(|part| label.picture.clone_rect(part));
            if let Some(part) = part {
                let middle = (start + f64::from(from + to) / 2.0) / scale;
                self.put(&Rc::new(part), (middle, y), None, 1.0);
            }
        }
    }

    /// A row in the list of devices.
    fn device(
        &mut self,
        labels: &mut Labels,
        plan: &Plan,
        (kind, index): (Kind, u32),
        place: Rect,
        lit: bool,
    ) {
        const INSET: f64 = 4.0;
        let colors = labels.colors;
        let devices = plan.status.sound.of(kind);
        let Some(device) = devices.choices().find(|device| device.index == index) else {
            return;
        };
        let corner = ROUND * place.h;
        let is = |device: Option<&Device>| device.is_some_and(|device| device.index == index);
        let top = if is(devices.choices().next()) {
            corner
        } else {
            0.0
        };
        let bottom = if is(devices.choices().last()) {
            corner
        } else {
            0.0
        };
        self.block(place, [top, top, bottom, bottom], colors.piece);
        let is_active = device.name == devices.active;
        if is_active || lit {
            let inner = Rect {
                x: place.x + INSET,
                y: place.y + INSET,
                w: place.w - 2.0 * INSET,
                h: place.h - 2.0 * INSET,
            };
            let color = mix(
                colors.piece,
                colors.active,
                if is_active { ON } else { 0.0 },
            );
            let color = mix(color, colors.text, if lit { HIGHLIGHT } else { 0.0 });
            self.block(inner, [corner - INSET; 4], color);
        }
        let y = middle(place).1;
        let end = place.right() - corner - SYMBOL;
        if is_active {
            self.sign(labels, CHECK, (end + SYMBOL / 2.0, y), 1.0);
        }
        let left = place.x + corner + INSET;
        self.write_within(
            labels,
            (&device.title, NORMAL),
            (left, y),
            end - left - BETWEEN,
            1.0,
        );
    }

    /// `on` is `None` if it is disabled.
    fn switch(
        &mut self,
        labels: &mut Labels,
        place: Rect,
        (name, symbol): (&str, &'static str),
        on: Option<bool>,
        lit: bool,
    ) {
        let colors = labels.colors;
        let shown = if on.is_some() { 1.0 } else { FAINT };
        let lit = lit && on.is_some();
        let on = on == Some(true);
        let on_part = if on { ON } else { 0.0 };
        let mut color = mix(colors.piece, colors.active, on_part);
        if lit {
            color = mix(color, colors.text, HIGHLIGHT);
        }
        let corner = place.h * if on { 0.5 } else { 0.3 };
        self.block(place, [corner; 4], color);
        let at = (
            place.x + place.h * 0.32 + SYMBOL / 2.0,
            place.y + place.h / 2.0,
        );
        self.sign(labels, symbol, at, shown);
        let left = at.0 + SYMBOL / 2.0 + BETWEEN + 2.0;
        self.write_within(
            labels,
            (name, NORMAL),
            (left, at.1),
            place.right() - left - 6.0,
            shown,
        );
    }

    fn sign(&mut self, labels: &mut Labels, symbol: &'static str, at: (f64, f64), shown: f64) {
        let color = labels.colors.text;
        if let Some(symbol) = labels.symbol(symbol, SYMBOL, color, self.scale) {
            self.put(&symbol, at, None, shown);
        }
    }

    fn write_within(
        &mut self,
        labels: &mut Labels,
        (text, style): (&str, Style),
        (x, y): (f64, f64),
        room: f64,
        shown: f64,
    ) {
        let color = labels.colors.text;
        if let Some((_, label)) = labels.text_within(text, style, color, (room, self.scale)) {
            self.put(&label.picture, (x + label.width / 2.0, y), None, shown);
        }
    }
}
