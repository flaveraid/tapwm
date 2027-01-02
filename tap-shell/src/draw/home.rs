//! Draws the simplified Home screen: search bar, pinned apps, flat all-apps grid, and pin menu.

use tapdraw::tiny_skia::PathBuilder;

use super::{add_rounded, finder::PATIENCE, ink, mix, Canvas, Labels, Style, HIGHLIGHT};
use crate::{
    home::{Home, Item, Places, Popup, Thing},
    map::Rect,
};

const NAME: Style = (13, 500);
const HEADING: Style = (14, 600);
const BUTTON: Style = (15, 500);
const TILE_CORNER: f64 = 16.0;
const POPUP_CORNER: f64 = 18.0;
const DIM: f64 = 0.72;

impl Canvas {
    /// Draw Home directly on the canvas with vertical clipping for the scrollable app grid.
    /// Returns whether all visible icons finished painting within `PATIENCE`.
    pub fn home(&mut self, labels: &mut Labels, home: &Home, places: &Places) -> bool {
        let icon_size = home.sizes().icon;
        let mut patience = Some(PATIENCE);
        let colors = labels.colors;

        let list = places.list;
        self.with_vertical_clip(list, |canvas| {
            // Tiles are separated by BETWEEN (8px) gaps and never overlap headings or each other,
            // so emitting all tile backgrounds first lets the GPU batch them into one draw call.
            for (item, place) in &places.items {
                if place.y + place.h <= list.y || place.y >= list.y + list.h {
                    continue;
                }
                let Item::Thing(thing) = *item else {
                    continue;
                };
                let app_index = match thing {
                    Thing::Pinned(index) => home.pins.get(index).and_then(|id| home.app(id)),
                    Thing::App(index) => Some(index),
                    Thing::Search | Thing::MenuAction => None,
                };
                if app_index.and_then(|index| home.apps.get(index)).is_none() {
                    continue;
                }
                let bg = if home.is_lit(thing) {
                    mix(colors.piece, colors.text, HIGHLIGHT)
                } else {
                    colors.piece
                };
                canvas.block(*place, [TILE_CORNER; 4], bg);
            }
            for (item, place) in &places.items {
                if place.y + place.h <= list.y || place.y >= list.y + list.h {
                    continue;
                }
                match *item {
                    Item::Heading(text) => {
                        let at = (place.x + 6.0, place.y + place.h / 2.0);
                        canvas.write(labels, (text, HEADING), at, DIM);
                    }
                    Item::Thing(thing) => {
                        let app_index = match thing {
                            Thing::Pinned(index) => {
                                home.pins.get(index).and_then(|id| home.app(id))
                            }
                            Thing::App(index) => Some(index),
                            Thing::Search | Thing::MenuAction => None,
                        };
                        let Some(app) = app_index.and_then(|index| home.apps.get(index)) else {
                            continue;
                        };
                        let icon_y = place.y + (place.h - 22.0) / 2.0;
                        let at = (place.x + place.w / 2.0, icon_y);
                        canvas.listed(labels, (&app.id, icon_size), (at, icon_size), &mut patience);
                        let name = tapdraw::tidy(&app.name);
                        let room = ((place.w - 12.0).max(1.0), canvas.scale);
                        if let Some((_, label)) = labels.text_within(&name, NAME, colors.text, room)
                        {
                            let text_at = (place.x + place.w / 2.0, place.y + place.h - 15.0);
                            canvas.put(&label.picture, text_at, None, 1.0);
                        }
                    }
                }
            }
        });
        self.search_bar(labels, home, places.search);

        if let (Some(popup), Some(rect), Some(button)) =
            (home.popup(), places.popup, places.menu_button)
        {
            self.pin_popup(labels, home, popup, rect, button);
        }
        patience.is_some()
    }

    fn search_bar(&mut self, labels: &mut Labels, home: &Home, place: Rect) {
        let colors = labels.colors;
        let bg = if home.is_lit(Thing::Search) {
            mix(colors.piece, colors.text, HIGHLIGHT)
        } else {
            colors.piece
        };
        self.block(place, [place.h / 2.0; 4], bg);
        let middle = place.y + place.h / 2.0;
        self.magnifier((place.x + 26.0, middle), 1.0, colors.text);
        self.write(
            labels,
            ("Search apps", BUTTON),
            (place.x + 48.0, middle),
            DIM,
        );
    }

    fn pin_popup(
        &mut self,
        labels: &mut Labels,
        home: &Home,
        popup: &Popup,
        rect: Rect,
        button: Rect,
    ) {
        let colors = labels.colors;
        let card = mix(colors.piece, colors.text, 0.08);
        self.block(rect, [POPUP_CORNER; 4], card);
        let inner = Rect {
            x: rect.x + 0.5,
            y: rect.y + 0.5,
            w: rect.w - 1.0,
            h: rect.h - 1.0,
        };
        let mut edge = PathBuilder::new();
        add_rounded(&mut edge, inner, [POPUP_CORNER - 0.5; 4]);
        self.stroke(edge.finish(), 1.0, ink(colors.text, 0.2));
        if home.is_lit(Thing::MenuAction) {
            let bg = mix(card, colors.text, HIGHLIGHT);
            self.block(button, [POPUP_CORNER - 4.0; 4], bg);
        }
        let label = popup.label();
        if let Some(text) = labels.text(label, BUTTON, colors.text, self.scale) {
            let at = (button.x + button.w / 2.0, button.y + button.h / 2.0);
            self.put(&text.picture, at, None, 1.0);
        }
    }
}
