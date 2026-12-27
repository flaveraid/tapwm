//! Draws the control panel.

use tapdraw::tiny_skia::PathBuilder;

use super::{
    add_rounded, ink, mix,
    radios::{speaker_symbol, BARS, KEYBOARD, MISSING, MONITOR, MONITORS, POWER, TABLET},
    Canvas, Labels, Style, BETWEEN, HIGHLIGHT, INNER_CORNER, NORMAL,
};
use crate::{
    config::Color,
    map::Rect,
    panel::{Line, Pick, Places, Plan, Thing},
    profiles::Profile,
    protocol::tapwm_bar_v1::ShowKeys,
    radios::Link,
    tray::Status,
};

const SUN: &str =
    "M12 8a4 4 0 100 8 4 4 0 000-8M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1 1M18 18l1 1M19 \
     5l-1 1M6 18l-1 1";
pub(super) const SPEAKER: &str = "M4 9v6h4l5 4V5L8 9zM17 9a4 4 0 010 6";
pub(super) const MICROPHONE: &str =
    "M12 3a3 3 0 00-3 3v5a3 3 0 006 0V6a3 3 0 00-3-3M5.5 11a6.5 6.5 0 0013 0M12 17.5V21M8.5 21h7";
pub(super) const WIFI: &str =
    "M3 9a13 13 0 0118 0M6 13a8.5 8.5 0 0112 0M9.5 16.5a4 4 0 015 0M12 20h.01";
pub(super) const BLUETOOTH: &str = "M7 7l10 10-5 4V3l5 4L7 17";
const TURN: &str = "M4 12a8 8 0 0114-5l2 2M20 4v5h-5M20 12a8 8 0 01-14 5l-2-2M4 20v-5h5";
pub(super) const ONWARD: &str = "M9 5l7 7-7 7";
const GEAR: &str =
    "M12 9a3 3 0 100 6 3 3 0 000-6M10.5 3h3l.5 2.6 2 1.2 2.5-.9 1.5 2.6-2 1.7v2.4l2 1.7-1.5 2.6\
     -2.5-.9-2 1.2-.5 2.6h-3l-.5-2.6-2-1.2-2.5.9L4 14.3l2-1.7v-2.4L4 8.5l1.5-2.6 2.5.9 2-1.2z";
const PLANE: &str =
    "M12 2.5c1 0 1.5 1 1.5 2.5v4.5l7.5 4.5v2l-7.5-2.3V18l2.5 2v1.5L12 20.5 8 21.5V20\
     l2.5-2v-4.3L3 16v-2l7.5-4.5V5c0-1.5.5-2.5 1.5-2.5z";
const LEAF: &str = "M5 19c0-9 5-14 15-14 0 10-5 14-12 14-1 0-2 0-3-1M4 21c2-5 5-8 10-10";
const GAUGE: &str = "M5 18a9 9 0 1114 0M12 14l4-5";
const BOLT: &str = "M13 3L5 14h6l-1 7 9-11h-7z";
const BELL: &str = "M6 16V11a6 6 0 0112 0v5l2 2H4zM10 21h4M4 4l16 16";

pub(super) const SMALL: Style = (13, 500);
/// How much less secondary text stands out.
pub(super) const DIM: f64 = 0.7;
/// A slider is filled at least this far, in its own heights, so that its symbol is on it.
const LEAST: f64 = 1.16;
pub(super) const SYMBOL: f64 = 22.0;
/// How strongly a switch that is on has the color of the active window.
pub(super) const ON: f64 = 0.32;

/// Whether each end of a switch is one, or goes on in another part of it.
type Ends = [bool; 2];
const WHOLE: Ends = [true, true];
const SPLIT_START: Ends = [true, false];
const SPLIT_END: Ends = [false, true];

impl Canvas {
    /// Draw the panel, which has the whole canvas.
    pub fn panel(&mut self, labels: &mut Labels, plan: &Plan, places: &Places) {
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
        let is_home = places.title.w == 0.0;
        let notes = plan.status.notes.as_ref().filter(|_| is_home);
        if let Some(lines) = notes.filter(|lines| !lines.is_empty()) {
            self.block(places.list, [0.0; 4], behind);
            self.list(labels, plan, places, lines, behind);
            // A hole for the list, so that what sticks out of it does not show.
            add_rounded(&mut path, places.list, [0.0; 4]);
        } else if places.list.h > 0.0 {
            self.block(places.list, [0.0; 4], behind);
            self.radio_list(labels, plan, places, behind);
            add_rounded(&mut path, places.list, [0.0; 4]);
        }
        self.fill(path.finish(), ink(behind, 1.0));
        if !is_home {
            self.radio_page(labels, plan, places, behind);
        } else {
            self.header(labels, plan, places.header);
        }
        if let Some(place) = places.running {
            let at = (place.x + 4.0, place.y + place.h / 2.0);
            self.write(labels, ("Running in the background", SMALL), at, DIM);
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
        let around = &plan.status.around;
        let has = |thing| places.things.iter().any(|(known, _)| *known == thing);
        for (thing, place) in &places.things {
            let is_lit = lit == Some(*thing);
            match thing {
                Thing::Brightness => {
                    let whole = !has(Thing::BrightnessMore);
                    self.slider(labels, (*place, whole), plan.brightness(), SUN);
                }
                Thing::Volume => {
                    let whole = !has(Thing::VolumeMore);
                    self.slider(labels, (*place, whole), plan.status.levels.volume, SPEAKER);
                }
                Thing::Input => {
                    let whole = !has(Thing::InputMore);
                    self.slider(
                        labels,
                        (*place, whole),
                        plan.status.levels.input,
                        MICROPHONE,
                    );
                }
                Thing::InputMore => self.slider_end(labels, *place, MICROPHONE, is_lit),
                Thing::BrightnessMore => {
                    let symbol = match plan.pick() {
                        Some(Pick::Monitor(_)) => MONITOR,
                        Some(Pick::All) => MONITORS,
                        _ => TABLET,
                    };
                    self.slider_end(labels, *place, symbol, is_lit);
                }
                Thing::VolumeMore => {
                    let levels = &plan.status.levels;
                    let own = levels
                        .speakers
                        .iter()
                        .find(|it| Some(it.id) == levels.speaker);
                    let symbol = own.map_or(SPEAKER, |own| speaker_symbol(&own.name));
                    self.slider_end(labels, *place, symbol, is_lit);
                }
                Thing::Settings | Thing::PowerMenu => {
                    let light = if is_lit { HIGHLIGHT } else { 0.0 };
                    let color = mix(colors.piece, colors.text, light);
                    self.block(*place, [place.h / 2.0; 4], color);
                    let symbol = if *thing == Thing::Settings {
                        GEAR
                    } else {
                        POWER
                    };
                    let at = (place.x + place.w / 2.0, place.y + place.h / 2.0);
                    let symbol = labels.symbol(symbol, SYMBOL * 0.9, colors.text, self.scale);
                    if let Some(symbol) = symbol {
                        self.put(&symbol, at, None, 1.0);
                    }
                }
                Thing::Wifi => {
                    let on = around.wifi.on == Some(true);
                    let names = around.wifi.networks.iter();
                    let name = names.filter(|network| network.link == Link::On);
                    let name = name.map(|network| network.name.as_str()).next();
                    let what = (name.filter(|_| on).unwrap_or("Wi-Fi"), WIFI);
                    self.switch(labels, (*place, SPLIT_START), what, on, is_lit);
                }
                Thing::Bluetooth => {
                    let on = around.bluetooth.on == Some(true);
                    let names = around.bluetooth.devices.iter();
                    let name = names.filter(|device| device.link == Link::On);
                    let name = name.map(|device| device.name.as_str()).next();
                    let what = (name.filter(|_| on).unwrap_or("Bluetooth"), BLUETOOTH);
                    self.switch(labels, (*place, SPLIT_START), what, on, is_lit);
                }
                Thing::Mobile => {
                    let on = around.mobile.on == Some(true);
                    let sim = around.mobile.connected().filter(|_| on);
                    let name = sim.map_or("Mobile data", |sim| sim.name.as_str());
                    // All of them as well if the modem does not say how strong the signal is.
                    let signal = sim.and(around.mobile.signal).unwrap_or(3);
                    let what = (name, BARS[usize::from(signal.min(3))]);
                    self.switch(labels, (*place, SPLIT_START), what, on, is_lit);
                    self.sign(labels, BARS[3], switch_symbol(*place), MISSING);
                }
                Thing::Airplane => {
                    let on = plan.status.airplane.is_some();
                    let what = ("Airplane mode", PLANE);
                    self.switch(labels, (*place, WHOLE), what, on, is_lit);
                }
                Thing::WifiMore | Thing::BluetoothMore | Thing::MobileMore => {
                    let on = match thing {
                        Thing::WifiMore => around.wifi.on,
                        Thing::BluetoothMore => around.bluetooth.on,
                        _ => around.mobile.on,
                    };
                    let corners = (*place, SPLIT_END);
                    self.switch(labels, corners, ("", ONWARD), on == Some(true), is_lit);
                }
                Thing::Rotation => {
                    let on = plan.status.rotation_locked;
                    self.switch(labels, (*place, WHOLE), ("Rotation lock", TURN), on, is_lit);
                }
                Thing::ShowKeys => {
                    let on = plan.status.show_keys != Some(ShowKeys::Never);
                    let what = ("Auto keyboard", KEYBOARD);
                    self.switch(labels, (*place, WHOLE), what, on, is_lit);
                }
                Thing::Profile => {
                    let profiles = plan.status.levels.profiles.as_ref();
                    let active = profiles.and_then(|profiles| profiles.active);
                    let symbol = match active {
                        Some(Profile::PowerSaver) => LEAF,
                        Some(Profile::Performance) => BOLT,
                        _ => GAUGE,
                    };
                    let name = active.map_or("Power profile", Profile::title);
                    // As usual, or not.
                    let on = active.is_some_and(|active| active != Profile::Balanced);
                    self.switch(labels, (*place, WHOLE), (name, symbol), on, is_lit);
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
                    self.switch(
                        labels,
                        (*place, WHOLE),
                        ("Do not disturb", BELL),
                        on,
                        is_lit,
                    );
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
                Thing::Note(_)
                | Thing::Back
                | Thing::Power
                | Thing::Network(_)
                | Thing::NetworkMore(_)
                | Thing::Hidden
                | Thing::Check
                | Thing::Method
                | Thing::Certificate(_)
                | Thing::Device(_)
                | Thing::DeviceMore(_)
                | Thing::Monitor(_)
                | Thing::Speaker(_)
                | Thing::Microphone(_)
                | Thing::Sim(_)
                | Thing::Roaming
                | Thing::Deed(_)
                | Thing::Field(_)
                | Thing::Eye
                | Thing::Button(_) => {}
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

    fn slider(
        &mut self,
        labels: &mut Labels,
        (place, whole): (Rect, bool),
        level: Option<f64>,
        symbol: &'static str,
    ) {
        let colors = labels.colors;
        let corner = place.h * 0.375;
        let last = if whole { corner } else { INNER_CORNER };
        self.block(place, [corner, last, last, corner], colors.piece);
        let least = LEAST * place.h;
        let filled = Rect {
            w: (level.unwrap_or_default() * place.w).max(least),
            ..place
        };
        // It gets round there where it reaches the end.
        let end = corner.min(place.h / 6.0 + (filled.w - place.w + corner).max(0.0));
        let end = if whole { end } else { end.min(place.h / 6.0) };
        self.block(filled, [corner, end, end, corner], colors.active);
        let at = (place.x + least / 2.0, place.y + place.h / 2.0);
        if let Some(symbol) = labels.symbol(symbol, SYMBOL, colors.active_text, self.scale) {
            self.put(&symbol, at, None, 1.0);
        }
    }

    /// What a slider is for, and a way to change that.
    fn slider_end(&mut self, labels: &mut Labels, place: Rect, symbol: &'static str, lit: bool) {
        let colors = labels.colors;
        let light = if lit { HIGHLIGHT } else { 0.0 };
        let corner = place.h * 0.375;
        let color = mix(colors.piece, colors.text, light);
        self.block(place, [INNER_CORNER, corner, corner, INNER_CORNER], color);
        let (x, y) = (place.x + place.w / 2.0, place.y + place.h / 2.0);
        let parts = [(symbol, -10.0, SYMBOL * 0.9), (ONWARD, 14.0, SYMBOL * 0.7)];
        for (symbol, way, size) in parts {
            if let Some(symbol) = labels.symbol(symbol, size, colors.text, self.scale) {
                self.put(&symbol, (x + way, y), None, 0.9);
            }
        }
    }

    fn switch(
        &mut self,
        labels: &mut Labels,
        (place, ends): (Rect, Ends),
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
        let corner = place.h * if on > 0.0 { 0.5 } else { 0.3 };
        let corner = |is_end: bool| if is_end { corner } else { INNER_CORNER };
        let [left, right] = ends.map(corner);
        self.block(place, [left, right, right, left], color);
        let middle = place.y + place.h / 2.0;
        if name.is_empty() {
            let at = (place.x + place.w / 2.0, middle);
            if let Some(symbol) = labels.symbol(symbol, SYMBOL * 0.8, colors.text, self.scale) {
                self.put(&symbol, at, None, 0.8);
            }
            return;
        }
        let at = switch_symbol(place);
        self.sign(labels, symbol, at, 1.0);
        let left = at.0 + SYMBOL / 2.0 + BETWEEN + 2.0;
        self.write_within(
            labels,
            (name, NORMAL),
            (left, middle),
            place.right() - left - 6.0,
        );
    }
}

/// Where the symbol of a switch with a name goes.
fn switch_symbol(place: Rect) -> (f64, f64) {
    (
        place.x + place.h * 0.32 + SYMBOL / 2.0,
        place.y + place.h / 2.0,
    )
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
