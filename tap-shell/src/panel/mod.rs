//! The control panel. A finger pulls it down from the top edge, wherever it is, or the mouse
//! opens it at the clock.

use std::{error::Error, time::Duration};

use wayland_client::{
    protocol::{wl_buffer::WlBuffer, wl_output::WlOutput, wl_surface::WlSurface},
    QueueHandle,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor as Edge, KeyboardInteractivity},
};

use crate::{
    card::{Card, Cover},
    draw::{Canvas, Labels},
    map::{Rect, RESERVED},
    motion::Spring,
    popup::{Anchor, Side},
    view::Part,
    wayland::{Globals, State},
};

pub use form::{Blank, Form};
pub use pages::{device_state, network_state, Button, Page};
pub use plan::{Act, Deed, Line, Pick, Place, Places, Plan, Status, Thing, WasOn};

mod choices;
mod form;
mod pages;
mod plan;

/// Space between the panel and the edge of the screen.
const EDGE: f64 = 8.0;
/// Between something on the panel and its menu.
const MENU_GAP: f64 = 6.0;
/// How dark the rest of the screen gets, and with a panel at the clock.
const SHADE: f64 = 0.55;
const SHADE_CORNER: f64 = 0.0;
/// Letting go faster than this, in pixels per second, decides alone.
const FAST: f64 = 250.0;
/// Otherwise, this much of it has to be out to open, and to stay open.
const ENOUGH: f64 = 0.35;
const ENOUGH_TO_STAY: f64 = 0.85;
/// The panel waits this long to know what belongs on it, so that it does not jump.
const PATIENCE: Duration = Duration::from_millis(150);

pub struct Panel {
    /// The screen that it is on.
    pub view: u32,
    pub scale: u32,
    pub plan: Plan,
    /// The left end, for one that a finger pulls.
    left: f64,
    pub card: Card,
    pub cover: Cover,
    /// From 0 to 1 for all of it.
    out: Spring,
    /// How much of it is out in pixels, while a finger pulls.
    pulled: Option<f64>,
    /// How much was out when a finger grabbed the panel itself.
    grabbed: f64,
    /// A finger opened it, and has not let go since.
    is_opening: bool,
    /// Until then it waits for what is on it.
    ready: Option<Duration>,
    ticked: Duration,
    /// Whether networks and devices are looked for.
    pub looks: (bool, bool),
    /// It has the keyboard.
    types: bool,
    /// The height of the screen, if typing takes an on-screen keyboard.
    pub height_with_keys: Option<f64>,
}

impl Panel {
    /// `x` is where a finger pulls it down, or `None` for the clock.
    pub fn new(
        (view, output, scale): (u32, &WlOutput, u32),
        plan: Plan,
        x: f64,
        now: Duration,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Self {
        let screen = (output, view);
        let about = (Layer::Overlay, "tap-shell-panel-cover", Part::PanelCover);
        let cover = Cover::new(about, screen, (-1, 0), globals, qh);
        // tapwm shows and hides only the one at the clock gently by itself.
        let (name, edges) = if plan.is_corner() {
            ("tap-shell-corner", Edge::Bottom | Edge::Right)
        } else {
            ("tap-shell-panel", Edge::Top | Edge::Left)
        };
        let card = Card::new(
            (Layer::Overlay, name, Part::Panel),
            screen,
            edges,
            globals,
            qh,
        );
        card.layer.set_exclusive_zone(-1);
        let mut out = Spring::default();
        out.jump(if plan.is_corner() { 1.0 } else { 0.0 });
        out.to = 1.0;
        Self {
            view,
            scale,
            left: plan.left(x),
            plan,
            card,
            cover,
            out,
            pulled: None,
            grabbed: 0.0,
            is_opening: false,
            ready: Some(now + PATIENCE),
            ticked: now,
            looks: (false, false),
            types: false,
            height_with_keys: None,
        }
    }

    pub fn types(&self) -> bool {
        self.types
    }

    /// Take the keyboard, or give it back.
    pub fn set_types(&mut self, types: bool) {
        self.types = types;
        let keyboard = if types {
            KeyboardInteractivity::Exclusive
        } else {
            KeyboardInteractivity::None
        };
        self.card.layer.set_keyboard_interactivity(keyboard);
        self.card.go_on();
        // An on-screen keyboard has to stay in reach.
        self.cover.set_zone(if types { 0 } else { -1 });
    }

    pub fn part(&self, surface: &WlSurface) -> Option<Part> {
        if self.card.surface == *surface {
            Some(Part::Panel)
        } else {
            (self.cover.surface == *surface).then_some(Part::PanelCover)
        }
    }

    pub fn configured(&mut self, part: Part, serial: u32, width: u32, height: u32) {
        if part == Part::PanelCover {
            self.cover.configured(serial, width, height);
        } else {
            self.card.configured(serial);
        }
    }

    pub fn frame_done(&mut self) {
        self.card.frame_done();
    }

    pub fn buffer_released(&mut self, buffer: &WlBuffer) {
        self.card.buffer_released(buffer);
        self.cover.buffers.released(buffer);
    }

    /// Everything that it shows is known.
    pub fn is_ready(&mut self) {
        self.ready = None;
    }

    pub fn redraw(&mut self) {
        self.card.needs_draw = true;
    }

    pub fn set_status(&mut self, status: Status) {
        if self.plan.status != status {
            self.plan.status = status;
            self.redraw();
        }
    }

    /// Where a menu for something at this place on the panel goes.
    pub fn anchor(&self, place: Rect, screen: (f64, f64)) -> Anchor {
        let (width, height) = self.card.size();
        if self.plan.is_corner() {
            Anchor {
                x: screen.0 - EDGE - width + place.right(),
                is_end: true,
                side: Side::Above(EDGE + height - place.y + MENU_GAP),
                mouse: self.plan.is_dense(),
            }
        } else {
            let top = EDGE + place.y;
            let below = top + place.h + MENU_GAP;
            Anchor {
                x: self.left + place.x + place.w / 2.0,
                is_end: false,
                side: if below < 0.6 * screen.1 {
                    Side::Below(below)
                } else {
                    Side::Above(screen.1 - RESERVED - top + MENU_GAP)
                },
                mouse: false,
            }
        }
    }

    // ---- Movement ----

    pub fn is_closing(&self) -> bool {
        self.pulled.is_none() && self.out.to == 0.0
    }

    pub fn close(&mut self) {
        self.pulled = None;
        self.is_opening = false;
        self.out.to = 0.0;
        if self.plan.is_corner() {
            self.out.jump(0.0);
        }
    }

    /// All the way in, so it can go.
    pub fn is_gone(&self) -> bool {
        self.is_closing() && !self.out.is_moving()
    }

    /// A finger at the top edge begins to pull it out.
    pub fn grab(&mut self) {
        self.is_opening = true;
        self.pulled = Some(0.0);
    }

    pub fn pull_to(&mut self, distance: f64) {
        if self.is_opening {
            self.pulled = Some(distance);
        }
    }

    pub fn let_go(&mut self, speed: f64) {
        if self.pulled.take().is_none() {
            return;
        }
        let enough = if std::mem::take(&mut self.is_opening) {
            ENOUGH
        } else {
            ENOUGH_TO_STAY
        };
        let opens = speed > FAST || (speed > -FAST && self.out.now > enough);
        self.out.to = if opens { 1.0 } else { 0.0 };
    }

    /// Abort an in-progress pull and close the panel.
    pub fn cancel_pull(&mut self) {
        cancel_pull_state(&mut self.pulled, &mut self.is_opening, &mut self.out);
    }

    /// Move the panel with a finger that is on it. Returns what is left to do.
    pub fn follow(&mut self, acts: Vec<Act>) -> Vec<Act> {
        let mut rest = Vec::new();
        for act in acts {
            match act {
                Act::Redraw => self.redraw(),
                Act::Pull(distance) => {
                    if self.pulled.is_none() {
                        self.grabbed = self.out.now * self.length();
                    }
                    self.pulled = Some(self.grabbed + distance);
                }
                Act::LetGo(speed) => self.let_go(speed),
                act => rest.push(act),
            }
        }
        rest
    }

    /// How far it goes.
    fn length(&self) -> f64 {
        EDGE + self.card.size().1.max(1.0)
    }

    pub fn is_moving(&self) -> bool {
        self.pulled.is_some() || self.out.is_moving()
    }

    pub fn deadline(&self) -> Option<Duration> {
        self.ready.into_iter().chain(self.plan.deadline()).min()
    }

    pub fn draw(
        &mut self,
        now: Duration,
        labels: &mut Labels,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        let _span = tap_profile::span("panel");
        self.ready = self.ready.filter(|time| now < *time);
        let height = self.plan.places().height;
        let size = (self.plan.width(), height);
        if self.ready.is_some() || !self.card.is_ready() {
            if !self.card.is_configured() {
                self.ticked = now;
                self.card.place(size, [0; 4]);
                self.card.prepare();
            }
            return self.cover.draw(globals, qh);
        }
        let passed = now.saturating_sub(self.ticked);
        self.ticked = now;
        if self.plan.coast(passed) || self.plan.held_for.is_some() {
            self.card.needs_draw = true;
        }
        if let Some(pulled) = self.pulled {
            let length = EDGE + height;
            self.out.jump((pulled / length).clamp(0.0, 1.0));
        } else {
            self.out.tick(passed, 1.0, 0.002);
        }
        let shade = if self.plan.is_corner() {
            SHADE_CORNER
        } else {
            SHADE
        };
        self.cover.set_shade(shade * self.out.now);
        self.cover.draw(globals, qh)?;
        let margins = if self.plan.is_corner() {
            // At the top while it is typed in, as the on-screen keyboard takes the space below.
            let screen = self.height_with_keys.filter(|_| self.types);
            let bottom = screen.map_or(RESERVED, |screen| screen - height - 2.0 * EDGE);
            [0, EDGE as i32, (bottom + EDGE).round() as i32, 0]
        } else {
            let hidden = (1.0 - self.out.now) * (EDGE + height);
            [(EDGE - hidden).round() as i32, 0, 0, self.left as i32]
        };
        self.card.place(size, margins);
        if self.out.is_moving() {
            // A small step may round to none.
            self.card.go_on();
        }
        let plan = &self.plan;
        let places = plan.places();
        let paint = |canvas: &mut Canvas| canvas.panel(labels, plan, &places);
        self.card.draw(self.scale, globals, qh, paint)
    }

    pub fn destroy(&self) {
        self.card.destroy();
        self.cover.destroy();
    }
}

fn cancel_pull_state(pulled: &mut Option<f64>, is_opening: &mut bool, out: &mut Spring) {
    *pulled = None;
    *is_opening = false;
    out.to = 0.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_pull_closes_panel_and_clears_pull_state() {
        let mut pulled = Some(120.0);
        let mut is_opening = true;
        let mut out = Spring::default();
        out.jump(0.8);
        out.to = 1.0;

        cancel_pull_state(&mut pulled, &mut is_opening, &mut out);
        assert_eq!(pulled, None);
        assert!(!is_opening);
        assert_eq!(out.to, 0.0);
    }
}
