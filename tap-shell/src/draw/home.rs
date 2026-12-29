//! Draws Home: its rearrangeable widget grid (Clock, Weather, Search, Fan, Buttons, and Apps
//! containers in icon or list view), Edit mode overlays, popups, and the radial fan.

use std::time::Duration;

use tapdraw::tiny_skia::PathBuilder;

use super::{add_rounded, behind, finder::PATIENCE, ink, mix, Canvas, Labels, Style, HIGHLIGHT};
use crate::{
    bands::Row,
    config::Color,
    home::{
        ButtonAction, Carried, CarryOrigin, Category, Drop, DropTarget, EditDrag, Fan, From, Home,
        ListLayout, Pin, Places, Popup, Thing, Title, ViewMode, What, WidgetKind,
    },
    map::Rect,
    weather::{Sky, WeatherState},
};

const NAME: Style = (15, 500);
const TITLE: Style = (14, 600);
const BUTTON: Style = (14, 600);
const RAY: Style = (14, 600);
const GROUP_NAME: Style = (22, 500);
const DATE: Style = (16, 500);
const WEATHER_TEMP: Style = (28, 600);
const WEATHER_SUB: Style = (13, 500);
const FAINT: f64 = 0.7;

const AREA_CORNER: f64 = 24.0;
const TILE_CORNER: f64 = 16.0;
const CHOSEN: f64 = 0.32;
const SHADE: f64 = 0.86;
const SMALL: f64 = 32.0;
const TINY: f64 = 19.0;
const LINE: f64 = 5.0;

const FAN: &str = "M12 20L4 12M12 20V7M12 20l8-8M4 9h.01M12 4h.01M20 9h.01";
const GEAR: &str =
    "M12 9a3 3 0 100 6 3 3 0 000-6M10.5 3h3l.5 2.6 2 1.2 2.5-.9 1.5 2.6-2 1.7v2.4l2 1.7-1.5 2.6\
     -2.5-.9-2 1.2-.5 2.6h-3l-.5-2.6-2-1.2-2.5.9L4 14.3l2-1.7v-2.4L4 8.5l1.5-2.6 2.5.9 2-1.2z";
const SLIDERS: &str = "M4 7h10M18 7h2M4 17h2M10 17h10M16 5v4M8 15v4";
const POWER: &str = "M12 3v8M6.5 6.8a8 8 0 1011 0";
const LOCK: &str = "M7 11V8a5 5 0 0110 0v3M5 11h14v10H5z";
const KEYBOARD: &str = "M3 6h18v12H3zM7 10h.01M11 10h.01M15 10h.01M7 14h10";
const ROTATE: &str = "M4 12a8 8 0 0114-5l2 2M20 4v5h-5M20 12a8 8 0 01-14 5l-2-2M4 20v-5h5";
const GLOBE: &str =
    "M12 3a9 9 0 100 18 9 9 0 000-18M3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18";
const PENCIL: &str = "M4 20l1-5L16 4l4 4L9 19z";
const TERMINAL: &str = "M4 17l6-5-6-5M12 19h8";
const CLOSE: &str = "M7 7l10 10M17 7L7 17";
const RESIZE: &str = "M14 20h6v-6M20 20l-7-7M9 20H4M20 9V4";

const WEATHER_SUN: &str =
    "M12 8a4 4 0 100 8 4 4 0 000-8M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1 1M18 18l1 1M19 5l-1 1M6 18l-1 1";
const WEATHER_CLOUD: &str = "M7 18h10a4 4 0 000-8 5 5 0 00-9.6-1.4A3.5 3.5 0 007 18z";
const WEATHER_PARTLY: &str =
    "M8 19h9a3.5 3.5 0 000-7 4.2 4.2 0 00-7.8-1.4A3 3 0 008 19zM6 8a3 3 0 014.4-2.6M3 10h1.5M6 3v1.5";
const WEATHER_FOG: &str = "M4 10h16M6 14h12M4 18h14";
const WEATHER_RAIN: &str =
    "M7 14h10a3.5 3.5 0 000-7 4.5 4.5 0 00-8.6-1.2A3 3 0 007 14zM8 17l-1 3M12 17l-1 3M16 17l-1 3";
const WEATHER_SNOW: &str =
    "M7 14h10a3.5 3.5 0 000-7 4.5 4.5 0 00-8.6-1.2A3 3 0 007 14zM8 18h.01M12 19h.01M16 18h.01";
const WEATHER_STORM: &str =
    "M7 13h10a3.5 3.5 0 000-7 4.5 4.5 0 00-8.6-1.2A3 3 0 007 13zM13 13l-2 4h3l-2 4";

fn symbol(category: Category) -> &'static str {
    match category {
        Category::Internet => GLOBE,
        Category::Office => "M6 3h8l4 4v14H6zM14 3v4h4",
        Category::Media => {
            "M9 18V6l10-2v12M9 18a2.5 2.5 0 11-5 0 2.5 2.5 0 015 0M19 16a2.5 2.5 0 11-5 0 2.5 2.5 0 015 0"
        }
        Category::Graphics => PENCIL,
        Category::Games => {
            "M7 8h10a4 4 0 014 5l-1 4c-1 2-3 1-4-1l-1-2H9l-1 2c-1 2-3 3-4 1l-1-4a4 4 0 014-5M8 10v3M6.5 11.5h3M16 11.5h.01"
        }
        Category::Development => "M8 7l-5 5 5 5M16 7l5 5-5 5M13.5 5l-3 14",
        Category::Education => "M12 6v14M12 6c-2-1.5-5-2-9-2v14c4 0 7 .5 9 2M12 6c2-1.5 5-2 9-2v14c-4 0-7 .5-9 2",
        Category::System => SLIDERS,
        Category::Utilities => {
            "M6 3h12v18H6zM9 7h6M9 12h.01M12 12h.01M15 12h.01M9 16h.01M12 16h.01M15 16h.01"
        }
        Category::Other => "M5 5h5v5H5zM14 5h5v5h-5zM5 14h5v5H5zM14 14h5v5h-5z",
    }
}

fn button_symbol(action: &ButtonAction) -> &'static str {
    match action {
        ButtonAction::Settings => GEAR,
        ButtonAction::ControlPanel => SLIDERS,
        ButtonAction::PowerMenu => POWER,
        ButtonAction::Lock => LOCK,
        ButtonAction::Keyboard => KEYBOARD,
        ButtonAction::RotationLock => ROTATE,
        ButtonAction::Browser => GLOBE,
        ButtonAction::Edit => PENCIL,
        ButtonAction::Command { .. } => TERMINAL,
    }
}

fn weather_symbol(sky: Sky) -> &'static str {
    match sky {
        Sky::Clear => WEATHER_SUN,
        Sky::PartlyCloudy => WEATHER_PARTLY,
        Sky::Cloudy => WEATHER_CLOUD,
        Sky::Fog => WEATHER_FOG,
        Sky::Rain => WEATHER_RAIN,
        Sky::Snow => WEATHER_SNOW,
        Sky::Storm => WEATHER_STORM,
    }
}

struct Icons {
    size: f64,
    patience: Option<Duration>,
}

impl Canvas {
    /// Draw rows of an Apps container list on a band canvas starting `top` down that list.
    pub fn rows(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        list: &ListLayout,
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
                What::Thing(thing) => {
                    self.list_thing(labels, home, (thing, place), list.view, &mut icons);
                }
            }
        }
        *patience = icons.patience;
        patience.is_some()
    }

    /// Draw Home on the base surface. When `home.is_covered()`, Apps container rows are drawn
    /// directly here instead of on band subsurfaces.
    pub fn home(&mut self, labels: &mut Labels, home: &Home, places: &Places) -> bool {
        let mut icons = Icons {
            size: home.sizes().icon,
            patience: Some(PATIENCE),
        };
        if let Some(fan) = &home.fan {
            self.fan(labels, home, fan, &mut icons);
            return icons.patience.is_some();
        }
        let colors = labels.colors;

        if home.editing {
            if let Some(grid) = places.grid {
                self.grid_guides(labels, grid);
            }
            if let Some(bar) = places.edit_bar {
                self.edit_bar(labels, home, bar);
            }
        }

        let is_covered = home.is_covered();
        for placed in &places.widgets {
            let Some(widget) = home.layout.widget(placed.id) else {
                continue;
            };
            let place = placed.place;
            match &widget.kind {
                WidgetKind::Clock => self.clock_widget(labels, home, place),
                WidgetKind::Weather => self.weather_widget(labels, home, place),
                WidgetKind::Search => self.search_widget(labels, home, place),
                WidgetKind::Fan => self.pad(labels, home, place),
                WidgetKind::Button { action } => {
                    self.button_widget(labels, home, widget.id, action, place)
                }
                WidgetKind::Apps { source, view } => {
                    self.block(place, [AREA_CORNER; 4], colors.piece);
                    if let Some(list) = places.list(widget.id) {
                        self.list_header(labels, home, list, *source);
                        if is_covered {
                            for (wid, title, rect) in &places.list_titles {
                                if *wid == widget.id
                                    && rect.y >= list.list.y
                                    && rect.y + rect.h <= list.list.y + list.list.h + 1.0
                                {
                                    self.title(labels, home, *title, *rect);
                                }
                            }
                            for (wid, thing, rect) in &places.list_things {
                                if *wid == widget.id
                                    && rect.y >= list.header.y
                                    && rect.y + rect.h <= list.list.y + list.list.h + 1.0
                                {
                                    let is_hdr_btn = list
                                        .header_button
                                        .is_some_and(|(cat, _)| *thing == Thing::PinCategory(cat));
                                    if !is_hdr_btn {
                                        self.list_thing(
                                            labels,
                                            home,
                                            (*thing, *rect),
                                            *view,
                                            &mut icons,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if home.editing {
                self.edit_overlay(labels, home, placed, &widget.kind);
            }
        }

        if let (Some(drag), Some(grid)) = (home.edit_drag, places.grid) {
            let preview = match drag {
                EditDrag::Move { target, span, .. } => {
                    grid.cell_rect(target.0, target.1, span.0, span.1)
                }
                EditDrag::Resize {
                    origin,
                    target_span,
                    ..
                } => grid.cell_rect(origin.0, origin.1, target_span.0, target_span.1),
            };
            self.stroke_rect(preview, AREA_CORNER, 3.0, colors.active);
            let mut path = PathBuilder::new();
            add_rounded(&mut path, preview, [AREA_CORNER; 4]);
            self.fill_over(path.finish(), ink(colors.active, 0.16));
        }

        if let Some(popup) = home.popup() {
            self.popup(labels, home, (popup, places), &mut icons);
        }
        if let Some(carried) = &home.carried {
            self.carried(labels, home, (carried, places), &mut icons);
        }
        icons.patience.is_some()
    }

    fn stroke_rect(&mut self, place: Rect, corner: f64, width: f64, color: Color) {
        let mut path = PathBuilder::new();
        add_rounded(&mut path, place, [corner; 4]);
        self.stroke(path.finish(), width, ink(color, 1.0));
    }

    fn grid_guides(&mut self, labels: &mut Labels, grid: crate::home::GridMetrics) {
        let guide = ink(labels.colors.outline, 0.22);
        for row in 0..grid.rows {
            for col in 0..crate::home::GRID_COLS {
                let r = grid.cell_rect(col, row, 1, 1);
                let mut path = PathBuilder::new();
                add_rounded(&mut path, r, [10.0; 4]);
                self.stroke(path.finish(), 1.0, guide);
            }
        }
    }

    fn edit_bar(&mut self, labels: &mut Labels, home: &Home, bar: crate::home::EditBar) {
        let colors = labels.colors;
        self.block(
            bar.bar,
            [AREA_CORNER; 4],
            mix(colors.piece, colors.text, 0.08),
        );
        for (thing, rect, text, is_accent) in [
            (Thing::EditAdd, bar.add, "+ Add widget", false),
            (Thing::EditReset, bar.reset, "Reset", false),
            (Thing::EditDone, bar.done, "Done", true),
        ] {
            let mut bg = if is_accent {
                colors.active
            } else {
                mix(colors.piece, colors.text, HIGHLIGHT)
            };
            let fg = if is_accent {
                colors.active_text
            } else {
                colors.text
            };
            if home.is_lit(thing) {
                bg = mix(bg, colors.text, HIGHLIGHT);
            }
            self.block(rect, [rect.h / 2.0; 4], bg);
            let at = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
            self.centered(labels, (text, BUTTON), at, (rect.w - 10.0, fg, 1.0));
        }
    }

    fn edit_overlay(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        placed: &crate::home::PlacedWidget,
        kind: &WidgetKind,
    ) {
        let colors = labels.colors;
        let is_lit = home.is_lit(Thing::Widget(placed.id));
        let border = if is_lit {
            colors.active
        } else {
            mix(colors.outline, colors.active, 0.45)
        };
        self.stroke_rect(placed.place, AREA_CORNER, 2.0, border);
        let mut shade = PathBuilder::new();
        add_rounded(&mut shade, placed.place, [AREA_CORNER; 4]);
        self.fill_over(shade.finish(), ink(behind(labels), 0.25));

        if let Some(toggle) = placed.view_toggle {
            let label = match kind {
                WidgetKind::Apps { view, .. } => view.label(),
                _ => "",
            };
            let mut bg = mix(colors.piece, colors.active, 0.35);
            if home.is_lit(Thing::WidgetView(placed.id)) {
                bg = mix(bg, colors.text, HIGHLIGHT);
            }
            self.block(toggle, [toggle.h / 2.0; 4], bg);
            let at = (toggle.x + toggle.w / 2.0, toggle.y + toggle.h / 2.0);
            self.centered(
                labels,
                (label, (12, 600)),
                at,
                (toggle.w - 6.0, colors.text, 1.0),
            );
        }

        if let Some(remove) = placed.remove {
            let mut bg = mix(colors.piece, colors.text, 0.22);
            if home.is_lit(Thing::WidgetRemove(placed.id)) {
                bg = colors.active;
            }
            self.block(remove, [remove.h / 2.0; 4], bg);
            let at = (remove.x + remove.w / 2.0, remove.y + remove.h / 2.0);
            if let Some(icon) = labels.symbol(CLOSE, remove.h * 0.52, colors.text, self.scale) {
                self.put(&icon, at, None, 1.0);
            }
        }

        if let Some(resize) = placed.resize {
            let mut bg = mix(colors.piece, colors.text, 0.16);
            if home.is_lit(Thing::WidgetResize(placed.id)) {
                bg = colors.active;
            }
            self.block(resize, [8.0, 8.0, AREA_CORNER * 0.65, 8.0], bg);
            let at = (resize.x + resize.w / 2.0, resize.y + resize.h / 2.0);
            if let Some(icon) = labels.symbol(RESIZE, resize.h * 0.55, colors.text, self.scale) {
                self.put(&icon, at, None, 1.0);
            }
        }
    }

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

    fn clock_widget(&mut self, labels: &mut Labels, home: &Home, place: Rect) {
        let colors = labels.colors;
        self.block(place, [AREA_CORNER; 4], colors.piece);
        let Some(now) = &home.now else {
            let at = (place.x + place.w / 2.0, place.y + place.h / 2.0);
            return self.centered(
                labels,
                ("--:--", (36, 500)),
                at,
                (place.w - 16.0, colors.text, FAINT),
            );
        };
        let size = (place.h * 0.52)
            .min(place.w * 0.22)
            .round()
            .clamp(20.0, 68.0) as u32;
        let middle = place.y + place.h / 2.0;
        let (_, time_w) = labels.steady(&now.time, (size, 500), self.scale);
        let date_label = labels.text(&now.date, DATE, colors.text, self.scale);
        let date_w = date_label.map_or(0.0, |l| l.width);

        if place.w >= time_w + date_w + 56.0 && place.h >= 60.0 {
            let left = place.x + 22.0;
            self.write_steady(labels, (&now.time, (size, 500)), (left, middle), 1.0);
            let lower = middle + f64::from(size) * 0.12;
            self.write(
                labels,
                (&now.date, DATE),
                (left + time_w + 14.0, lower),
                0.8,
            );
            if place.w > time_w + date_w + 130.0 {
                self.battery(labels, (place.right() - 18.0, middle), now, 0.8);
            }
        } else {
            let at = (
                place.x + place.w / 2.0,
                middle - if place.h >= 72.0 { 10.0 } else { 0.0 },
            );
            self.write_steady(
                labels,
                (&now.time, (size, 500)),
                (at.0 - time_w / 2.0, at.1),
                1.0,
            );
            if place.h >= 72.0 {
                let d_at = (place.x + place.w / 2.0, at.1 + f64::from(size) * 0.55 + 8.0);
                self.centered(
                    labels,
                    (&now.date, (13, 500)),
                    d_at,
                    (place.w - 16.0, colors.text, FAINT),
                );
            }
        }
    }

    fn weather_widget(&mut self, labels: &mut Labels, home: &Home, place: Rect) {
        let colors = labels.colors;
        let color = if home.is_lit(Thing::Weather) && !home.editing {
            mix(colors.piece, colors.text, HIGHLIGHT)
        } else {
            colors.piece
        };
        self.block(place, [AREA_CORNER; 4], color);
        let middle = place.y + place.h / 2.0;
        let (sky, temp_text, detail, place_text) = match &home.weather {
            WeatherState::Idle => (
                Sky::PartlyCloudy,
                "--°".into(),
                "Weather".into(),
                String::new(),
            ),
            WeatherState::Loading => (Sky::Cloudy, "--°".into(), "Loading…".into(), String::new()),
            WeatherState::Error(msg) => (Sky::Cloudy, "--°".into(), (*msg).into(), String::new()),
            WeatherState::Ready(w) => {
                let temp = format!("{:.0}°{}", w.temp.round(), w.unit);
                let sub = match (w.high, w.low) {
                    (Some(hi), Some(lo)) if place.w >= 170.0 => {
                        format!("{}  H:{:.0}° L:{:.0}°", w.condition, hi.round(), lo.round())
                    }
                    _ => w.condition.to_string(),
                };
                (w.sky, temp, sub, w.place.clone())
            }
        };

        let icon_sz = (place.h * 0.34).min(place.w * 0.28).clamp(20.0, 42.0);
        let icon = labels.symbol(weather_symbol(sky), icon_sz, colors.active, self.scale);
        if place.w < 120.0 {
            let at = (
                place.x + place.w / 2.0,
                middle - if place.h >= 72.0 { 12.0 } else { 0.0 },
            );
            if let Some(icon) = icon {
                self.put(&icon, at, None, 1.0);
            }
            if place.h >= 60.0 {
                let t_at = (place.x + place.w / 2.0, middle + 16.0);
                self.centered(
                    labels,
                    (&temp_text, (16, 600)),
                    t_at,
                    (place.w - 10.0, colors.text, 1.0),
                );
            }
            return;
        }
        let icon_x = place.x + 18.0 + icon_sz / 2.0;
        if let Some(icon) = icon {
            self.put(&icon, (icon_x, middle), None, 1.0);
        }
        let text_x = place.x + 28.0 + icon_sz;
        let room = (place.right() - text_x - 12.0).max(20.0);
        let temp_y = if place.h >= 82.0 {
            middle - 12.0
        } else {
            middle
        };
        let temp_style = if place.h < 70.0 {
            (20, 600)
        } else {
            WEATHER_TEMP
        };
        let label = labels.text_within(&temp_text, temp_style, colors.text, (room, self.scale));
        if let Some((_, l)) = label {
            self.put(&l.picture, (text_x + l.width / 2.0, temp_y), None, 1.0);
        }
        if place.h >= 82.0 {
            let sub_y = middle + 14.0;
            let sub = labels.text_within(&detail, WEATHER_SUB, colors.text, (room, self.scale));
            if let Some((_, l)) = sub {
                self.put(&l.picture, (text_x + l.width / 2.0, sub_y), None, FAINT);
            }
            if !place_text.is_empty() && place.h >= 112.0 {
                let city_y = middle + 32.0;
                let city =
                    labels.text_within(&place_text, (12, 500), colors.text, (room, self.scale));
                if let Some((_, l)) = city {
                    self.put(&l.picture, (text_x + l.width / 2.0, city_y), None, FAINT);
                }
            }
        }
    }

    fn search_widget(&mut self, labels: &mut Labels, home: &Home, place: Rect) {
        let colors = labels.colors;
        let color = if home.is_lit(Thing::Search) && !home.editing {
            mix(colors.piece, colors.text, HIGHLIGHT)
        } else {
            colors.piece
        };
        self.block(place, [place.h.min(48.0) / 2.0; 4], color);
        let middle = place.y + place.h / 2.0;
        let label = labels.text("Search", BUTTON, colors.text, self.scale);
        let width = label.as_ref().map_or(0.0, |l| l.width);
        if place.w < width + 54.0 {
            return self.magnifier((place.x + place.w / 2.0, middle), 1.0, colors.text);
        }
        let left = place.x + (place.w - width - 26.0) / 2.0;
        self.magnifier((left + 8.0, middle), 1.0, colors.text);
        self.write(labels, ("Search", BUTTON), (left + 26.0, middle), 1.0);
    }

    fn button_widget(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        id: u32,
        action: &ButtonAction,
        place: Rect,
    ) {
        let colors = labels.colors;
        let is_active = *action == ButtonAction::Edit && home.editing;
        let mut color = if is_active {
            mix(colors.piece, colors.active, CHOSEN)
        } else {
            colors.piece
        };
        if home.is_lit(Thing::Button(id)) && !home.editing {
            color = mix(color, colors.text, HIGHLIGHT);
        }
        self.block(place, [place.h.min(48.0) / 2.0; 4], color);
        let middle = place.y + place.h / 2.0;
        let text = if is_active { "Done" } else { action.label() };
        let sym = button_symbol(action);
        let label = labels.text(text, BUTTON, colors.text, self.scale);
        let width = label.as_ref().map_or(0.0, |l| l.width);
        if place.w < width + 48.0 {
            if let Some(icon) = labels.symbol(sym, 20.0, colors.text, self.scale) {
                self.put(&icon, (place.x + place.w / 2.0, middle), None, 1.0);
            }
            return;
        }
        let left = place.x + (place.w - width - 28.0) / 2.0;
        if let Some(icon) = labels.symbol(sym, 20.0, colors.text, self.scale) {
            self.put(&icon, (left + 10.0, middle), None, 1.0);
        }
        self.write(labels, (text, BUTTON), (left + 28.0, middle), 1.0);
    }

    fn pad(&mut self, labels: &mut Labels, home: &Home, place: Rect) {
        let colors = labels.colors;
        let color = if home.is_lit(Thing::Pad) && !home.editing {
            mix(colors.piece, colors.text, HIGHLIGHT / 2.0)
        } else {
            colors.piece
        };
        self.block(place, [AREA_CORNER; 4], color);
        let hint = home.hint();
        let text = hint
            .as_deref()
            .unwrap_or("Press here and slide to a category");
        let room = (place.w - 64.0, self.scale);
        let middle = place.y + place.h / 2.0;
        if place.w < 140.0 {
            if let Some(fan) = labels.symbol(FAN, 22.0, colors.text, self.scale) {
                self.put(&fan, (place.x + place.w / 2.0, middle), None, FAINT);
            }
            return;
        }
        let Some((_, label)) = labels.text_within(text, NAME, colors.text, room) else {
            return;
        };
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

    fn list_header(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        list: &ListLayout,
        source: crate::home::AppsSource,
    ) {
        let colors = labels.colors;
        let header = list.header;
        let middle = header.y + header.h / 2.0;
        let title = source.label();
        let max_w = if let Some((_, btn)) = list.header_button {
            (btn.x - header.x - 20.0).max(20.0)
        } else {
            (header.w - 28.0).max(20.0)
        };
        if header.w < 100.0 {
            self.centered(
                labels,
                (title, (13, 600)),
                (header.x + header.w / 2.0, middle),
                (header.w - 8.0, colors.text, FAINT),
            );
        } else {
            let label = labels.text_within(title, TITLE, colors.text, (max_w, self.scale));
            if let Some((_, l)) = label {
                self.put(
                    &l.picture,
                    (header.x + 16.0 + l.width / 2.0, middle),
                    None,
                    FAINT,
                );
            }
        }
        if let Some((cat, btn)) = list.header_button {
            let is_pinned = home.pins.contains(&Pin::Category(cat));
            let text = if is_pinned { "Unpin" } else { "Pin category" };
            if home.is_lit(Thing::PinCategory(cat)) && !home.editing {
                self.block(
                    btn,
                    [btn.h / 2.0; 4],
                    mix(colors.piece, colors.text, HIGHLIGHT),
                );
            }
            let at = (btn.x + btn.w / 2.0, btn.y + btn.h / 2.0);
            self.centered(
                labels,
                (text, (13, 600)),
                at,
                (btn.w - 8.0, colors.active, 1.0),
            );
        }
    }

    fn title(&mut self, labels: &mut Labels, home: &Home, title: Title, place: Rect) {
        let colors = labels.colors;
        let middle = place.y + place.h / 2.0;
        let text = match title {
            Title::Hint => {
                let text = if home.apps.is_empty() {
                    "No apps installed"
                } else {
                    "Hold an app and drag it here to pin it"
                };
                let at = (place.x + place.w / 2.0, middle);
                return self.centered(
                    labels,
                    (text, NAME),
                    at,
                    (place.w - 16.0, colors.text, FAINT),
                );
            }
            Title::Empty => {
                let at = (place.x + place.w / 2.0, middle);
                return self.centered(
                    labels,
                    ("No apps", NAME),
                    at,
                    (place.w - 16.0, colors.text, FAINT),
                );
            }
            Title::Category(category) => category.name(),
        };
        let line = Rect { h: 1.0, ..place };
        self.block(line, [0.0; 4], mix(colors.piece, colors.outline, 0.5));
        self.write(labels, (text, TITLE), (place.x + 8.0, middle), FAINT);
    }

    fn list_thing(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        (thing, place): (Thing, Rect),
        view: ViewMode,
        icons: &mut Icons,
    ) {
        let colors = labels.colors;
        let is_lit = home.is_lit(thing) && !home.editing;
        let light = mix(colors.piece, colors.text, HIGHLIGHT);
        match thing {
            Thing::PinCategory(category) => {
                let is_pinned = home.pins.contains(&Pin::Category(category));
                let text = if is_pinned {
                    "Unpin category"
                } else {
                    "Pin category"
                };
                if is_lit {
                    let button = Rect {
                        y: place.y + 4.0,
                        h: (place.h - 8.0).max(18.0),
                        ..place
                    };
                    self.block(button, [button.h / 2.0; 4], light);
                }
                let at = (place.x + place.w / 2.0, place.y + place.h / 2.0);
                self.centered(
                    labels,
                    (text, (13, 600)),
                    at,
                    (place.w - 8.0, colors.active, 1.0),
                );
            }
            Thing::Recent(index) => {
                let Some((app, when)) = home.recents.get(index) else {
                    return;
                };
                if is_lit {
                    self.block(place, [TILE_CORNER; 4], light);
                }
                if view == ViewMode::List {
                    self.app_row(labels, &home.apps[*app], when, place, icons);
                } else {
                    let pin = Pin::App(home.apps[*app].id.clone());
                    self.tile(labels, home, (&pin, place), icons);
                }
            }
            Thing::AllGroup(index) => {
                let Some(group) = home.layout.all_groups.get(index) else {
                    return;
                };
                let apps = home.all_group_apps(index);
                if is_lit {
                    self.block(place, [TILE_CORNER; 4], light);
                }
                if view == ViewMode::List {
                    self.group_row(labels, home, &group.name, &apps, place, icons);
                } else {
                    self.group_tile(labels, home, &group.name, &apps, place, icons);
                }
            }
            Thing::Pin(index) => {
                let Some(pin) = home.pins.get(index) else {
                    return;
                };
                let is_gone = home.carried.as_ref().is_some_and(|c| {
                    c.has_moved
                        && matches!(c.origin, CarryOrigin::Pin(From::Pin(from)) if from == index)
                });
                if is_gone {
                    return;
                }
                if is_lit {
                    self.block(place, [TILE_CORNER; 4], light);
                }
                if view == ViewMode::List {
                    self.pin_row(labels, home, pin, place, icons);
                } else {
                    self.tile(labels, home, (pin, place), icons);
                }
            }
            Thing::App(index) => {
                let Some(app) = home.apps.get(index) else {
                    return;
                };
                if is_lit {
                    self.block(place, [TILE_CORNER; 4], light);
                }
                if view == ViewMode::List {
                    self.app_row(labels, app, "", place, icons);
                } else {
                    let pin = Pin::App(app.id.clone());
                    self.tile(labels, home, (&pin, place), icons);
                }
            }
            _ => {}
        }
    }

    fn app_row(
        &mut self,
        labels: &mut Labels,
        app: &tapdraw::App,
        right_text: &str,
        place: Rect,
        icons: &mut Icons,
    ) {
        let colors = labels.colors;
        let middle = place.y + place.h / 2.0;
        let icon_sz = SMALL.min(place.h - 10.0).max(20.0);
        if place.w < 100.0 {
            return self.app_icon(
                labels,
                &app.id,
                ((place.x + place.w / 2.0, middle), icon_sz),
                icons,
            );
        }
        let at = (place.x + 10.0 + icon_sz / 2.0, middle);
        self.app_icon(labels, &app.id, (at, icon_sz), icons);
        let left = place.x + icon_sz + 20.0;
        let mut right = place.right() - 10.0;
        if !right_text.is_empty() && place.w > 200.0 {
            if let Some(label) = labels.text(right_text, (13, 500), colors.text, self.scale) {
                let at = (right - label.width / 2.0, middle);
                self.put(&label.picture, at, None, FAINT);
                right -= label.width + 10.0;
            }
        }
        let name = tapdraw::tidy(&app.name);
        let room = ((right - left).max(12.0), self.scale);
        if let Some((_, label)) = labels.text_within(&name, NAME, colors.text, room) {
            let at = (left + label.width / 2.0, middle);
            self.put(&label.picture, at, None, 1.0);
        }
    }

    fn pin_row(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        pin: &Pin,
        place: Rect,
        icons: &mut Icons,
    ) {
        let colors = labels.colors;
        let middle = place.y + place.h / 2.0;
        let apps = home.apps_of(pin);
        let icon_sz = SMALL.min(place.h - 10.0).max(20.0);
        match pin {
            Pin::App(_) => {
                if let Some(idx) = apps.first() {
                    self.app_row(labels, &home.apps[*idx], "", place, icons);
                }
            }
            Pin::Group { .. } | Pin::Category(_) => {
                let name = home.name_of(pin);
                self.group_row(labels, home, &name, &apps, place, icons);
            }
            Pin::Pair(_) => {
                if place.w < 120.0 {
                    let x = place.x + place.w / 2.0;
                    for (i, app) in apps.iter().take(2).enumerate() {
                        let ox = if i == 0 {
                            -icon_sz * 0.4
                        } else {
                            icon_sz * 0.4
                        };
                        self.app_icon(
                            labels,
                            &home.apps[*app].id,
                            ((x + ox, middle), icon_sz * 0.8),
                            icons,
                        );
                    }
                    return;
                }
                let x = place.x + 10.0 + icon_sz * 0.7;
                for (i, app) in apps.iter().take(2).enumerate() {
                    let ox = (i as f64 - 0.5) * (icon_sz * 0.75 + 2.0);
                    self.app_icon(
                        labels,
                        &home.apps[*app].id,
                        ((x + ox, middle), icon_sz * 0.78),
                        icons,
                    );
                }
                let left = place.x + icon_sz * 1.65 + 16.0;
                let right = place.right() - 10.0;
                let name = home.name_of(pin);
                if let Some((_, label)) = labels.text_within(
                    &name,
                    NAME,
                    colors.text,
                    ((right - left).max(12.0), self.scale),
                ) {
                    self.put(
                        &label.picture,
                        (left + label.width / 2.0, middle),
                        None,
                        1.0,
                    );
                }
            }
        }
    }

    fn group_row(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        name: &str,
        apps: &[usize],
        place: Rect,
        icons: &mut Icons,
    ) {
        let colors = labels.colors;
        let middle = place.y + place.h / 2.0;
        let box_sz = SMALL.min(place.h - 10.0).max(24.0);
        let at = (place.x + 10.0 + box_sz / 2.0, middle);
        self.group_face(labels, home, apps, at, box_sz, icons);
        if place.w < 100.0 {
            return;
        }
        let left = place.x + box_sz + 20.0;
        let mut right = place.right() - 10.0;
        if place.w > 190.0 {
            let count = format!("{}", apps.len());
            if let Some(label) = labels.text(&count, (13, 500), colors.text, self.scale) {
                self.put(
                    &label.picture,
                    (right - label.width / 2.0, middle),
                    None,
                    FAINT,
                );
                right -= label.width + 10.0;
            }
        }
        let room = ((right - left).max(12.0), self.scale);
        if let Some((_, label)) = labels.text_within(name, NAME, colors.text, room) {
            self.put(
                &label.picture,
                (left + label.width / 2.0, middle),
                None,
                1.0,
            );
        }
    }

    fn group_tile(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        name: &str,
        apps: &[usize],
        place: Rect,
        icons: &mut Icons,
    ) {
        let x = place.x + place.w / 2.0;
        let middle = place.y + (place.h - 28.0) / 2.0 + 3.0;
        self.group_face(labels, home, apps, (x, middle), icons.size + 4.0, icons);
        let at = (x, place.y + place.h - 16.0);
        self.centered(
            labels,
            (name, NAME),
            at,
            (place.w - 8.0, labels.colors.text, 1.0),
        );
    }

    fn group_face(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        apps: &[usize],
        (x, y): (f64, f64),
        whole: f64,
        icons: &mut Icons,
    ) {
        let colors = labels.colors;
        let raised = mix(colors.piece, colors.text, HIGHLIGHT);
        let block = Rect {
            x: x - whole / 2.0,
            y: y - whole / 2.0,
            w: whole,
            h: whole,
        };
        self.block(block, [whole * 0.3; 4], raised);
        let step = (TINY * whole / 52.0).max(8.0);
        let apart = step + 2.0;
        for (index, app) in apps.iter().take(4).enumerate() {
            let (col, row) = ((index % 2) as f64, (index / 2) as f64);
            let at = (x + (col - 0.5) * apart, y + (row - 0.5) * apart);
            self.app_icon(labels, &home.apps[*app].id, (at, step), icons);
        }
    }

    fn tile(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        (pin, place): (&Pin, Rect),
        icons: &mut Icons,
    ) {
        let x = place.x + place.w / 2.0;
        let middle = place.y + (place.h - 28.0) / 2.0 + 3.0;
        self.face(labels, home, (pin, (x, middle)), icons);
        let at = (x, place.y + place.h - 16.0);
        let look = (place.w - 8.0, labels.colors.text, 1.0);
        self.centered(labels, (&home.name_of(pin), NAME), at, look);
    }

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
                let (w, h) = (size * 1.35, size + 4.0);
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
                    self.app_icon(
                        labels,
                        id(*app),
                        ((half.x + w / 2.0, y), size * 0.72),
                        icons,
                    );
                }
            }
            Pin::Group { .. } | Pin::Category(_) => {
                self.group_face(labels, home, &apps, (x, y), size + 4.0, icons);
            }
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
        self.fill(path.finish(), ink([0; 3], 0.42));
        let raised = mix(colors.piece, colors.text, 0.07);
        self.block(place, [22.0; 4], raised);
        let light = mix(raised, colors.text, HIGHLIGHT);

        match popup {
            Popup::AddWidget(_) => {
                self.write(
                    labels,
                    ("Add widget", TITLE),
                    (place.x + 14.0, place.y + 18.0),
                    FAINT,
                );
            }
            Popup::WidgetOptions { widget, .. } => {
                let heading = home
                    .layout
                    .widget(*widget)
                    .map(|w| w.kind.label())
                    .unwrap_or_else(|| "Widget".into());
                self.write(
                    labels,
                    (&heading, TITLE),
                    (place.x + 14.0, place.y + 16.0),
                    FAINT,
                );
            }
            _ => {}
        }

        for (thing, item_place) in &places.popup_things {
            let is_lit = home.is_lit(*thing);
            let middle = item_place.y + item_place.h / 2.0;
            match (popup, thing) {
                (Popup::Menu(choices), Thing::Choice(index)) => {
                    if is_lit {
                        self.block(*item_place, [14.0; 4], light);
                    }
                    self.write(
                        labels,
                        (choices[*index].name(), BUTTON),
                        (item_place.x + 14.0, middle),
                        1.0,
                    );
                }
                (Popup::Group { kind, name }, Thing::GroupName) => {
                    let can_change = home.can_rename_group(*kind);
                    if name.is_some() || (is_lit && can_change) {
                        self.block(*item_place, [14.0; 4], light);
                    }
                    let old = home.group_name(*kind);
                    let text = name.as_deref().unwrap_or(&old);
                    let left = item_place.x + 12.0;
                    let room = (item_place.w - 34.0, self.scale);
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
                (Popup::Group { kind, .. }, Thing::Member(index)) => {
                    let Some(app) = home.members(*kind).get(*index).copied() else {
                        continue;
                    };
                    if is_lit {
                        self.block(*item_place, [TILE_CORNER; 4], light);
                    }
                    let app = Pin::App(home.apps[app].id.clone());
                    self.tile(labels, home, (&app, *item_place), icons);
                }
                (Popup::AddWidget(kinds), Thing::AddOption(index)) => {
                    let Some(kind) = kinds.get(*index) else {
                        continue;
                    };
                    let bg = if is_lit {
                        mix(raised, colors.active, 0.35)
                    } else {
                        mix(raised, colors.text, 0.08)
                    };
                    self.block(*item_place, [12.0; 4], bg);
                    let sym = match kind {
                        WidgetKind::Clock => "M12 6v6l4 2M12 3a9 9 0 100 18 9 9 0 000-18",
                        WidgetKind::Weather => WEATHER_PARTLY,
                        WidgetKind::Search => "M11 4a7 7 0 100 14 7 7 0 000-14M20 20l-4-4",
                        WidgetKind::Fan => FAN,
                        WidgetKind::Apps { source, .. } => match source {
                            crate::home::AppsSource::Category(cat) => symbol(*cat),
                            _ => "M5 5h5v5H5zM14 5h5v5h-5zM5 14h5v5H5zM14 14h5v5h-5z",
                        },
                        WidgetKind::Button { action } => button_symbol(action),
                    };
                    if let Some(icon) = labels.symbol(sym, 16.0, colors.text, self.scale) {
                        self.put(&icon, (item_place.x + 16.0, middle), None, 1.0);
                    }
                    let name = kind.label();
                    let room = ((item_place.w - 36.0).max(20.0), self.scale);
                    if let Some((_, l)) = labels.text_within(&name, (13, 600), colors.text, room) {
                        self.put(
                            &l.picture,
                            (item_place.x + 30.0 + l.width / 2.0, middle),
                            None,
                            1.0,
                        );
                    }
                }
                (Popup::WidgetOptions { items, .. }, Thing::OptionItem(index)) => {
                    let Some(item) = items.get(*index) else {
                        continue;
                    };
                    let is_remove = matches!(item, crate::home::WidgetOption::RemoveWidget);
                    if is_lit {
                        self.block(*item_place, [12.0; 4], light);
                    }
                    let text = item.label();
                    let color = if is_remove {
                        colors.active
                    } else {
                        colors.text
                    };
                    let room = ((item_place.w - 24.0).max(20.0), self.scale);
                    if let Some((_, l)) = labels.text_within(&text, BUTTON, color, room) {
                        self.put(
                            &l.picture,
                            (item_place.x + 12.0 + l.width / 2.0, middle),
                            None,
                            1.0,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    fn carried(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        (carried, places): (&Carried, &Places),
        icons: &mut Icons,
    ) {
        let colors = labels.colors;
        let find_pin = |index: usize| {
            places
                .list_things
                .iter()
                .find(|(_, thing, _)| *thing == Thing::Pin(index))
                .map(|(_, _, r)| *r)
        };
        let mark = |x: f64, place: &Rect| Rect {
            x: x - 2.0,
            y: place.y + 10.0,
            w: 4.0,
            h: (place.h - 20.0).max(12.0),
        };
        match &carried.target {
            Some(DropTarget::Pinned(Drop::At(index))) => {
                let before = find_pin(*index).map(|place| mark(place.x - 3.0, &place));
                let after = index
                    .checked_sub(1)
                    .and_then(find_pin)
                    .map(|place| mark(place.right() + 3.0, &place));
                let marks = [before, after].into_iter().flatten();
                let far = |m: &Rect| (m.x - carried.at.0).hypot(m.y + m.h / 2.0 - carried.at.1);
                if let Some(m) = marks.min_by(|a, b| far(a).total_cmp(&far(b))) {
                    self.block(m, [2.0; 4], colors.active);
                }
            }
            Some(DropTarget::Pinned(Drop::Into(index))) => {
                if let Some(place) = find_pin(*index) {
                    self.offer(labels, place, &[("Add", true)]);
                }
            }
            Some(DropTarget::Pinned(drop @ (Drop::Group(index) | Drop::Pair(index)))) => {
                if let Some(place) = find_pin(*index) {
                    let is_pair = *drop == Drop::Pair(*index);
                    self.offer(labels, place, &[("Group", !is_pair), ("Pair", is_pair)]);
                }
            }
            Some(DropTarget::AllGroupNew { target_app }) => {
                if let Some(idx) = home.app(target_app) {
                    if let Some((_, _, place)) = places
                        .list_things
                        .iter()
                        .find(|(_, t, _)| *t == Thing::App(idx))
                    {
                        self.offer(labels, *place, &[("Group", true)]);
                    }
                }
            }
            Some(DropTarget::AllGroupInto { group }) => {
                if let Some((_, _, place)) = places
                    .list_things
                    .iter()
                    .find(|(_, t, _)| *t == Thing::AllGroup(*group))
                {
                    self.offer(labels, *place, &[("Add", true)]);
                }
            }
            Some(DropTarget::Pinned(Drop::Unpin) | DropTarget::AllGroupRemove { .. }) | None => {}
        }

        let is_pair = matches!(carried.pin, Pin::Pair(_));
        let (w, h) = (
            icons.size * if is_pair { 3.2 } else { 1.0 } + 28.0,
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
        self.block(block, [22.0; 4], mix(colors.piece, colors.text, 0.2));
        self.face(labels, home, (&carried.pin, (x, y)), icons);
    }

    fn offer(&mut self, labels: &mut Labels, place: Rect, offers: &[(&str, bool)]) {
        let colors = labels.colors;
        self.block(place, [TILE_CORNER; 4], colors.piece);
        let h = place.h / offers.len() as f64;
        for (index, (name, is_it)) in offers.iter().enumerate() {
            let part = Rect {
                y: place.y + index as f64 * h,
                h: (h - 1.0).max(8.0),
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

    fn fan(&mut self, labels: &mut Labels, home: &Home, fan: &Fan, icons: &mut Icons) {
        let colors = labels.colors;
        let behind = behind(labels);
        self.fill_all(ink(behind, SHADE));
        let line = ink(mix(behind, colors.active, 0.6), 1.0);
        for ends in fan.trail.windows(2) {
            let mut path = PathBuilder::new();
            path.move_to(ends[0].0 as f32, ends[0].1 as f32);
            path.line_to(ends[1].0 as f32, ends[1].1 as f32);
            self.stroke(path.finish(), LINE, line);
        }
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
                let is_beside = fan.chosen.is_none();
                let place = (ray.at, fan.size / 2.0, is_beside.then_some(ray.angle));
                let name = (ray.what.name(), fan.size * 1.5);
                self.ray_name(labels, home, name, place, &mut icons.patience);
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
            let room = if is_it { 260.0 } else { fan.app_room + 6.0 };
            let radius = fan.app_room.min(60.0) / 2.0;
            let place = (ray.at, radius, is_one_row.then_some(ray.angle));
            self.ray_name(labels, home, (&name, room), place, &mut icons.patience);
        }
    }

    fn ray_name(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        (name, room): (&str, f64),
        ((x, y), radius, angle): ((f64, f64), f64, Option<f64>),
        patience: &mut Option<Duration>,
    ) {
        const STEEP: f64 = 0.45;
        let color = labels.colors.text;
        let to_side = angle.map_or(0.0, f64::cos);
        let wide = room.max(140.0);
        if to_side.abs() > STEEP {
            let room = (wide, self.scale);
            let label = labels.text_in_time((name, RAY), color, room, patience);
            let Some(label) = label else { return };
            let away = radius * 1.16 + 8.0 + label.width / 2.0;
            let middle = x + away * to_side.signum();
            let end = middle + label.width / 2.0 * to_side.signum();
            if (4.0..home.size().0 - 4.0).contains(&end) {
                return self.put(&label.picture, (middle, y), None, 1.0);
            }
        }
        let at = (x, y + radius * 1.1 + 12.0);
        let label = labels.text_in_time((name, RAY), color, (room, self.scale), patience);
        if let Some(label) = label {
            self.put(&label.picture, at, None, 1.0);
        }
    }

    fn dot(&mut self, (x, y): (f64, f64), radius: f64, color: Color) {
        let mut path = PathBuilder::new();
        path.push_circle(x as f32, y as f32, radius as f32);
        self.fill(path.finish(), ink(color, 1.0));
    }
}
