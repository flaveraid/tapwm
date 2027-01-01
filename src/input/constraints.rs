//! Apps that hold the mouse pointer. Games lock it in place to look around with the mouse, or
//! keep it inside an area.

use smithay::{
    delegate_pointer_constraints, delegate_relative_pointer,
    input::pointer::PointerHandle,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{IsAlive, Logical, Point},
    wayland::{
        compositor::RegionAttributes,
        pointer_constraints::{
            with_pointer_constraint, PointerConstraint, PointerConstraintsHandler,
        },
    },
};

use crate::{handlers::surface_root, state::App};

/// The pointer gets at least this close to the edge of the area that it has to stay in.
const PRECISION: f64 = 1.0 / 64.0;

/// What an app asked for, whether or not it has it now.
struct Constraint {
    surface: WlSurface,
    is_lock: bool,
    is_active: bool,
    /// Part of the surface, or `None` for all of it.
    region: Option<RegionAttributes>,
}

impl App {
    /// What the app under the mouse pointer asked for.
    fn constraint(&self) -> Option<Constraint> {
        let pointer = &self.input.pointer;
        let surface = pointer.current_focus().filter(IsAlive::alive)?;
        with_pointer_constraint(&surface, pointer, |constraint| {
            let constraint = constraint?;
            Some(Constraint {
                surface: surface.clone(),
                is_lock: matches!(*constraint, PointerConstraint::Locked(_)),
                is_active: constraint.is_active(),
                region: constraint.region().cloned(),
            })
        })
    }

    /// Where the pointer goes that is moved to `point`, or `None` if an app has locked it.
    pub(super) fn constrain_pointer(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<Point<f64, Logical>> {
        let Some(held) = self.constraint().filter(|held| held.is_active) else {
            return Some(point);
        };
        if held.is_lock {
            return None;
        }
        let from = self.input.pointer.current_location();
        Some(slide(from, point, |point| {
            self.is_pointable(&held.surface, held.region.as_ref(), point)
        }))
    }

    /// Whether the pointer would be on this part of a surface if it were at `point`. Something
    /// else can be above it there.
    fn is_pointable(
        &self,
        surface: &WlSurface,
        region: Option<&RegionAttributes>,
        point: Point<f64, Logical>,
    ) -> bool {
        if self.monitors.at(point) != Some(self.monitors.with_pointer().id) {
            return false;
        }
        self.surface_under_pointer(point)
            .is_some_and(|(under, corner)| {
                let point = (point - corner).to_i32_floor::<i32>();
                under == *surface && region.is_none_or(|region| region.contains(point))
            })
    }

    /// Let the app under the pointer have what it asked for, or end that. An app only holds the
    /// pointer while its window has the keyboard, so leaving the window always frees it.
    pub fn update_pointer_constraint(&self) {
        let Some(wanted) = self.constraint() else {
            return;
        };
        // A lock that has begun does not depend on where in the window the pointer is.
        let region = wanted
            .region
            .as_ref()
            .filter(|_| !(wanted.is_lock && wanted.is_active));
        let location = self.input.pointer.current_location();
        let may_hold = self.has_keyboard(&wanted.surface)
            && self.is_pointable(&wanted.surface, region, location);
        if may_hold == wanted.is_active {
            return;
        }
        with_pointer_constraint(
            &wanted.surface,
            &self.input.pointer,
            |constraint| match constraint {
                Some(constraint) if may_hold => constraint.activate(),
                Some(constraint) => constraint.deactivate(),
                None => {}
            },
        );
    }

    /// Whether the keyboard is for the window or panel that this surface is a part of.
    fn has_keyboard(&self, surface: &WlSurface) -> bool {
        let root = |surface: &WlSurface| self.root_window_surface(&surface_root(surface));
        let focused = self.input.keyboard.current_focus();
        focused.is_some_and(|focused| root(&focused) == root(surface))
    }
}

/// Go from one point to another, as far as allowed. At an edge, go on along it.
fn slide(
    from: Point<f64, Logical>,
    to: Point<f64, Logical>,
    is_allowed: impl Fn(Point<f64, Logical>) -> bool,
) -> Point<f64, Logical> {
    if is_allowed(to) {
        return to;
    }
    let x = reach(from.x, to.x, |x| is_allowed((x, from.y).into()));
    let y = reach(from.y, to.y, |y| is_allowed((x, y).into()));
    (x, y).into()
}

/// The same in one direction. `from` is allowed.
fn reach(from: f64, to: f64, is_allowed: impl Fn(f64) -> bool) -> f64 {
    if is_allowed(to) {
        return to;
    }
    let (mut inside, mut outside) = (from, to);
    while (outside - inside).abs() > PRECISION {
        let middle = f64::midpoint(inside, outside);
        if is_allowed(middle) {
            inside = middle;
        } else {
            outside = middle;
        }
    }
    inside
}

impl PointerConstraintsHandler for App {
    /// It begins after this batch of events, if the app may have it.
    fn new_constraint(&mut self, _surface: &WlSurface, _pointer: &PointerHandle<Self>) {}

    /// The app draws a pointer of its own. Once the lock ends, go on from there.
    fn cursor_position_hint(
        &mut self,
        surface: &WlSurface,
        pointer: &PointerHandle<Self>,
        location: Point<f64, Logical>,
    ) {
        let is_locked = self
            .constraint()
            .is_some_and(|held| held.is_active && held.is_lock && held.surface == *surface);
        let under = self.surface_under_pointer(pointer.current_location());
        let Some((_, corner)) = under.filter(|(under, _)| is_locked && under == surface) else {
            return;
        };
        let point = corner + location;
        if self.is_pointable(surface, None, point) {
            pointer.set_location(point);
        }
    }
}

delegate_pointer_constraints!(App);
delegate_relative_pointer!(App);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_confined_pointer_slides_along_the_edge() {
        // An L, 100 by 100 without its top right quarter.
        let is_allowed = |point: Point<f64, Logical>| {
            let is_in = |x: f64| (0.0..100.0).contains(&x);
            is_in(point.x) && is_in(point.y) && !(point.x >= 50.0 && point.y < 50.0)
        };
        let go = |from: (f64, f64), to: (f64, f64)| {
            let end = slide(from.into(), to.into(), is_allowed);
            assert!(is_allowed(end));
            (end.x, end.y)
        };
        let is_near = |at: f64, edge: f64| (edge - at) > 0.0 && (edge - at) <= PRECISION;

        assert_eq!(go((10.0, 10.0), (20.0, 90.0)), (20.0, 90.0));
        let (x, y) = go((10.0, 80.0), (900.0, 85.0));
        assert!(is_near(x, 100.0) && y == 85.0);
        let (x, y) = go((10.0, 10.0), (900.0, 20.0));
        assert!(is_near(x, 50.0) && y == 20.0);
        // Pushing on does not get it over the edge.
        assert_eq!(go((x, y), (x + 900.0, y)), (x, y));
        assert_eq!(go((0.0, 0.0), (-5.0, -5.0)), (0.0, 0.0));
    }
}
