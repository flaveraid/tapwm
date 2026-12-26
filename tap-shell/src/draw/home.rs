//! Draws Home: what is pinned, all apps, Recents, and the fan.

use std::time::Duration;

use tapdraw::tiny_skia::{BlendMode, FillRule, Paint, PathBuilder};

use super::{
    add_rounded, finder::PATIENCE, ink, mix, panel::behind, Canvas, Labels, Rows, Style, HIGHLIGHT,
};
use crate::{
    bands::Row,
    config::Color,
    home::{Carried, Category, Drop, Fan, From, Home, Pin, Places, Popup, Thing, Title, What},
    map::Rect,
};

const NAME: Style = (15, 500);
const TITLE: Style = (15, 600);
const BUTTON: Style = (15, 600);
const RAY: Style = (14, 600);
const GROUP_NAME: Style = (22, 500);
const DATE: Style = (17, 500);
const FAINT: f64 = 0.7;

const AREA_CORNER: f64 = 26.0;
const TILE_CORNER: f64 = 18.0;
/// How much of the color of the active window something chosen has.
const CHOSEN: f64 = 0.32;
/// Behind the fan.
const SHADE: f64 = 0.86;
/// Icons in Recents, and in the picture of a group.
const SMALL: f64 = 34.0;
const TINY: f64 = 19.0;
const LINE: f64 = 5.0;

const FAN: &str = "M12 20L4 12M12 20V7M12 20l8-8M4 9h.01M12 4h.01M20 9h.01";

fn symbol(category: Category) -> &'static str {
    match category {
        Category::Internet => {
            "M12 3a9 9 0 100 18 9 9 0 000-18M3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18"
        }
        Category::Office => "M6 3h8l4 4v14H6zM14 3v4h4",
        Category::Media => {
            "M9 18V6l10-2v12M9 18a2.5 2.5 0 11-5 0 2.5 2.5 0 015 0M19 16a2.5 2.5 0 11-5 0 2.5 2.5 0 015 0"
        }
        Category::Graphics => "M4 20l1-5L16 4l4 4L9 19z",
        Category::Games => {
            "M7 8h10a4 4 0 014 5l-1 4c-1 2-3 1-4-1l-1-2H9l-1 2c-1 2-3 3-4 1l-1-4a4 4 0 014-5M8 10v3M6.5 11.5h3M16 11.5h.01"
        }
        Category::Development => "M8 7l-5 5 5 5M16 7l5 5-5 5M13.500 5l-3 14",
        Category::Education => "M12 6v14M12 6c-2-1.500-5-2-9-2v14c4 0 7 .5 9 2M12 6c2-1.500 5-2 9-2v14c-4 0-7 .5-9 2",
        Category::System => "M4 7h10M18 7h2M4 17h2M10 17h10M16 5v4M8 15v4",
        Category::Utilities => {
            "M6 3h12v18H6zM9 7h6M9 12h.01M12 12h.01M15 12h.01M9 16h.01M12 16h.01M15 16h.01"
        }
        Category::Other => "M5 5h5v5H5zM14 5h5v5h-5zM5 14h5v5H5zM14 14h5v5h-5z",
    }
}

/// What it takes to paint icons: their size, and how long to wait for new ones.
struct Icons {
    size: f64,
    patience: Option<Duration>,
}

impl Canvas {
    /// Draw rows of a list on a canvas that begins `top` down that. `patience` is how long new
    /// icons may take. Returns whether that was enough.
    pub fn rows(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        (rows, top): (&[Row<What>], f64),
        patience: &mut Option<Duration>,
    ) -> bool {
        let mut icons = Icons {
            size: home.sizes().icon,
            patience: *patience,
        };
        for row in rows {
            let place = Rect {
                y: row.place.y - top,
                ..row.place
            };
            match row.what {
                What::Title(title) => self.title(labels, home, title, place),
                What::Thing(thing) => self.thing(labels, home, (thing, place), &mut icons),
            }
        }
        *patience = icons.patience;
        patience.is_some()
    }

    /// Draw it on the whole canvas, where the lists stay empty unless something is over them.
    /// Returns whether that is all there is to draw.
    pub fn home(&mut self, labels: &mut Labels, home: &Home, places: &Places) -> (Rows, bool) {
        let all = Rows {
            start: 0,
            end: self.pixels.height(),
        };
        let mut icons = Icons {
            size: home.sizes().icon,
            patience: Some(PATIENCE),
        };
        if let Some(fan) = &home.fan {
            self.fan(labels, home, fan, &mut icons);
            return (all, icons.patience.is_some());
        }
        self.clear(all);
        let colors = labels.colors;
        self.block(places.main, [0.0; 4], colors.piece);
        self.block(places.recents, [0.0; 4], colors.piece);
        if home.is_covered() {
            for (thing, place) in &places.things {
                self.thing(labels, home, (*thing, *place), &mut icons);
            }
            for (title, place) in &places.titles {
                self.title(labels, home, *title, *place);
            }
        }
        self.recents_title(labels, places);
        // Cut off what sticks out of the lists.
        let main = places.main;
        let row = |y: f64| ((y * f64::from(self.scale)).round().max(0.0) as u32).min(all.end);
        let (top, end) = (row(main.y), row(main.y + main.h));
        self.clear(Rows { start: 0, end: top });
        self.clear(Rows {
            start: end,
            end: all.end,
        });
        self.round(main);
        self.round(places.recents);

        self.head(labels, home, places);
        self.pad(labels, home, places.pad);
        if let Some(popup) = home.popup() {
            self.popup(labels, home, (popup, places), &mut icons);
        }
        if let Some(carried) = &home.carried {
            self.carried(labels, home, (carried, places), &mut icons);
        }
        (all, icons.patience.is_some())
    }

    /// Give an area its corners by taking away what is outside of them.
    fn round(&mut self, place: Rect) {
        let mut path = PathBuilder::new();
        add_rounded(&mut path, place, [0.0; 4]);
        add_rounded(&mut path, place, [AREA_CORNER; 4]);
        let paint = Paint {
            anti_alias: true,
            blend_mode: BlendMode::DestinationOut,
            ..Paint::default()
        };
        if let Some(path) = path.finish() {
            let to = self.to_pixels();
            self.pixels
                .fill_path(&path, &paint, FillRule::EvenOdd, to, None);
        }
    }

    /// Text around a middle, cut to `room`.
    fn centered(
        &mut self,
        labels: &mut Labels,
        (text, style): (&str, Style),
        at: (f64, f64),
        (room, color, shown): (f64, Color, f64),
    ) {
        let label = labels.text_within(text, style, color, (room, self.scale));
        if let Some((_, label)) = label {
            self.put(&label.picture, at, None, shown);
        }
    }

    fn app_icon(
        &mut self,
        labels: &mut Labels,
        app_id: &str,
        (at, size): ((f64, f64), f64),
        icons: &mut Icons,
    ) {
        self.listed(
            labels,
            (app_id, icons.size),
            (at, size),
            &mut icons.patience,
        );
    }

    fn head(&mut self, labels: &mut Labels, home: &Home, places: &Places) {
        let colors = labels.colors;
        if let (Some(place), Some(now)) = (places.clock, &home.now) {
            let size = (place.h - 34.0).round() as u32;
            let (_, time) = labels.steady(&now.time, (size, 500), self.scale);
            let date = labels.text(&now.date, DATE, colors.text, self.scale);
            let date = date.map_or(0.0, |label| label.width);
            // On something of its own, because the wallpaper can have any color.
            let block = Rect {
                w: (time + date + 58.0).min(place.w),
                y: place.y + 4.0,
                h: place.h - 4.0,
                ..place
            };
            self.block(block, [AREA_CORNER; 4], colors.piece);
            let middle = block.y + block.h / 2.0;
            let left = place.x + 22.0;
            self.write_steady(labels, (&now.time, (size, 500)), (left, middle), 1.0);
            let lower = middle + f64::from(size) * 0.35 - 6.0;
            self.write(labels, (&now.date, DATE), (left + time + 14.0, lower), 0.8);
        }
        let half = 24.0;
        for (thing, place, corners, name) in [
            (
                Thing::AllApps,
                places.all_apps,
                [half, 8.0, 8.0, half],
                "All apps",
            ),
            (
                Thing::Categories,
                places.categories,
                [8.0, half, half, 8.0],
                "Categories",
            ),
        ] {
            let is_on = home.by_category == (thing == Thing::Categories);
            let mut color = colors.piece;
            if is_on {
                color = mix(color, colors.active, CHOSEN);
            }
            if home.is_lit(thing) {
                color = mix(color, colors.text, HIGHLIGHT);
            }
            self.block(place, corners, color);
            let at = (place.x + place.w / 2.0, place.y + place.h / 2.0);
            let look = (place.w - 12.0, colors.text, 1.0);
            self.centered(labels, (name, BUTTON), at, look);
        }
        let place = places.search;
        let color = if home.is_lit(Thing::Search) {
            mix(colors.piece, colors.text, HIGHLIGHT)
        } else {
            colors.piece
        };
        self.block(place, [half; 4], color);
        let middle = place.y + place.h / 2.0;
        let label = labels.text("Search", BUTTON, colors.text, self.scale);
        let width = label.as_ref().map_or(0.0, |label| label.width);
        if place.w < width + 60.0 {
            return self.glass((place.x + place.w / 2.0, middle), 1.0, colors.text);
        }
        let left = place.x + (place.w - width - 26.0) / 2.0;
        self.glass((left + 8.0, middle), 1.0, colors.text);
        self.write(labels, ("Search", BUTTON), (left + 26.0, middle), 1.0);
    }

    fn pad(&mut self, labels: &mut Labels, home: &Home, place: Rect) {
        let colors = labels.colors;
        let color = if home.is_lit(Thing::Pad) {
            mix(colors.piece, colors.text, HIGHLIGHT / 2.0)
        } else {
            colors.piece
        };
        self.block(place, [AREA_CORNER; 4], color);
        let hint = home.hint();
        let text = hint
            .as_deref()
            .unwrap_or("Press here and slide to a category");
        let room = (place.w - 70.0, self.scale);
        let Some((_, label)) = labels.text_within(text, NAME, colors.text, room) else {
            return;
        };
        let middle = place.y + place.h / 2.0;
        let left = place.x + (place.w - label.width - 34.0) / 2.0;
        if let Some(fan) = labels.symbol(FAN, 22.0, colors.text, self.scale) {
            self.put(&fan, (left + 11.0, middle), None, FAINT);
        }
        let at = (left + 34.0 + label.width / 2.0, middle);
        self.put(
            &label.picture,
            at,
            None,
            FAINT.max(f64::from(hint.is_some())),
        );
    }

    fn title(&mut self, labels: &mut Labels, home: &Home, title: Title, place: Rect) {
        let colors = labels.colors;
        let middle = place.y + place.h / 2.0;
        let text = match title {
            Title::Pinned => return self.write_title(labels, "Pinned", (place.x + 8.0, middle)),
            Title::Hint => {
                let text = if home.apps.is_empty() {
                    "No apps are installed"
                } else {
                    "Hold an app and drag it here to pin it"
                };
                let at = (place.x + place.w / 2.0, middle - 6.0);
                let look = (place.w - 16.0, colors.text, FAINT);
                return self.centered(labels, (text, NAME), at, look);
            }
            Title::AllApps => "All apps",
            Title::Category(category) => category.name(),
        };
        let line = Rect { h: 1.0, ..place };
        self.block(line, [0.0; 4], mix(colors.piece, colors.outline, 0.6));
        self.write_title(labels, text, (place.x + 8.0, middle));
    }

    fn write_title(&mut self, labels: &mut Labels, text: &str, at: (f64, f64)) {
        self.write(labels, (text, TITLE), at, FAINT);
    }

    fn recents_title(&mut self, labels: &mut Labels, places: &Places) {
        let (area, list) = (places.recents, places.recents_list);
        // Rows that go up go under it.
        let head = Rect {
            h: list.y - area.y,
            ..area
        };
        let color = labels.colors.piece;
        self.block(head, [0.0; 4], color);
        let middle = head.y + head.h / 2.0;
        let (style, look) = ((14, 600), (area.w - 8.0, labels.colors.text, FAINT));
        if area.w < 100.0 {
            let at = (area.x + area.w / 2.0, middle);
            self.centered(labels, ("Recents", style), at, look);
        } else {
            self.write_title(labels, "Recents", (area.x + 20.0, middle));
        }
    }

    fn thing(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        (thing, place): (Thing, Rect),
        icons: &mut Icons,
    ) {
        let colors = labels.colors;
        let is_lit = home.is_lit(thing);
        let light = mix(colors.piece, colors.text, HIGHLIGHT);
        match thing {
            Thing::Recent(index) => {
                if is_lit {
                    self.block(place, [16.0; 4], light);
                }
                let (app, when) = &home.recents[index];
                self.recent(labels, (&home.apps[*app], when), place, icons);
            }
            Thing::PinCategory(category) => {
                let is_pinned = home.pins.contains(&Pin::Category(category));
                let text = if is_pinned {
                    "Unpin category"
                } else {
                    "Pin category"
                };
                if is_lit {
                    let button = Rect {
                        y: place.y + 5.0,
                        h: place.h - 10.0,
                        ..place
                    };
                    self.block(button, [21.0; 4], light);
                }
                let at = (place.x + place.w / 2.0, place.y + place.h / 2.0);
                let look = (place.w - 8.0, colors.active, 1.0);
                self.centered(labels, (text, BUTTON), at, look);
            }
            _ => {
                let app;
                let pin = match thing {
                    Thing::Pin(index) => &home.pins[index],
                    Thing::App(index) => {
                        app = Pin::App(home.apps[index].id.clone());
                        &app
                    }
                    _ => return,
                };
                let is_gone = |carried: &Carried| match (carried.from, thing) {
                    (From::Pin(from), Thing::Pin(index)) => carried.has_moved && from == index,
                    _ => false,
                };
                if home.carried.as_ref().is_some_and(is_gone) {
                    return;
                }
                if is_lit {
                    self.block(place, [TILE_CORNER; 4], light);
                }
                self.tile(labels, home, (pin, place), icons);
            }
        }
    }

    /// An icon with its name below.
    fn tile(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        (pin, place): (&Pin, Rect),
        icons: &mut Icons,
    ) {
        let x = place.x + place.w / 2.0;
        let middle = place.y + (place.h - 32.0) / 2.0 + 4.0;
        self.face(labels, home, (pin, (x, middle)), icons);
        let at = (x, place.y + place.h - 19.0);
        let look = (place.w - 10.0, labels.colors.text, 1.0);
        self.centered(labels, (&home.name_of(pin), NAME), at, look);
    }

    /// Only the icon, or what stands for several apps.
    fn face(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        (pin, (x, y)): (&Pin, (f64, f64)),
        icons: &mut Icons,
    ) {
        let colors = labels.colors;
        let size = icons.size;
        let apps = home.apps_of(pin);
        let id = |app: usize| home.apps[app].id.as_str();
        let raised = mix(colors.piece, colors.text, HIGHLIGHT);
        match pin {
            Pin::App(app) => self.app_icon(labels, app, ((x, y), size), icons),
            Pin::Pair(_) => {
                let (w, h) = (size * 1.4, size + 6.0);
                for (index, app) in apps.iter().enumerate() {
                    let half = Rect {
                        x: x - w - 1.5 + index as f64 * (w + 3.0),
                        y: y - h / 2.0,
                        w,
                        h,
                    };
                    let corners = match index {
                        0 => [h / 2.0, 6.0, 6.0, h / 2.0],
                        _ => [6.0, h / 2.0, h / 2.0, 6.0],
                    };
                    self.block(half, corners, raised);
                    let at = (half.x + w / 2.0, y);
                    self.app_icon(labels, id(*app), (at, size * 0.75), icons);
                }
            }
            Pin::Group { .. } | Pin::Category(_) => {
                let whole = size + 4.0;
                let block = Rect {
                    x: x - whole / 2.0,
                    y: y - whole / 2.0,
                    w: whole,
                    h: whole,
                };
                self.block(block, [16.0; 4], raised);
                let step = TINY * size / 48.0;
                for (index, app) in apps.iter().take(4).enumerate() {
                    let (column, row) = ((index % 2) as f64, (index / 2) as f64);
                    let apart = step + 2.0;
                    let at = (x + (column - 0.5) * apart, y + (row - 0.5) * apart);
                    self.app_icon(labels, id(*app), (at, step), icons);
                }
            }
        }
    }

    fn recent(
        &mut self,
        labels: &mut Labels,
        (app, when): (&tapdraw::App, &str),
        place: Rect,
        icons: &mut Icons,
    ) {
        let colors = labels.colors;
        let middle = place.y + place.h / 2.0;
        if place.w < 100.0 {
            let at = (place.x + place.w / 2.0, middle);
            return self.app_icon(labels, &app.id, (at, SMALL), icons);
        }
        let at = (place.x + 10.0 + SMALL / 2.0, middle);
        self.app_icon(labels, &app.id, (at, SMALL), icons);
        let left = place.x + SMALL + 22.0;
        let mut right = place.right() - 10.0;
        // The time only shows where there is enough room.
        if place.w > 220.0 {
            if let Some(label) = labels.text(when, (14, 500), colors.text, self.scale) {
                let at = (right - label.width / 2.0, middle);
                self.put(&label.picture, at, None, FAINT);
                right -= label.width + 10.0;
            }
        }
        let name = tapdraw::tidy(&app.name);
        let room = (right - left, self.scale);
        if let Some((_, label)) = labels.text_within(&name, NAME, colors.text, room) {
            let at = (left + label.width / 2.0, middle);
            self.put(&label.picture, at, None, 1.0);
        }
    }

    fn popup(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        (popup, places): (&Popup, &Places),
        icons: &mut Icons,
    ) {
        let Some(place) = places.popup else { return };
        let colors = labels.colors;
        let (width, height) = home.size();
        let all = Rect {
            x: 0.0,
            y: 0.0,
            w: width,
            h: height,
        };
        let mut path = PathBuilder::new();
        add_rounded(&mut path, all, [0.0; 4]);
        self.fill(path.finish(), ink([0; 3], 0.4));
        let raised = mix(colors.piece, colors.text, 0.06);
        self.block(place, [24.0; 4], raised);
        let light = mix(raised, colors.text, HIGHLIGHT);
        for (thing, place) in &places.popup_things {
            let is_lit = home.is_lit(*thing);
            let middle = place.y + place.h / 2.0;
            match (popup, thing) {
                (Popup::Menu(choices), Thing::Choice(index)) => {
                    if is_lit {
                        self.block(*place, [16.0; 4], light);
                    }
                    let name = choices[*index].name();
                    self.write(labels, (name, BUTTON), (place.x + 16.0, middle), 1.0);
                }
                (Popup::Group { pin, name }, Thing::GroupName) => {
                    let can_change = matches!(home.pins[*pin], Pin::Group { .. });
                    if name.is_some() || (is_lit && can_change) {
                        self.block(*place, [14.0; 4], light);
                    }
                    let old = home.name_of(&home.pins[*pin]);
                    let text = name.as_deref().unwrap_or(&old);
                    let left = place.x + 12.0;
                    let room = (place.w - 34.0, self.scale);
                    let label = labels.text_within(text.trim_end(), GROUP_NAME, colors.text, room);
                    let mut end = left;
                    if let Some((_, label)) = label {
                        let at = (left + label.width / 2.0, middle);
                        self.put(&label.picture, at, None, 1.0);
                        end += label.width;
                    }
                    if name.is_some() {
                        let spaces = text.len() - text.trim_end().len();
                        let at = (end + 2.0 + spaces as f64 * 6.0, middle);
                        self.caret(colors.active, at);
                    }
                }
                (Popup::Group { pin, .. }, Thing::Member(index)) => {
                    let Some(app) = home.members(*pin).get(*index).copied() else {
                        continue;
                    };
                    if is_lit {
                        self.block(*place, [TILE_CORNER; 4], light);
                    }
                    let app = Pin::App(home.apps[app].id.clone());
                    self.tile(labels, home, (&app, *place), icons);
                }
                _ => {}
            }
        }
    }

    /// What a finger has picked up, and what letting go would do.
    fn carried(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        (carried, places): (&Carried, &Places),
        icons: &mut Icons,
    ) {
        let colors = labels.colors;
        let find = |index: usize| {
            let mut things = places.things.iter();
            things.find(|(thing, _)| *thing == Thing::Pin(index))
        };
        let mark = |x: f64, place: &Rect| Rect {
            x: x - 2.0,
            y: place.y + 12.0,
            w: 4.0,
            h: place.h - 24.0,
        };
        match carried.drop {
            Some(Drop::At(index)) => {
                let before = find(index).map(|(_, place)| mark(place.x - 3.0, place));
                let after = || {
                    let (_, place) = find(index.checked_sub(1)?)?;
                    Some(mark(place.right() + 3.0, place))
                };
                // At the end of a row, the finger is nearer to the one before.
                let marks = [before, after()].into_iter().flatten();
                let far = |mark: &Rect| {
                    let (x, y) = (mark.x, mark.y + mark.h / 2.0);
                    (x - carried.at.0).hypot(y - carried.at.1)
                };
                if let Some(mark) = marks.min_by(|a, b| far(a).total_cmp(&far(b))) {
                    self.block(mark, [2.0; 4], colors.active);
                }
            }
            Some(Drop::Into(index)) => {
                if let Some((_, place)) = find(index) {
                    self.offer(labels, *place, &[("Add", true)]);
                }
            }
            Some(drop @ (Drop::Group(index) | Drop::Pair(index))) => {
                if let Some((_, place)) = find(index) {
                    let is_pair = drop == Drop::Pair(index);
                    self.offer(labels, *place, &[("Group", !is_pair), ("Pair", is_pair)]);
                }
            }
            Some(Drop::Unpin) | None => {}
        }
        // Above the finger, which would hide it. Before it moves, it only gets larger there.
        let is_pair = matches!(carried.pin, Pin::Pair(_));
        let (w, h) = (
            icons.size * if is_pair { 3.4 } else { 1.0 } + 28.0,
            icons.size + 24.0,
        );
        let above = if carried.has_moved {
            h / 2.0 + home.sizes().cell
        } else {
            h / 2.0 + 20.0
        };
        let (width, _) = home.size();
        let x = carried.at.0.clamp(w / 2.0, (width - w / 2.0).max(w / 2.0));
        let y = (carried.at.1 - above).max(h / 2.0);
        let block = Rect {
            x: x - w / 2.0,
            y: y - h / 2.0,
            w,
            h,
        };
        self.block(block, [24.0; 4], mix(colors.piece, colors.text, 0.2));
        self.face(labels, home, (&carried.pin, (x, y)), icons);
    }

    /// What can be done with an app on another one, from the top to the bottom.
    fn offer(&mut self, labels: &mut Labels, place: Rect, offers: &[(&str, bool)]) {
        let colors = labels.colors;
        self.block(place, [TILE_CORNER; 4], colors.piece);
        let h = place.h / offers.len() as f64;
        for (index, (name, is_it)) in offers.iter().enumerate() {
            let part = Rect {
                y: place.y + index as f64 * h,
                h: h - 1.0,
                ..place
            };
            let (color, text) = if *is_it {
                (colors.active, colors.active_text)
            } else {
                (mix(colors.piece, colors.active, CHOSEN), colors.text)
            };
            self.block(part, [TILE_CORNER; 4], color);
            let at = (part.x + part.w / 2.0, part.y + part.h / 2.0);
            self.centered(labels, (name, BUTTON), at, (part.w - 8.0, text, 1.0));
        }
    }

    /// It takes the place of everything else, so that only the way to the app shows.
    fn fan(&mut self, labels: &mut Labels, home: &Home, fan: &Fan, icons: &mut Icons) {
        let colors = labels.colors;
        // The text is as light or dark as the colors need, and so is this.
        self.pixels.fill(ink(behind(labels), SHADE));
        let mut path = PathBuilder::new();
        for (index, (x, y)) in fan.trail.iter().enumerate() {
            match index {
                0 => path.move_to(*x as f32, *y as f32),
                _ => path.line_to(*x as f32, *y as f32),
            }
        }
        self.stroke(path.finish(), LINE, ink(colors.active, 0.6));
        self.dot(fan.start, 13.0, colors.active);
        for (index, ray) in fan.categories.iter().enumerate() {
            let is_chosen = fan.chosen == Some(index);
            if fan.chosen.is_some() && !is_chosen {
                continue;
            }
            let is_hot = !is_chosen && fan.hot == Some(index);
            let (color, text) = match (is_chosen, is_hot) {
                (true, _) => (mix(colors.piece, colors.active, CHOSEN), colors.text),
                (_, true) => (colors.active, colors.active_text),
                _ => (colors.piece, colors.text),
            };
            let size = fan.size * if is_hot { 1.16 } else { 1.0 };
            self.dot(ray.at, size / 2.0, color);
            let symbol = labels.symbol(symbol(ray.what), size * 0.42, text, self.scale);
            if let Some(symbol) = symbol {
                self.put(&symbol, ray.at, None, 1.0);
            }
        }
        for (index, ray) in fan.categories.iter().enumerate() {
            if fan.chosen.is_none_or(|chosen| chosen == index) {
                // Above an open one, there are apps.
                let is_beside = fan.chosen.is_none();
                let place = (ray.at, fan.size / 2.0, is_beside.then_some(ray.angle));
                self.ray_name(labels, home, (ray.what.name(), fan.size * 1.5), place);
            }
        }
        for ray in &fan.apps {
            let is_it = fan.pick == Some(ray.what);
            let size = fan.app_room.min(60.0) * if is_it { 1.16 } else { 1.0 };
            let color = if is_it { colors.active } else { colors.piece };
            self.dot(ray.at, size / 2.0, color);
            let app = &home.apps[ray.what];
            self.app_icon(labels, &app.id, (ray.at, size * 0.62), icons);
        }
        let is_one_row = fan.is_one_row();
        for ray in &fan.apps {
            let is_it = fan.pick == Some(ray.what);
            let name = tapdraw::tidy(&home.apps[ray.what].name);
            // The one in question shows its whole name.
            let room = if is_it { 260.0 } else { fan.app_room + 6.0 };
            let radius = fan.app_room.min(60.0) / 2.0;
            let place = (ray.at, radius, is_one_row.then_some(ray.angle));
            self.ray_name(labels, home, (&name, room), place);
        }
    }

    /// The name of something on the fan: below it, or beside it where the next one is below.
    fn ray_name(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        (name, room): (&str, f64),
        ((x, y), radius, angle): ((f64, f64), f64, Option<f64>),
    ) {
        /// How far to the side something is until its name goes there, too.
        const STEEP: f64 = 0.45;
        let color = labels.colors.text;
        let to_side = angle.map_or(0.0, f64::cos);
        let wide = room.max(140.0);
        if to_side.abs() > STEEP {
            let label = labels.text_within(name, RAY, color, (wide, self.scale));
            let Some((_, label)) = label else { return };
            let away = radius * 1.16 + 8.0 + label.width / 2.0;
            let middle = x + away * to_side.signum();
            let end = middle + label.width / 2.0 * to_side.signum();
            if (4.0..home.size().0 - 4.0).contains(&end) {
                return self.put(&label.picture, (middle, y), None, 1.0);
            }
        }
        let at = (x, y + radius * 1.1 + 12.0);
        self.centered(labels, (name, RAY), at, (room, color, 1.0));
    }

    fn dot(&mut self, (x, y): (f64, f64), radius: f64, color: Color) {
        let mut path = PathBuilder::new();
        path.push_circle(x as f32, y as f32, radius as f32);
        self.fill(path.finish(), ink(color, 1.0));
    }
}
