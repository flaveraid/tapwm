//! Moves the wallpaper a little when the strip moves, as something far behind the windows would.
//!
//! The program that shows the wallpaper is told that the screen is wider than it is. So the
//! picture is painted once, and from then on it only shows in another place.

use std::time::Duration;

use smithay::{
    desktop::{LayerMap, LayerSurface},
    utils::{Logical, Point},
    wayland::{
        compositor::{with_states, SurfaceAttributes, SurfaceData},
        shell::wlr_layer::{Anchor, Layer, LayerSurfaceCachedState, Margins},
    },
};

use crate::{animation::Kind, state::App};

/// How much wider than the screen the wallpaper is, as a part of the screen.
const EXTRA: f64 = 0.25;
/// After this many pages, the wallpaper has gone about two thirds of its way. Each page moves it
/// less than the one before, so that it never gets to its end, however many there are.
const PAGES: f64 = 3.5;
/// The strip can jump, such as when a page closes to the left of what shows. The wallpaper
/// follows within a few times this, in seconds.
const LAG: f64 = 0.05;
/// A pause between frames counts as no more than this.
const LONGEST_FRAME: Duration = tap_gesture::MAX_DT;
/// Closer than this is there, as a part of the way.
const CLOSE: f64 = 0.001;

/// How far along its way the wallpaper of a screen is, from 0 to 1.
#[derive(Debug, Default)]
pub struct Drift {
    shown: f64,
    wanted: f64,
    /// The time of the last frame.
    now: Duration,
}

impl Drift {
    pub fn is_moving(&self) -> bool {
        self.shown != self.wanted
    }

    /// Follow the strip, which is at `position` in pages.
    fn tick(&mut self, position: f64, now: Duration, instant: bool) {
        let passed = now.saturating_sub(self.now).min(LONGEST_FRAME);
        self.now = now;
        self.wanted = 1.0 - (-position.max(0.0) / PAGES).exp();
        self.shown += (self.wanted - self.shown) * (1.0 - (-passed.as_secs_f64() / LAG).exp());
        if instant || (self.wanted - self.shown).abs() < CLOSE {
            self.shown = self.wanted;
        }
    }
}

/// Whether this is nothing but a picture that fills the screen. What takes touches there, such
/// as the files on a desktop, has to stay within reach.
fn is_picture(states: &SurfaceData) -> bool {
    let mut state = states.cached_state.get::<LayerSurfaceCachedState>();
    // Those that want some margin themselves do not fill the screen.
    let Margins {
        top,
        right,
        bottom,
        left,
    } = state.pending().margin;
    let state = state.current();
    let mut attributes = states.cached_state.get::<SurfaceAttributes>();
    let region = attributes.current().input_region.as_ref();
    state.layer == Layer::Background
        && state.anchor == Anchor::all()
        && [top, right, bottom, left] == [0; 4]
        && region.is_some_and(|region| region.rects.is_empty())
}

/// Make room for the wallpaper to move, or take it back with an `extra` of 0. Has to run each
/// time before Smithay arranges the layers, as every commit sets this anew.
fn make_room(map: &LayerMap, extra: i32) {
    for layer in map.layers() {
        with_states(layer.wl_surface(), |states| {
            if is_picture(states) {
                let mut state = states.cached_state.get::<LayerSurfaceCachedState>();
                state.current().margin.right = -extra;
            }
        });
    }
}

impl App {
    /// Place the panels and the wallpaper on this screen.
    pub fn arrange_layers(&self, map: &mut LayerMap) {
        let extra = if self.config.moving_wallpaper {
            f64::from(self.output_size().w) * EXTRA
        } else {
            0.0
        };
        make_room(map, extra.round() as i32);
        map.arrange();
    }

    /// Where the wallpaper is, if this is it and there is more of it than fits on the screen.
    pub fn drift_of(&self, layer: &LayerSurface) -> Point<f64, Logical> {
        let is_wide = layer.layer() == Layer::Background && layer.cached_state().margin.right < 0;
        if !is_wide {
            return Point::default();
        }
        // It may not have drawn at its new size yet.
        let hidden = (layer.bbox().size.w - self.output_size().w).max(0);
        (-f64::from(hidden) * self.monitor.drift.shown, 0.0).into()
    }

    /// Run before drawing, after the strip has moved.
    pub fn tick_drift(&mut self, now: Duration) {
        let instant = self.config.animations.timing(Kind::Slide).is_instant();
        self.monitor
            .drift
            .tick(self.position_in_pages(), now, instant);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_follows_and_never_gets_to_its_end() {
        let mut drift = Drift::default();
        let mut now = Duration::ZERO;
        let mut go = |drift: &mut Drift, position| {
            let mut frames = 0;
            while frames == 0 || drift.is_moving() {
                now += Duration::from_millis(16);
                drift.tick(position, now, false);
                frames += 1;
                assert!(frames < 40, "it does not come to rest");
            }
            drift.shown
        };
        assert_eq!(go(&mut drift, 0.0), 0.0);
        let first = go(&mut drift, 1.0);
        let second = go(&mut drift, 2.0) - first;
        assert!(first > second && second > 0.0);
        assert!(go(&mut drift, 30.0) < 1.0);
        // The strip can be pulled past its start.
        assert_eq!(go(&mut drift, -0.2), 0.0);
    }

    #[test]
    fn it_does_not_jump_unless_animations_are_off() {
        let mut drift = Drift::default();
        let frame = Duration::from_millis(16);
        drift.tick(3.0, frame, false);
        assert!(drift.shown > 0.0 && drift.shown < drift.wanted / 2.0);
        drift.tick(3.0, 2 * frame, true);
        assert!(!drift.is_moving());
    }
}
