//! Draws the map of the strip and what is beside it.

use tapdraw::tiny_skia::PathBuilder;
use tapui::labels::{BATTERY, CLOCK_ENDS, ENDS};

use super::{
    add_rounded, ink,
    labels::{HOME, SEARCH},
    mix, Canvas, Labels, Shape, BETWEEN, CORNERS, FAINT, HIGHLIGHT, ICON_FOOT, KEYBOARD, KEYS,
    NORMAL,
};
use crate::{
    clock::Now,
    config::Color,
    map::{self, Corner, Look, Piece, Rect, Strip, Window, FOOT, RIM},
    pills::{Face, Pill},
};

const ICON: f64 = 16.0;
const ICON_GROWN: f64 = 24.0;
/// Corners where two windows share a page.
const INNER_CORNER: f64 = 4.0;
/// Corners of the pictures.
const PICTURE_CORNER: f64 = 15.0;

/// The card that shows up under the mouse: its picture, and the space below it.
const HOVER: (f64, f64) = (256.0, 160.0);
const HOVER_GAP: f64 = 8.0;

/// The preview of a window under the mouse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hover {
    pub window: u32,
    /// Its middle.
    pub x: f64,
    pub on_close: bool,
}

/// Where the parts of such a preview go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoverPlaces {
    pub card: Rect,
    pub picture: Rect,
    pub close: Rect,
}

pub fn hover_places(look: &Look, x: f64) -> HoverPlaces {
    let (w, h) = (HOVER.0 + 2.0 * RIM, HOVER.1 + RIM + FOOT);
    let most = (look.width - w - map::SIDE).max(map::SIDE);
    let card = Rect {
        x: (x - w / 2.0).clamp(map::SIDE, most),
        y: map::frame(look).y - HOVER_GAP - h,
        w,
        h,
    };
    let picture = Rect {
        x: card.x + RIM,
        y: card.y + RIM,
        w: HOVER.0,
        h: HOVER.1,
    };
    let close = Rect {
        x: card.right() - FOOT - RIM,
        y: card.y + h - FOOT,
        w: FOOT + RIM,
        h: FOOT,
    };
    HoverPlaces {
        card,
        picture,
        close,
    }
}

/// While the previews open, a strip lower than this has nothing worth looking at.
const LEAST_PICTURE: f64 = 48.0;

/// Where the picture of a window goes on its piece, if there is room for one.
pub fn picture(piece: &Piece, look: &Look) -> Option<Rect> {
    let place = piece.place;
    piece.window?;
    let picture = Rect {
        x: place.x + RIM,
        y: place.y + RIM,
        w: place.w - 2.0 * RIM,
        h: place.h - RIM - FOOT,
    };
    (look.open > 0.0 && picture.h > LEAST_PICTURE && picture.w > RIM).then_some(picture)
}

/// Everything to draw.
pub struct Scene<'a> {
    pub strip: &'a Strip,
    pub needs: &'a [f64],
    pub pieces: &'a [Piece],
    pub look: Look,
    /// The piece under the mouse.
    pub pointed: Option<usize>,
    pub hover: Option<Hover>,
    pub now: Option<&'a Now>,
    pub pills: &'a [Pill],
    /// What has a finger on it.
    pub pressed: Option<Corner>,
}

impl Canvas {
    /// Draw a bar.
    pub fn bar(&mut self, labels: &mut Labels, scene: &Scene) {
        let look = &scene.look;
        // Widths are always on the move, but titles are only cut for where they end up.
        let last = |position: f64| {
            let strip = Strip {
                position,
                ..scene.strip.clone()
            };
            let open = Look { open: 1.0, ..*look };
            map::pieces(&strip, scene.needs, &open)
        };
        let others = if look.open > 0.0 {
            last(-1.0)
        } else {
            Vec::new()
        };
        let mut active_pages: Vec<(usize, Vec<Piece>)> = Vec::new();
        for (index, piece) in scene.pieces.iter().enumerate() {
            let lit = scene.pointed == Some(index);
            match piece.window {
                Some(window) => {
                    let width = if look.open <= 0.0 {
                        0.0
                    } else if piece.glow > 0.5 {
                        let page = piece.page;
                        let pos = match active_pages.iter().position(|(p, _)| *p == page) {
                            Some(pos) => pos,
                            None => {
                                active_pages.push((page, last(page as f64)));
                                active_pages.len() - 1
                            }
                        };
                        active_pages[pos].1[index].place.w
                    } else {
                        others[index].place.w
                    };
                    let window = &scene.strip.windows[window];
                    self.piece(labels, piece, (window, width), look, lit);
                }
                None => self.empty(labels, piece, look, lit),
            }
        }
        let corners = map::corners(look, scene.pills);
        let shown = map::corner_shown(look);
        for (corner, place) in corners {
            let is_pressed = scene.pressed == Some(corner);
            match (corner, scene.now) {
                (Corner::Clock, Some(now)) => self.clock(labels, place, now, shown),
                (Corner::Clock, None) => self.corner_piece(place, labels.colors.piece, shown),
                (Corner::Keys, _) => self.keys_button(labels, place, shown),
                (Corner::Pill(index), _) => {
                    let shown = shown * look.pills_shown;
                    self.pill(labels, &scene.pills[index], (place, is_pressed), shown);
                }
            }
        }
        if look.open > 0.0 {
            self.search(labels, map::search(look), look.open);
        }
        if let Some(hover) = &scene.hover {
            let windows = &scene.strip.windows;
            if let Some(window) = windows.iter().find(|w| w.id == hover.window) {
                let places = hover_places(look, hover.x);
                self.hover(labels, window, &places, hover.on_close);
            }
        }
    }

    /// The piece of a window: an icon, perhaps a name, and a hole for its picture.
    /// With previews it is `width` wide in the end.
    fn piece(
        &mut self,
        labels: &mut Labels,
        piece: &Piece,
        (window, width): (&Window, f64),
        look: &Look,
        lit: bool,
    ) {
        let colors = labels.colors;
        let place = piece.place;
        let mut color = mix(colors.piece, colors.active, piece.glow);
        if lit {
            let text = mix(colors.text, colors.active_text, piece.glow);
            color = mix(color, text, HIGHLIGHT);
        }
        let corner = corner(look).min(place.h / 2.0);
        let inner = INNER_CORNER + (RIM - INNER_CORNER) * look.open;
        let (left, right) = (
            if piece.joined.0 { inner } else { corner },
            if piece.joined.1 { inner } else { corner },
        );
        let picture = picture(piece, look);
        let hole = picture.map(|picture| {
            let top = |joined| if joined { INNER_CORNER } else { PICTURE_CORNER };
            Shape {
                place: picture,
                corners: [top(piece.joined.0), top(piece.joined.1), 4.0, 4.0],
            }
        });
        let shape = Shape {
            place,
            corners: [left, right, right, left],
        };
        self.fill_shape(shape, hole, color, 1.0);

        let middle = match picture {
            Some(picture) => (picture.y + picture.h + place.y + place.h) / 2.0,
            None => place.y + place.h / 2.0,
        };
        let is_open = look.open > 0.5;
        let (name, shown) = if is_open {
            let room = width - 2.0 * ENDS - ICON_FOOT - BETWEEN;
            let settled = ((piece.glow - 0.5).abs() * 2.0).min(1.0);
            let shown = (look.open - 0.5) * 2.0 * settled;
            (labels.title(window, room.floor()), shown)
        } else {
            let name = labels.app_name(window);
            (Some(name), piece.name * (1.0 - look.open * 2.0))
        };
        let name = name.filter(|_| shown > 0.0);
        let icon = if look.desktop || is_open {
            ICON_FOOT
        } else {
            ICON + (ICON_GROWN - ICON) * look.grown
        };
        let content = Content {
            middle,
            name,
            shown,
            glow: piece.glow,
            icon,
        };
        self.icon_and_name(labels, window, place, &content);
        if window.attention {
            let radius = 4.0;
            let inset = corner * 0.3 + radius;
            let (x, y) = (place.right() - inset, place.y + inset);
            let mut dot = PathBuilder::new();
            dot.push_circle(x as f32, y as f32, (radius + 1.5) as f32);
            self.fill(dot.finish(), ink(color, 1.0));
            let mut dot = PathBuilder::new();
            dot.push_circle(x as f32, y as f32, radius as f32);
            let color = mix(colors.active, colors.active_text, piece.glow);
            self.fill(dot.finish(), ink(color, 1.0));
        }
    }

    fn icon_and_name(&mut self, labels: &mut Labels, window: &Window, place: Rect, what: &Content) {
        let colors = labels.colors;
        let scale = self.scale;
        let text = |labels: &mut Labels, color| {
            let name = what.name.as_ref()?;
            labels.name(name, color, scale)
        };
        let width = text(labels, colors.text).map_or(0.0, |label| label.width);
        // The icon moves aside for the name.
        let whole = what.icon + (BETWEEN + width) * what.shown;
        let left = place.x + (place.w - whole) / 2.0;
        // Those that are on their way to another size are not worth painting anew.
        let size = [ICON, ICON_FOOT, ICON_GROWN]
            .into_iter()
            .find(|size| *size >= what.icon - 0.01)
            .unwrap_or(ICON_GROWN);
        let at = (left + what.icon / 2.0, what.middle);
        let is_tiny = place.w < what.icon + 2.0;
        for (active, alpha) in [(false, 1.0), (true, what.glow)] {
            if alpha <= 0.0 || (!active && what.glow >= 1.0) || is_tiny {
                continue;
            }
            if let Some(icon) =
                labels.icon((&window.app_id, window.icon.as_ref()), size, scale, active)
            {
                self.put(&icon, at, Some(what.icon), alpha);
            }
        }
        let at = (left + what.icon + BETWEEN + width / 2.0, what.middle);
        let shown = what.shown * what.shown;
        for (color, alpha) in [
            (colors.text, 1.0 - what.glow),
            (colors.active_text, what.glow),
        ] {
            if alpha > 0.0 {
                if let Some(label) = text(labels, color) {
                    self.put(&label.picture, at, None, alpha * shown);
                }
            }
        }
    }

    /// The piece for the empty screen.
    fn empty(&mut self, labels: &mut Labels, piece: &Piece, look: &Look, lit: bool) {
        let colors = labels.colors;
        let place = piece.place;
        let corner = corner(look).min(place.h / 2.0);
        let light = if lit { HIGHLIGHT } else { 0.0 };
        self.rounded(
            place,
            [corner; 4],
            ink(colors.active, piece.glow.max(light)),
        );
        let line = 1.5;
        let inside = Rect {
            x: place.x + line / 2.0,
            y: place.y + line / 2.0,
            w: place.w - line,
            h: place.h - line,
        };
        let mut path = PathBuilder::new();
        add_rounded(&mut path, inside, [corner - line / 2.0; 4]);
        let color = mix(colors.outline, colors.active, piece.glow);
        self.stroke(path.finish(), line, ink(color, 1.0));

        let color = mix(colors.outline, colors.active_text, piece.glow);
        let label = labels.name(HOME, colors.outline, self.scale);
        let shown = piece.name.max(((look.open - 0.5) * 2.0).max(0.0));
        let width = label.as_ref().map_or(0.0, |label| label.width);
        let shown = if place.w < width + 34.0 { 0.0 } else { shown };
        let size = 12.0 + 4.0 * look.grown.max(look.open);
        let whole = size + (BETWEEN + width) * shown;
        let (x, y) = (
            place.x + (place.w - whole + size) / 2.0,
            place.y + place.h / 2.0,
        );
        let mut house = PathBuilder::new();
        let at = |across: f64, down: f64| ((x + across * size) as f32, (y + down * size) as f32);
        for line in [
            [at(-0.5, 0.02), at(0.0, -0.46), at(0.5, 0.02)].as_slice(),
            &[
                at(-0.34, -0.1),
                at(-0.34, 0.46),
                at(0.34, 0.46),
                at(0.34, -0.1),
            ],
        ] {
            house.move_to(line[0].0, line[0].1);
            for (x, y) in &line[1..] {
                house.line_to(*x, *y);
            }
        }
        self.stroke(house.finish(), 1.6, ink(color, 1.0));
        let at = (x + size / 2.0 + BETWEEN + width / 2.0, y);
        for (color, alpha) in [
            (colors.outline, 1.0 - piece.glow),
            (colors.active_text, piece.glow),
        ] {
            if let Some(label) = labels.name(HOME, color, self.scale) {
                self.put(&label.picture, at, None, alpha * shown * shown);
            }
        }
    }

    /// What is behind each of the things in the corner.
    fn corner_piece(&mut self, place: Rect, color: Color, shown: f64) {
        let corners = [CORNERS.0; 4];
        let shape = Shape { place, corners };
        self.fill_shape(shape, None, color, shown);
    }

    /// The same with a light while a finger is on it.
    fn corner_button(&mut self, labels: &Labels, place: Rect, is_pressed: bool, shown: f64) {
        let light = if is_pressed { 0.3 } else { 0.0 };
        let color = mix(labels.colors.piece, labels.colors.text, light);
        self.corner_piece(place, color, shown);
    }

    /// A shortcut, which is faint if the app in use does not have it.
    fn pill(
        &mut self,
        labels: &mut Labels,
        pill: &Pill,
        (place, is_pressed): (Rect, bool),
        shown: f64,
    ) {
        let colors = labels.colors;
        self.corner_button(labels, place, is_pressed && pill.works, shown);
        let shown = if pill.works { shown } else { shown * FAINT };
        let middle = (place.x + place.w / 2.0, place.y + place.h / 2.0);
        let picture = match &pill.face {
            Face::Text(text) => labels
                .mark(text, NORMAL, self.scale)
                .map(|label| label.picture),
            Face::Symbol(path) => labels.symbol(path, KEYS, colors.text, self.scale),
        };
        if let Some(picture) = picture {
            self.put(&picture, middle, None, shown);
        }
    }

    fn keys_button(&mut self, labels: &mut Labels, place: Rect, shown: f64) {
        self.corner_piece(place, labels.colors.piece, shown);
        let color = labels.colors.text;
        if let Some(symbol) = labels.symbol(KEYBOARD, KEYS, color, self.scale) {
            let middle = (place.x + place.w / 2.0, place.y + place.h / 2.0);
            self.put(&symbol, middle, None, shown);
        }
    }

    fn clock(&mut self, labels: &mut Labels, place: Rect, now: &Now, shown: f64) {
        self.corner_piece(place, labels.colors.piece, shown);
        let middle = place.y + place.h / 2.0;
        // The time ends at the same place whatever it is, and the battery stays beside it.
        let room = labels.time_width(now, self.scale);
        let (_, width) = labels.steady(&now.time, NORMAL, self.scale);
        let end = place.x + CLOCK_ENDS + room;
        self.write_steady(labels, (&now.time, NORMAL), (end - width, middle), shown);
        if let Some(battery) = now.battery {
            let x = end + BETWEEN;
            self.battery_symbol(labels, (x, middle), battery, shown);
            let at = (x + BATTERY.0 + 2.0 + BETWEEN, middle);
            let text = format!("{}%", battery.percent);
            self.write_steady(labels, (&text, NORMAL), at, shown);
        }
    }

    fn search(&mut self, labels: &mut Labels, place: Rect, shown: f64) {
        let colors = labels.colors;
        let corners = [place.h / 2.0; 4];
        let shape = Shape { place, corners };
        self.fill_shape(shape, None, colors.piece, shown);
        self.magnifier(
            (place.x + 26.0, place.y + place.h / 2.0),
            shown,
            colors.text,
        );
        if let Some(label) = labels.name(SEARCH, colors.text, self.scale) {
            let at = (place.x + 46.0 + label.width / 2.0, place.y + place.h / 2.0);
            self.put(&label.picture, at, None, shown);
        }
    }

    fn hover(&mut self, labels: &mut Labels, window: &Window, at: &HoverPlaces, on_close: bool) {
        let colors = labels.colors;
        let shape = Shape {
            place: at.card,
            corners: [CORNERS.2; 4],
        };
        let hole = Shape {
            place: at.picture,
            corners: [PICTURE_CORNER, PICTURE_CORNER, 4.0, 4.0],
        };
        self.fill_shape(shape, Some(hole), colors.piece, 1.0);
        let middle = at.close.y + at.close.h / 2.0;
        let x = at.card.x + RIM + ENDS / 2.0;
        if let Some(icon) = labels.icon(
            (&window.app_id, window.icon.as_ref()),
            ICON_FOOT,
            self.scale,
            false,
        ) {
            self.put(&icon, (x + ICON_FOOT / 2.0, middle), Some(ICON_FOOT), 1.0);
        }
        let left = x + ICON_FOOT + BETWEEN;
        let name = labels.title(window, (at.close.x - left).floor());
        let label = name.and_then(|name| labels.name(&name, colors.text, self.scale));
        if let Some(label) = label {
            self.put(
                &label.picture,
                (left + label.width / 2.0, middle),
                None,
                1.0,
            );
        }
        let (cx, cy) = ((at.close.x + at.close.w / 2.0) as f32, middle as f32);
        if on_close {
            let mut circle = PathBuilder::new();
            circle.push_circle(cx, cy, 13.0);
            self.fill(circle.finish(), ink(colors.text, 0.15));
        }
        let mut cross = PathBuilder::new();
        for side in [-4.5, 4.5] {
            cross.move_to(cx - side, cy - 4.5);
            cross.line_to(cx + side, cy + 4.5);
        }
        self.stroke(cross.finish(), 1.8, ink(colors.text, 1.0));
    }
}

/// What is on a piece.
struct Content {
    /// The height of its middle.
    middle: f64,
    name: Option<String>,
    /// How much of the name there is to see.
    shown: f64,
    glow: f64,
    /// Size of the icon.
    icon: f64,
}

fn corner(look: &Look) -> f64 {
    let small = CORNERS.0 + (CORNERS.1 - CORNERS.0) * look.grown;
    small + (CORNERS.2 - small) * look.open
}
