//! The protocol by which programs ask for what is behind their windows and panels to be blurred
//! (ext-background-effect). How that looks is in `blur.rs`.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use smithay::{
    reexports::{
        wayland_protocols::ext::background_effect::v1::server::{
            ext_background_effect_manager_v1::{
                self, Capability, Error as ManagerError, ExtBackgroundEffectManagerV1,
            },
            ext_background_effect_surface_v1::{
                self, Error as SurfaceError, ExtBackgroundEffectSurfaceV1,
            },
        },
        wayland_server::{
            protocol::wl_surface::WlSurface, Client, DataInit, Dispatch, DisplayHandle,
            GlobalDispatch, New, Resource, Weak,
        },
    },
    utils::{Logical, Rectangle},
    wayland::compositor::{
        get_region_attributes, with_states, Cacheable, RectangleKind, RegionAttributes,
    },
};

use crate::state::App;

type Area = Rectangle<i32, Logical>;

/// The part of a surface that has a blurred background, as areas that do not overlap.
#[derive(Debug, Clone)]
struct Region(Arc<[Area]>);

impl Default for Region {
    fn default() -> Self {
        Self(Arc::new([]))
    }
}

impl Cacheable for Region {
    fn commit(&mut self, _display: &DisplayHandle) -> Self {
        self.clone()
    }

    fn merge_into(self, into: &mut Self, _display: &DisplayHandle) {
        *into = self;
    }
}

/// Marks a surface that has an object for its background.
#[derive(Default)]
struct HasEffect(AtomicBool);

/// Where the background of a surface is to be blurred.
pub fn region_of(surface: &WlSurface) -> Arc<[Area]> {
    with_states(surface, |states| {
        let mut state = states.cached_state.get::<Region>();
        state.current().0.clone()
    })
}

fn set_region(surface: &WlSurface, region: Region) {
    with_states(surface, |states| {
        *states.cached_state.get::<Region>().pending() = region;
    });
}

fn without_overlap(region: &RegionAttributes) -> Vec<Area> {
    let mut areas = Vec::new();
    for (kind, area) in &region.rects {
        match kind {
            RectangleKind::Add => {
                let new = Rectangle::subtract_rects_many([*area], areas.iter().copied());
                areas.extend(new);
            }
            RectangleKind::Subtract => {
                areas = Rectangle::subtract_rects_many_in_place(areas, [*area]);
            }
        }
    }
    areas.retain(|area| !area.is_empty());
    areas
}

pub fn create_global(display: &DisplayHandle) {
    display.create_global::<App, ExtBackgroundEffectManagerV1, _>(1, ());
}

impl GlobalDispatch<ExtBackgroundEffectManagerV1, ()> for App {
    fn bind(
        _app: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ExtBackgroundEffectManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ()).capabilities(Capability::Blur);
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for App {
    fn request(
        _app: &mut Self,
        _client: &Client,
        manager: &ExtBackgroundEffectManagerV1,
        request: ext_background_effect_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let ext_background_effect_manager_v1::Request::GetBackgroundEffect { id, surface } =
            request
        else {
            // The only other one is to destroy it.
            return;
        };
        let had_one = with_states(&surface, |states| {
            states
                .data_map
                .insert_if_missing_threadsafe(HasEffect::default);
            let mark = states.data_map.get::<HasEffect>();
            mark.is_some_and(|mark| mark.0.swap(true, Ordering::Relaxed))
        });
        data_init.init(id, surface.downgrade());
        if had_one {
            manager.post_error(
                ManagerError::BackgroundEffectExists,
                "the surface already has a background effect",
            );
        }
    }
}

impl Dispatch<ExtBackgroundEffectSurfaceV1, Weak<WlSurface>> for App {
    fn request(
        _app: &mut Self,
        _client: &Client,
        effect: &ExtBackgroundEffectSurfaceV1,
        request: ext_background_effect_surface_v1::Request,
        surface: &Weak<WlSurface>,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use ext_background_effect_surface_v1::Request;
        let surface = surface.upgrade();
        match (request, surface) {
            (Request::SetBlurRegion { region }, Ok(surface)) => {
                let areas = region.map(|region| without_overlap(&get_region_attributes(&region)));
                set_region(&surface, Region(areas.unwrap_or_default().into()));
            }
            (Request::SetBlurRegion { .. }, Err(_)) => {
                effect.post_error(SurfaceError::SurfaceDestroyed, "the surface is gone");
            }
            (Request::Destroy, Ok(surface)) => {
                set_region(&surface, Region::default());
                with_states(&surface, |states| {
                    if let Some(mark) = states.data_map.get::<HasEffect>() {
                        mark.0.store(false, Ordering::Relaxed);
                    }
                });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_become_areas_without_overlap() {
        use RectangleKind::{Add, Subtract};
        let area = |x, y, w, h| Rectangle::new((x, y).into(), (w, h).into());
        let region = RegionAttributes {
            rects: vec![
                (Add, area(0, 0, 10, 10)),
                (Add, area(5, 5, 10, 10)),
                (Subtract, area(2, 2, 6, 6)),
                (Add, area(3, 3, 1, 1)),
            ],
        };
        let areas = without_overlap(&region);
        for x in -1..17 {
            for y in -1..17 {
                let count = areas.iter().filter(|area| area.contains((x, y))).count();
                assert_eq!(count, region.contains((x, y)).into(), "{x} {y}");
            }
        }
    }
}
