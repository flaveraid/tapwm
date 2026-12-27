//! Has tapwm blur what is behind the see-through parts of a surface.

use wayland_client::{protocol::wl_surface::WlSurface, QueueHandle};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1;

use crate::{
    map::Rect,
    wayland::{Globals, State},
};

/// A rectangle with round corners, from the top left on, clockwise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub place: Rect,
    pub corners: [f64; 4],
}

/// A see-through part, perhaps with a hole in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glass {
    pub shape: Shape,
    pub hole: Option<Shape>,
}

/// Left, top, width and height in whole logical pixels.
type Area = [i32; 4];

impl Shape {
    /// The areas that make up this shape, from the top to the bottom.
    fn areas(&self) -> Vec<Area> {
        let Rect { x, y, w, h } = self.place;
        let most = w.min(h) / 2.0;
        // How far in the edge is at a corner, at this height from the end of the shape.
        let inset = |corner: f64, height: f64| {
            let corner = corner.clamp(0.0, most.max(0.0));
            let up = (corner - height).max(0.0);
            corner - (corner * corner - up * up).max(0.0).sqrt()
        };
        let [a, b, c, d] = self.corners;
        let mut areas: Vec<Area> = Vec::new();
        for row in y.round() as i32..(y + h).round() as i32 {
            let middle = f64::from(row) + 0.5 - y;
            let (above, below) = (middle.max(0.0), (h - middle).max(0.0));
            let left = x + inset(a, above).max(inset(d, below));
            let right = x + w - inset(b, above).max(inset(c, below));
            let (left, right) = (left.round() as i32, right.round() as i32);
            match areas.last_mut() {
                Some([x, _, w, h]) if (*x, *w) == (left, right - left) => *h += 1,
                _ if right > left => areas.push([left, row, right - left, 1]),
                _ => {}
            }
        }
        areas
    }
}

/// What tapwm knows about the glass of a surface.
#[derive(Debug, Default)]
pub struct Background {
    effect: Option<ExtBackgroundEffectSurfaceV1>,
    glass: Vec<Glass>,
}

impl Background {
    /// Blur what is behind this from the next commit on.
    pub fn show(
        &mut self,
        surface: &WlSurface,
        glass: &[Glass],
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) {
        let Some(effects) = &globals.effects else {
            return;
        };
        if self.glass == glass {
            return;
        }
        self.glass = glass.to_vec();
        let region = globals.compositor.create_region(qh, ());
        for Glass { shape, hole } in glass {
            for [x, y, w, h] in shape.areas() {
                region.add(x, y, w, h);
            }
            for [x, y, w, h] in hole.iter().flat_map(Shape::areas) {
                region.subtract(x, y, w, h);
            }
        }
        let new = || effects.get_background_effect(surface, qh, ());
        let effect = self.effect.get_or_insert_with(new);
        effect.set_blur_region(Some(&region));
        region.destroy();
    }

    /// Call this before the surface is destroyed.
    pub fn destroy(&self) {
        if let Some(effect) = &self.effect {
            effect.destroy();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_follow_round_corners() {
        let place = Rect {
            x: 10.0,
            y: 5.0,
            w: 100.0,
            h: 40.0,
        };
        let corners = [12.0, 0.0, 0.0, 12.0];
        let areas = Shape { place, corners }.areas();
        let mut next = 5;
        for [x, y, w, h] in &areas {
            assert_eq!((*y, x + w), (next, 110));
            next += h;
        }
        assert_eq!(next, 45);
        assert!(areas[0][0] > 15, "{areas:?}");
        assert!(areas.contains(&[10, 14, 100, 22]), "{areas:?}");
        assert!(areas.len() < 18, "{areas:?}");
        let nothing = Rect { w: 0.0, ..place };
        assert_eq!(
            Shape {
                place: nothing,
                corners
            }
            .areas(),
            Vec::<Area>::new()
        );
    }
}
