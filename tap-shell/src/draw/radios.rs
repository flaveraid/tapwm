//! Draws the pages of the panel.

use tapdraw::tiny_skia::PathBuilder;

use super::{
    ink, mix,
    panel::{BLUETOOTH, DIM, ON, SMALL, SYMBOL},
    Canvas, Labels, Style, FAINT, HIGHLIGHT, NORMAL,
};
use crate::{
    config::Color,
    map::Rect,
    panel::{device_state, network_state, Button, Deed, Page, Pick, Places, Plan, Thing},
    radios::{Kind, Link, Lock},
};

/// How much shows of the bars that a signal does not reach.
pub(super) const MISSING: f64 = 0.25;
/// How strong a network is, from the weakest.
const WAVES: [&str; 4] = [
    "M12 20h.01",
    "M9.5 16.5a4 4 0 015 0M12 20h.01",
    "M6 13a8.5 8.5 0 0112 0M9.5 16.5a4 4 0 015 0M12 20h.01",
    super::panel::WIFI,
];
/// The same for mobile data.
pub(super) const BARS: [&str; 4] = [
    "M4 20v-3",
    "M4 20v-3M9.3 20v-7",
    "M4 20v-3M9.3 20v-7M14.6 20v-11",
    "M4 20v-3M9.3 20v-7M14.6 20v-11M20 20V5",
];
const LOCK: &str = "M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 017 0v3";
const BACK: &str = "M15 5l-7 7 7 7";
const PLUS: &str = "M12 5v14M5 12h14";
const SHIELD: &str = "M12 3l8 3v5c0 5-3 8-8 10-5-2-8-5-8-10V6z";
const KEY: &str = "M8 11a4 4 0 100 8 4 4 0 000-8M11 12l8-8M16 7l3 3";
const EYE: &str =
    "M2 12c3-5 6-7 10-7s7 2 10 7c-3 5-6 7-10 7s-7-2-10-7M12 9a3 3 0 100 6 3 3 0 000-6";
const HEADPHONES: &str = "M4 17v-4a8 8 0 0116 0v4M4 14h3v6H4zM17 14h3v6h-3z";
pub(super) const KEYBOARD: &str = "M2 6h20v12H2zM6 10h.01M10 10h.01M14 10h.01M18 10h.01M7 14h10";
const POINTER: &str = "M12 3a5 5 0 015 5v8a5 5 0 01-10 0V8a5 5 0 015-5M12 7v3";
const PHONE: &str = "M7 2h10v20H7zM11 18h2";
const COMPUTER: &str = "M3 5h18v11H3zM8 20h8";
const GAMEPAD: &str = "M7 7h10a5 5 0 010 10l-3-2h-4l-3 2A5 5 0 017 7M8 10v4M6 12h4M16 12h.01";

pub(super) const TABLET: &str = "M2 5h20v14H2zM10 16h4";
pub(super) const MONITOR: &str = "M3 4h18v12H3zM8 20h8M12 16v4";
pub(super) const MONITORS: &str = "M8 4h13v9H8zM5 9H3v9h13v-2";
const SIM: &str = "M6 3h8l5 5v13H6zM9 12h6v6H9z";
const GLOBE: &str =
    "M12 3a9 9 0 100 18 9 9 0 000-18M3 12h18M12 3c3 3 4 6 4 9s-1 6-4 9c-3-3-4-6-4-9s1-6 4-9";
const MOON: &str = "M20 14A8.5 8.5 0 0110 4a8.5 8.5 0 1010 10z";
const LEAVE: &str = "M10 4H5v16h5M9 12h11M16 8l4 4-4 4";
const AGAIN: &str = "M20 12a8 8 0 11-2.4-5.7L20 8.5M20 4v4.5h-4.5";
pub(super) const POWER: &str = "M12 3v9M6.5 6.5a8 8 0 1011 0";

const TITLE: Style = (18, 600);
const TYPED: Style = (16, 500);
const CODE: Style = (34, 600);
/// The switch at the top of a page.
const TRACK: (f64, f64) = (48.0, 28.0);
/// For a password that is hidden.
const DOT: f64 = 3.5;
const DOTS: f64 = 12.0;

fn symbol_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Sound => HEADPHONES,
        Kind::Keyboard => KEYBOARD,
        Kind::Mouse => POINTER,
        Kind::Phone => PHONE,
        Kind::Computer => COMPUTER,
        Kind::Gamepad => GAMEPAD,
        Kind::Other => BLUETOOTH,
    }
}

/// PipeWire only has a name to go by.
pub(super) fn speaker_symbol(name: &str) -> &'static str {
    let name = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    if has(&["hdmi", "displayport", "monitor"]) {
        MONITOR
    } else if has(&["head", "buds", "pods", "wh-", "wf-"]) {
        HEADPHONES
    } else {
        super::panel::SPEAKER
    }
}

fn deed(deed: Deed) -> (&'static str, &'static str) {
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
    /// Text that starts here, cut to fit. Returns its width.
    pub(super) fn write_within(
        &mut self,
        labels: &mut Labels,
        (text, style): (&str, Style),
        (x, y): (f64, f64),
        room: f64,
    ) -> f64 {
        let color = labels.colors.text;
        let label = labels.text_within(text, style, color, (room, self.scale));
        label.map_or(0.0, |(_, label)| {
            self.put(&label.picture, (x + label.width / 2.0, y), None, 1.0);
            label.width
        })
    }

    pub(super) fn sign(
        &mut self,
        labels: &mut Labels,
        symbol: &'static str,
        at: (f64, f64),
        shown: f64,
    ) {
        let color = labels.colors.text;
        if let Some(symbol) = labels.symbol(symbol, SYMBOL, color, self.scale) {
            self.put(&symbol, at, None, shown);
        }
    }

    /// What there is to choose from. What sticks out of the list gets covered later.
    pub(super) fn radio_list(
        &mut self,
        labels: &mut Labels,
        plan: &Plan,
        places: &Places,
        behind: Color,
    ) {
        let colors = labels.colors;
        let lit = plan.lit();
        for (thing, place) in &places.things {
            let is_lit = lit == Some(*thing);
            match thing {
                Thing::Network(id) => {
                    let mut networks = plan.status.around.wifi.networks.iter();
                    let Some(network) = networks.find(|network| network.id == *id) else {
                        continue;
                    };
                    self.behind_row(labels, *place, network.link == Link::On, is_lit, behind);
                    let at = (place.x + 24.0, place.y + place.h / 2.0);
                    self.sign(labels, WAVES[3], at, MISSING);
                    self.sign(labels, WAVES[usize::from(network.signal.min(3))], at, 1.0);
                    let mut room = place.w;
                    if network.lock != Lock::Open && !network.known {
                        room -= 34.0;
                        let at = (place.right() - 24.0, at.1);
                        if let Some(lock) = labels.symbol(LOCK, 16.0, colors.text, self.scale) {
                            self.put(&lock, at, None, DIM);
                        }
                    }
                    let text = (network.name.as_str(), network_state(network));
                    self.row(labels, text, *place, room);
                }
                Thing::Device(id) => {
                    let mut devices = plan.status.around.bluetooth.devices.iter();
                    let Some(device) = devices.find(|device| device.id == *id) else {
                        continue;
                    };
                    self.behind_row(labels, *place, device.link == Link::On, is_lit, behind);
                    let at = (place.x + 24.0, place.y + place.h / 2.0);
                    self.sign(labels, symbol_of(device.kind), at, 1.0);
                    let text = (device.name.as_str(), device_state(device));
                    self.row(labels, text, *place, place.w);
                }
                Thing::Monitor(_)
                | Thing::Speaker(_)
                | Thing::Microphone(_)
                | Thing::Sim(_)
                | Thing::Roaming
                | Thing::Check
                | Thing::Method
                | Thing::Certificate(_) => {
                    let Some(choice) = plan.choice(*thing) else {
                        continue;
                    };
                    let symbol = match thing {
                        Thing::Monitor(Pick::Own) => TABLET,
                        Thing::Monitor(Pick::All) => MONITORS,
                        Thing::Monitor(_) => MONITOR,
                        Thing::Speaker(_) => speaker_symbol(&choice.name),
                        Thing::Microphone(_) => super::panel::MICROPHONE,
                        Thing::Sim(_) => SIM,
                        Thing::Check | Thing::Certificate(_) => SHIELD,
                        Thing::Method => KEY,
                        _ => GLOBE,
                    };
                    self.behind_row(labels, *place, choice.is_used, is_lit, behind);
                    let at = (place.x + 24.0, place.y + place.h / 2.0);
                    self.sign(labels, symbol, at, 1.0);
                    let mut room = place.w;
                    if *thing == Thing::Roaming {
                        room -= TRACK.0 + 12.0;
                        let end = Rect {
                            w: place.w - 12.0,
                            ..*place
                        };
                        let on = plan.status.around.mobile.roams == Some(true);
                        self.power(labels, end, on, is_lit);
                    }
                    self.row(labels, (&choice.name, choice.state), *place, room);
                }
                Thing::Hidden => {
                    self.behind_row(labels, *place, false, is_lit, behind);
                    let at = (place.x + 24.0, place.y + place.h / 2.0);
                    self.sign(labels, PLUS, at, 1.0);
                    let text = ("Hidden network", "Join one that is not in the list".into());
                    self.row(labels, text, *place, place.w);
                }
                Thing::NetworkMore(_) | Thing::DeviceMore(_) => {
                    if is_lit {
                        self.behind_row(labels, *place, false, true, behind);
                    }
                    let (x, y) = middle(*place);
                    let mut dots = PathBuilder::new();
                    for step in [-6.0, 0.0, 6.0] {
                        dots.push_circle(x as f32, (y + step) as f32, 1.9);
                    }
                    self.fill(dots.finish(), ink(colors.text, 0.8));
                }
                _ => {}
            }
        }
        if let Some(text) = plan.empty() {
            self.write_middle(labels, (text, NORMAL), middle(places.list), DIM);
        }
    }

    /// Everything else on a page but the grip.
    pub(super) fn radio_page(
        &mut self,
        labels: &mut Labels,
        plan: &Plan,
        places: &Places,
        behind: Color,
    ) {
        let colors = labels.colors;
        let lit = plan.lit();
        let mut buttons = places.things.iter().rev().map(|(thing, _)| *thing);
        let last = buttons.find(|thing| matches!(thing, Thing::Button(_)));
        for (thing, place) in &places.things {
            let is_lit = lit == Some(*thing);
            match thing {
                Thing::Back => {
                    if is_lit {
                        let light = mix(behind, colors.text, 2.0 * HIGHLIGHT);
                        self.block(*place, [place.h / 2.0; 4], light);
                    }
                    self.sign(labels, BACK, middle(*place), 1.0);
                }
                Thing::Power => {
                    let around = &plan.status.around;
                    let on = match plan.page() {
                        Page::Devices => around.bluetooth.on,
                        Page::Mobile => around.mobile.on,
                        _ => around.wifi.on,
                    };
                    self.power(labels, *place, on == Some(true), is_lit);
                }
                Thing::Deed(what) => self.deed(labels, plan, *what, *place, behind),
                Thing::Field(index) => self.blank(labels, plan, *index, *place),
                Thing::Eye => {
                    let shown = if plan.form.is_shown { 1.0 } else { FAINT };
                    self.sign(labels, EYE, middle(*place), shown);
                }
                Thing::Button(button) => {
                    let (text, is_main) = match button {
                        Button::Connect => ("Connect", true),
                        Button::Disconnect => ("Disconnect", true),
                        Button::Forget => ("Forget", false),
                        Button::Yes => ("Pair", true),
                        Button::No => ("Cancel", false),
                        Button::Close => ("Close", false),
                        Button::Retry => ("Try again", true),
                        Button::Unlock => ("Unlock", true),
                        Button::Find => ("Look for it", true),
                        Button::SignIn => ("Sign in", true),
                    };
                    // If there are several, it is the one at the end.
                    let is_main = is_main && last == Some(*thing);
                    let is_off = is_main && !plan.is_complete();
                    let (mut color, ink) = if is_main && !is_off {
                        (colors.active, colors.active_text)
                    } else {
                        (colors.piece, colors.text)
                    };
                    if is_lit && !is_off {
                        color = mix(color, ink, HIGHLIGHT);
                    }
                    self.block(*place, [place.h / 2.0; 4], color);
                    if let Some(label) = labels.text(text, NORMAL, ink, self.scale) {
                        let shown = if is_off { FAINT } else { 1.0 };
                        self.put(&label.picture, middle(*place), None, shown);
                    }
                }
                _ => {}
            }
        }
        let title = (places.title.x, places.title.y + places.title.h / 2.0);
        self.write_within(labels, (&plan.title(), TITLE), title, places.title.w);
        for (text, place) in &places.texts {
            let at = (place.x + 4.0, place.y + place.h / 2.0);
            self.write(labels, (text, SMALL), at, 0.85);
        }
        if let Some((code, place)) = &places.code {
            self.write_middle(labels, (code, CODE), middle(*place), 1.0);
        }
    }

    fn write_middle(
        &mut self,
        labels: &mut Labels,
        (text, style): (&str, Style),
        at: (f64, f64),
        shown: f64,
    ) {
        let color = labels.colors.text;
        if let Some(label) = labels.text(text, style, color, self.scale) {
            self.put(&label.picture, at, None, shown);
        }
    }

    /// Something that the power page does. What takes a hold fills up meanwhile.
    fn deed(&mut self, labels: &mut Labels, plan: &Plan, what: Deed, place: Rect, behind: Color) {
        let colors = labels.colors;
        let is_lit = plan.lit() == Some(Thing::Deed(what));
        let inner = Rect {
            y: place.y + 2.0,
            h: place.h - 4.0,
            ..place
        };
        let corner = inner.h * 0.35;
        let mut state = String::new();
        if what.takes_a_hold() {
            state = "Press and hold".into();
            self.block(inner, [corner; 4], mix(behind, colors.piece, 0.8));
            let held = plan.held_for.filter(|(held, _)| *held == what);
            if let Some((_, part)) = held {
                let filled = Rect {
                    w: (inner.w * part).max(2.0 * corner),
                    ..inner
                };
                self.block(filled, [corner; 4], mix(colors.piece, colors.active, ON));
            }
        } else {
            self.behind_row(labels, place, false, is_lit, behind);
        }
        let (name, symbol) = deed(what);
        let at = (place.x + 24.0, place.y + place.h / 2.0);
        self.sign(labels, symbol, at, 1.0);
        self.row(labels, (name, state), place, place.w);
    }

    fn behind_row(&mut self, labels: &Labels, place: Rect, on: bool, lit: bool, behind: Color) {
        let colors = labels.colors;
        if !on && !lit {
            return;
        }
        let mut color = behind;
        if on {
            color = mix(colors.piece, colors.active, ON);
        }
        if lit {
            color = mix(color, colors.text, HIGHLIGHT);
        }
        let place = Rect {
            y: place.y + 2.0,
            h: place.h - 4.0,
            ..place
        };
        self.block(place, [place.h * 0.35; 4], color);
    }

    /// The name of something, and how it is with it.
    fn row(&mut self, labels: &mut Labels, (name, state): (&str, String), place: Rect, width: f64) {
        let (left, middle) = (place.x + 48.0, place.y + place.h / 2.0);
        let room = width - 48.0 - 10.0;
        if state.is_empty() {
            self.write_within(labels, (name, NORMAL), (left, middle), room);
            return;
        }
        let apart = place.h * 0.17;
        self.write_within(labels, (name, NORMAL), (left, middle - apart), room);
        let color = labels.colors.text;
        let small = labels.text_within(&state, SMALL, color, (room, self.scale));
        if let Some((_, label)) = small {
            let at = (left + label.width / 2.0, middle + apart);
            self.put(&label.picture, at, None, DIM);
        }
    }

    fn power(&mut self, labels: &Labels, place: Rect, on: bool, lit: bool) {
        let colors = labels.colors;
        let (_, y) = middle(place);
        let track = Rect {
            x: place.right() - TRACK.0,
            y: y - TRACK.1 / 2.0,
            w: TRACK.0,
            h: TRACK.1,
        };
        let (mut color, knob) = if on {
            (colors.active, colors.active_text)
        } else {
            (colors.piece, colors.text)
        };
        if lit {
            color = mix(color, knob, HIGHLIGHT);
        }
        self.block(track, [track.h / 2.0; 4], color);
        let half = track.h / 2.0;
        let x = if on {
            track.right() - half
        } else {
            track.x + half
        };
        let mut round = PathBuilder::new();
        let radius = if on { half - 4.0 } else { half - 6.0 };
        round.push_circle(x as f32, y as f32, radius as f32);
        self.fill(round.finish(), ink(knob, 1.0));
    }

    fn blank(&mut self, labels: &mut Labels, plan: &Plan, index: usize, place: Rect) {
        let colors = labels.colors;
        self.block(place, [place.h * 0.375; 4], colors.piece);
        let blanks = plan.blanks();
        let Some(blank) = blanks.get(index) else {
            return;
        };
        let text = plan.form.texts[index].0.as_str();
        let (left, middle) = (place.x + 18.0, place.y + place.h / 2.0);
        let room = place.w - 36.0;
        let is_shown = plan.form.is_shown || !blank.is_secret();
        if text.is_empty() {
            let hint = plan.hint(*blank);
            let hint = labels.text_within(&hint, NORMAL, colors.text, (room, self.scale));
            if let Some((_, label)) = hint {
                // After the caret.
                let at = (left + 8.0 + label.width / 2.0, middle);
                self.put(&label.picture, at, None, DIM);
            }
        }
        let mut width = 0.0;
        if is_shown {
            // The end counts while typing.
            let starts = text.char_indices().map(|(start, _)| start);
            for start in starts {
                let text = &text[start..];
                let whole = labels.text(text, TYPED, colors.text, self.scale);
                if let Some(label) = whole.filter(|label| label.width <= room) {
                    let at = (left + label.width / 2.0, middle);
                    self.put(&label.picture, at, None, 1.0);
                    width = label.width;
                    break;
                }
            }
        } else {
            let count = text.chars().count().min((room / DOTS) as usize);
            let mut dots = PathBuilder::new();
            for index in 0..count {
                let x = left + (index as f64 + 0.5) * DOTS;
                dots.push_circle(x as f32, middle as f32, DOT as f32);
            }
            self.fill(dots.finish(), ink(colors.text, 1.0));
            width = count as f64 * DOTS;
        }
        if index != plan.form.focus.min(blanks.len() - 1) {
            return;
        }
        let caret = Rect {
            x: left + width + 2.0,
            y: middle - 11.0,
            w: 2.0,
            h: 22.0,
        };
        self.block(caret, [1.0; 4], colors.active);
    }
}
