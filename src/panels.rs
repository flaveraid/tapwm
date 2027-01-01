//! Lets launchers, panels, notifications and the on-screen keyboard come in and go out
//! gently. They are layer surfaces, see `layers.rs`.
//!
//! This does not hook into the many ways in which such a surface can come and go. It
//! compares what is there before each frame with what was there before the last.

use std::time::Duration;

use smithay::{
    desktop::LayerSurface,
    utils::{Logical, Point, Rectangle, Size},
    wayland::shell::wlr_layer::{Anchor, Layer},
};

use crate::{
    animation::{Animations, Kind, Pose, Style, Timing},
    layers::{has_content, is_self_animated, ABOVE},
    monitors::MonitorId,
    state::App,
    strip::GROW_TIME,
};

type Rect = Rectangle<f64, Logical>;

#[derive(Debug)]
struct Panel {
    surface: LayerSurface,
    layer: Layer,
    place: Rect,
    /// How far it has to slide to be off the screen.
    away: Point<f64, Logical>,
    is_keyboard: bool,
    leaving: bool,
    /// Its app has not taken it away yet, although it is leaving.
    lingers: bool,
    /// When it began to come or go, and how much of it there was to see then.
    since: Duration,
    from: f64,
    /// It is gone, but windows have not filled its place yet. It stays until they have, or until
    /// this time.
    covers_until: Option<Duration>,
}

impl Panel {
    fn kind(&self) -> Kind {
        match (self.is_keyboard, self.leaving) {
            (true, _) => Kind::OnScreenKeyboard,
            (_, false) => Kind::PanelOpen,
            (_, true) => Kind::PanelClose,
        }
    }

    fn timing(&self, animations: &Animations) -> Timing {
        animations.timing(self.kind())
    }

    fn is_over(&self, animations: &Animations, now: Duration) -> bool {
        self.covers_until.is_none() && self.timing(animations).is_over(self.since, now)
    }

    /// How much of it there is to see, from 0 to 1.
    fn shown(&self, animations: &Animations, now: Duration) -> f64 {
        if self.covers_until.is_some() {
            return self.from;
        }
        let to = if self.leaving { 0.0 } else { 1.0 };
        self.from + (to - self.from) * self.timing(animations).progress(self.since, now)
    }

    fn pose(&self, animations: &Animations, now: Duration) -> Pose {
        let style = match self.kind() {
            Kind::OnScreenKeyboard => Style::Slide,
            kind => animations.style(kind),
        };
        Pose::new(style, self.shown(animations, now), self.away)
    }

    fn turn_around(&mut self, animations: &Animations, now: Duration) {
        self.from = self.shown(animations, now);
        self.leaving = !self.leaving;
        self.since = now;
        // Bars reserve space as well, but do not come and go all the time.
        let covers = self.is_keyboard && self.leaving;
        self.covers_until = covers.then(|| now + GROW_TIME);
    }

    /// Begin to go once there is something behind it.
    fn uncover(&mut self, is_filled: bool, now: Duration) {
        if self.covers_until.is_some_and(|end| is_filled || now >= end) {
            self.covers_until = None;
            self.since = now;
        }
    }
}

/// The layer surfaces above the windows, including those that have just gone.
#[derive(Debug, Default)]
pub struct Panels {
    panels: Vec<Panel>,
    /// The time of the last update.
    now: Duration,
}

/// How to draw a layer surface.
pub enum Look {
    Normal,
    /// It is coming in.
    Posed(Pose),
    /// Draw its last picture instead, see `Panels::leaving`.
    Gone,
}

impl Panels {
    fn find(&self, surface: &LayerSurface) -> Option<&Panel> {
        self.panels.iter().find(|panel| panel.surface == *surface)
    }

    pub fn look(&self, surface: &LayerSurface, animations: &Animations) -> Look {
        match self.find(surface) {
            Some(panel) if panel.leaving => Look::Gone,
            Some(panel) if !panel.is_over(animations, self.now) => {
                Look::Posed(panel.pose(animations, self.now))
            }
            _ => Look::Normal,
        }
    }

    /// Whether something is all the way in.
    pub fn has_arrived(&self, surface: &LayerSurface, animations: &Animations) -> bool {
        self.find(surface)
            .is_some_and(|panel| !panel.leaving && panel.is_over(animations, self.now))
    }

    /// Those on their way out, with the place they had.
    pub fn leaving<'a>(
        &'a self,
        layer: Layer,
        animations: &'a Animations,
    ) -> impl Iterator<Item = (&'a LayerSurface, Rect, Pose)> {
        self.panels
            .iter()
            .filter(move |panel| panel.leaving && panel.layer == layer)
            .map(move |panel| {
                (
                    &panel.surface,
                    panel.place,
                    panel.pose(animations, self.now),
                )
            })
    }

    pub fn is_leaving(&self, surface: &LayerSurface) -> bool {
        self.find(surface).is_some_and(|panel| panel.leaving)
    }

    /// Whether the next frame will differ even if nothing else happens.
    pub fn is_moving(&self, animations: &Animations) -> bool {
        self.panels
            .iter()
            .any(|panel| !panel.is_over(animations, self.now) || (panel.leaving && !panel.lingers))
    }

    /// Be where the animations are going.
    pub fn jump(&mut self) {
        self.panels.retain(|panel| !panel.leaving);
        for panel in &mut self.panels {
            panel.since = Duration::ZERO;
        }
    }
}

impl App {
    /// Bring the panels of a screen up to date with the layers. Run before drawing.
    pub fn update_panels(&mut self, id: MonitorId, now: Duration) {
        let Some(monitor) = self.monitors.get(id) else {
            return;
        };
        let screen = monitor.output_size().to_f64();
        let hiding = self.is_keyboard_leaving(monitor);
        let is_filled = monitor.is_filled();
        let mut found = Vec::new();
        let mut lingering = Vec::new();
        for layer in ABOVE {
            for (surface, corner) in monitor.layers(&[layer]) {
                if is_self_animated(surface.wl_surface()) {
                    continue;
                }
                let is_keyboard = self.is_shown_as_keyboard(&surface);
                if hiding && is_keyboard {
                    lingering.push(surface);
                } else if has_content(surface.wl_surface()) {
                    let size = surface.bbox().size.to_f64();
                    let place = Rectangle::new(corner, size);
                    found.push((surface, layer, place, is_keyboard));
                }
            }
        }
        let animations = &self.settings.config.animations;
        let Some(monitor) = self.monitors.get_mut(id) else {
            return;
        };
        monitor.panels.now = now;
        let panels = &mut monitor.panels.panels;
        for panel in panels.iter_mut() {
            let there = found.iter().any(|(surface, ..)| *surface == panel.surface);
            if there == panel.leaving {
                panel.turn_around(animations, now);
            }
            panel.uncover(is_filled, now);
            panel.lingers = lingering.contains(&panel.surface);
        }
        panels.retain(|p| !p.leaving || p.lingers || !p.is_over(animations, now));
        for (surface, layer, place, is_keyboard) in found {
            let away = way_out(surface.cached_state().anchor, place, screen);
            match panels.iter_mut().find(|panel| panel.surface == surface) {
                Some(panel) => {
                    panel.layer = layer;
                    panel.place = place;
                    panel.away = away;
                }
                None => panels.push(Panel {
                    surface,
                    layer,
                    place,
                    away,
                    is_keyboard,
                    leaving: false,
                    lingers: false,
                    since: now,
                    from: 0.0,
                    covers_until: None,
                }),
            }
        }
        if self.lock.is_covered() {
            // Nothing may show through, and nothing may keep someone from unlocking.
            monitor.panels.jump();
        }
    }
}

/// How far something has to move to be off the screen, towards the edge it is at.
fn way_out(anchor: Anchor, place: Rect, screen: Size<f64, Logical>) -> Point<f64, Logical> {
    let only = |edge, opposite| anchor.contains(edge) && !anchor.contains(opposite);
    if only(Anchor::LEFT, Anchor::RIGHT) {
        (-place.loc.x - place.size.w, 0.0)
    } else if only(Anchor::RIGHT, Anchor::LEFT) {
        (screen.w - place.loc.x, 0.0)
    } else if only(Anchor::TOP, Anchor::BOTTOM) {
        (0.0, -place.loc.y - place.size.h)
    } else {
        // What is in the middle or fills the screen comes from below as well.
        (0.0, screen.h - place.loc.y)
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_leave_by_the_nearest_edge() {
        let screen = Size::from((1000.0, 500.0));
        let place = Rectangle::new((600.0, 100.0).into(), (300.0, 50.0).into());
        let out = |anchor| way_out(anchor, place, screen);
        let (left, right) = (Anchor::LEFT, Anchor::RIGHT);
        assert_eq!(out(Anchor::TOP | right), Point::from((400.0, 0.0)));
        assert_eq!(out(left), Point::from((-900.0, 0.0)));
        assert_eq!(out(Anchor::TOP | left | right), Point::from((0.0, -150.0)));
        assert_eq!(
            out(Anchor::BOTTOM | left | right),
            Point::from((0.0, 400.0))
        );
        assert_eq!(out(Anchor::empty()), Point::from((0.0, 400.0)));
    }
}
