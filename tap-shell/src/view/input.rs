//! What fingers and the mouse do on the surfaces of a bar.

use std::time::Duration;

use super::{Ask, Part, View, MOUSE};
use crate::{
    backend::Command as Request,
    config::Config,
    map::{self, Corner, Look, Rect},
    preview::Click,
    touch::DragAct,
};

/// One window for each turn of the wheel, and no more often than this.
const WHEEL: Duration = Duration::from_millis(180);

impl View {
    pub fn down(
        &mut self,
        part: Part,
        id: i32,
        pos: (f64, f64),
        at: f64,
        now: Duration,
        config: &Config,
    ) {
        self.ticked = self.ticked.max(now);
        if part == Part::Bar {
            self.held.get_or_insert(self.height);
        }
        match part {
            Part::Bar => {
                if let Some(corner) = self.corner_at(pos, config) {
                    if self.is_desktop(config) {
                        self.on_corner = Some((id, corner));
                        self.preview.hide();
                        self.needs_draw = true;
                        return;
                    }
                    // In tablet mode, a slide can begin there as well.
                    if !self.touch.is_down() {
                        self.on_corner = Some((id, corner));
                        self.needs_draw = true;
                    }
                }
                self.touched(config, |touch, scene| touch.down(id, pos, at, now, scene));
            }
            Part::Cover => {
                let acts = self.drag.down(id, pos, at);
                self.dragged(acts, config);
            }
            Part::Menu => {
                let act = self
                    .popup
                    .as_mut()
                    .and_then(|popup| popup.sheet.down(id, pos.1));
                self.sheet_act(act);
            }
            Part::MenuCover => self.close_popup(),
            _ => {}
        }
    }

    pub fn motion(
        &mut self,
        part: Part,
        id: i32,
        pos: (f64, f64),
        at: f64,
        now: Duration,
        config: &Config,
    ) {
        match part {
            Part::Bar => {
                let is_on_corner = self.on_corner.is_some_and(|(on, _)| on == id);
                if is_on_corner && self.is_desktop(config) {
                    return;
                }
                let pos = self.as_it_is_now(pos);
                self.touched(config, |touch, scene| touch.motion(id, pos, at, now, scene));
            }
            Part::Cover => {
                let acts = self.drag.motion(id, pos, at);
                self.dragged(acts, config);
            }
            Part::Menu => {
                let act = self
                    .popup
                    .as_mut()
                    .and_then(|popup| popup.sheet.motion(id, pos.1));
                self.sheet_act(act);
            }
            _ => {}
        }
    }

    pub fn up(&mut self, part: Part, id: i32, at: f64, now: Duration, config: &Config) {
        self.ticked = self.ticked.max(now);
        match part {
            Part::Bar => {
                let on_corner = self.on_corner.take_if(|(on, _)| *on == id);
                self.needs_draw |= on_corner.is_some();
                match on_corner.filter(|_| self.is_tap(id, config)) {
                    Some((_, Corner::Clock)) => self.asks.push(Ask::Panel),
                    Some((_, Corner::Keys)) => self.bar.run(Request::OnScreenKeyboard),
                    Some((_, Corner::Pill(index))) => {
                        if let Some(pill) = self.pills.get(index) {
                            self.bar.send_shortcut(pill.shortcut.clone());
                        }
                    }
                    None => {}
                }
                self.touched(config, |touch, scene| touch.up(id, at, scene));
            }
            Part::Cover => {
                let acts = self.drag.up(id, at);
                self.dragged(acts, config);
            }
            Part::Menu => {
                let act = self.popup.as_mut().and_then(|popup| popup.sheet.up(id));
                self.sheet_act(act);
            }
            _ => {}
        }
        if part == Part::Bar && !self.touch.is_down() {
            self.held = None;
        }
    }

    /// A position on the bar, where that is since the surface may have changed its height.
    fn as_it_is_now(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (x, y + self.height - self.held.unwrap_or(self.height))
    }

    /// Fingers hold still on the windows, with their middle here.
    pub fn hold(&mut self, x: f64, now: Duration, config: &Config) {
        self.ticked = self.ticked.max(now);
        self.close_popup();
        self.touched(config, |touch, scene| touch.hold(x, scene));
    }

    pub fn hold_to(&mut self, distance: f64, config: &Config) {
        self.touched(config, |touch, scene| touch.hold_to(distance, scene));
    }

    pub fn hold_end(&mut self, now: Duration, config: &Config) {
        self.ticked = self.ticked.max(now);
        self.touched(config, |touch, scene| touch.hold_end(scene));
    }

    pub fn hold_cancel(&mut self, now: Duration, config: &Config) {
        self.ticked = self.ticked.max(now);
        self.touched(config, |touch, scene| touch.hold_cancel(scene));
    }

    pub fn cancel(&mut self, config: &Config) {
        self.held = None;
        self.on_corner = None;
        self.touched(config, |touch, scene| touch.cancel(scene));
        let acts = self.drag.cancel();
        self.dragged(acts, config);
        let act = self.popup.as_mut().and_then(|popup| popup.sheet.cancel());
        self.sheet_act(act);
    }

    /// Whether a finger in a corner has not begun something else, such as a slide.
    pub(super) fn is_tap(&self, id: i32, config: &Config) -> bool {
        self.is_desktop(config) || (self.touch.is_tap(id) && !self.open)
    }

    fn corner_at(&self, pos: (f64, f64), config: &Config) -> Option<Corner> {
        if self.open {
            return None;
        }
        // Down to the edge of the screen, which is easier to hit.
        let is_on = |place: Rect| {
            let h = self.height - place.y;
            Rect { h, ..place }.contains(pos)
        };
        let mut corners = map::corners(&self.look(config), &self.pills).into_iter();
        corners.find_map(|(corner, place)| is_on(place).then_some(corner))
    }

    /// A finger moved the windows themselves.
    fn dragged(&mut self, acts: Vec<DragAct>, config: &Config) {
        for act in acts {
            match act {
                DragAct::Grab => self.bar.grab(),
                DragAct::Move(distance) => self.bar.drag(distance),
                DragAct::Fling(speed) => self.bar.fling(speed),
                DragAct::Tap(x, y) => {
                    let look = self.look(config);
                    self.tap_window((x, y), &look);
                    self.close();
                }
            }
        }
    }

    /// Go to the small window at this place.
    fn tap_window(&mut self, (x, y): (f64, f64), look: &Look) {
        let strip = &self.strip;
        let zoom = 1.0 - f64::from(map::ROOM_OPEN) / strip.height.max(1.0);
        let pitch = (strip.page_width * zoom.max(0.1)).max(1.0);
        let at = strip.position + (x - look.width / 2.0) / pitch;
        let page = at.round().clamp(0.0, strip.pages as f64);
        let windows: Vec<_> = strip.on_page(page as usize).collect();
        match windows[..] {
            [first, second] => {
                let part = |a: i32, b: i32| f64::from(a) / f64::from(a + b).max(1.0);
                // Side by side, both have the whole height.
                let is_first = if f64::from(first.height) < strip.height {
                    y / (strip.height * zoom).max(1.0) < part(first.height, second.height)
                } else {
                    at - page + 0.5 < part(first.width, second.width)
                };
                let window = if is_first { first } else { second };
                self.bar.go_to_window(window.id);
            }
            _ => self.bar.go_to_page(page as u32),
        }
    }

    pub fn mouse_moved(&mut self, pos: Option<(f64, f64)>, now: Duration, config: &Config) {
        let pos = pos.map(|pos| self.as_it_is_now(pos));
        self.mouse = pos;
        let look = self.look(config);
        let pointed = pos.and_then(|pos| {
            let pieces = self.pieces(&look);
            let piece = map::piece_at(&pieces, pos)?;
            Some(self.strip.windows[pieces[piece].window?].id)
        });
        self.preview.point(pointed, now);
        self.needs_draw = true;
    }

    pub fn mouse_button(&mut self, pressed: bool, at: f64, now: Duration, config: &Config) {
        let Some(pos) = self.mouse else {
            return self.up(Part::Bar, MOUSE, at, now, config);
        };
        if pressed {
            self.held = Some(self.height);
        }
        if pressed && self.preview.window().is_some() {
            self.needs_draw = true;
            match self.preview.click(pos, &self.look(config), now) {
                Some(Click::Close(window)) => return self.bar.close_window(window),
                Some(Click::GoTo(window)) => return self.bar.go_to_window(window),
                None => {}
            }
        }
        if pressed {
            self.down(Part::Bar, MOUSE, pos, at, now, config);
        } else {
            self.up(Part::Bar, MOUSE, at, now, config);
        }
    }

    /// The other button of the mouse opens the menu of a window.
    pub fn second_button(&mut self, config: &Config) {
        let Some(pos) = self.mouse else { return };
        let look = self.look(config);
        let pieces = self.pieces(&look);
        let on_piece = || {
            let piece = &pieces[map::piece_at(&pieces, pos)?];
            Some(self.strip.windows[piece.window?].id)
        };
        let window = self.preview.at(pos, &look).or_else(on_piece);
        if let Some(window) = window {
            self.ask_for_menu(window, config);
        }
    }

    /// The mouse is on the menu, at this height, or has left it.
    pub fn mouse_on_menu(&mut self, y: Option<f64>) {
        let act = self.popup.as_mut().and_then(|popup| popup.sheet.point(y));
        self.sheet_act(act);
    }

    pub fn wheel(&mut self, steps: f64, now: Duration) {
        if steps != 0.0 && now >= self.wheel {
            self.wheel = now + WHEEL;
            let page = self.strip.focus as f64 + steps.signum();
            let page = page.clamp(0.0, self.strip.pages as f64);
            self.bar.go_to_page(page as u32);
        }
    }
}
