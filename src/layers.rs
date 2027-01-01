//! Launchers, panels and on-screen keyboards, which draw above or below the
//! windows instead of going on the strip (the wlr-layer-shell protocol).

use std::sync::atomic::{AtomicBool, Ordering};

use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    delegate_layer_shell,
    desktop::{
        find_popup_root_surface, get_popup_toplevel_coords, layer_map_for_output, LayerSurface,
        PopupKind, Window, WindowSurfaceType,
    },
    output::Output,
    reexports::wayland_server::{
        protocol::{wl_output::WlOutput, wl_surface::WlSurface},
        Resource,
    },
    utils::{Logical, Point, Rectangle},
    wayland::{
        compositor::{add_pre_commit_hook, with_states},
        shell::{
            wlr_layer::{
                Anchor, ExclusiveZone, KeyboardInteractivity, Layer,
                LayerSurface as WlrLayerSurface, LayerSurfaceCachedState, LayerSurfaceData,
                WlrLayerShellHandler, WlrLayerShellState,
            },
            xdg::PopupSurface,
        },
    },
};
use tracing::warn;

use crate::{
    animation::Kind,
    monitors::{Monitor, MonitorId},
    state::{has_caught_up, App},
};

/// Layers drawn above the windows, topmost first.
pub const ABOVE: [Layer; 2] = [Layer::Overlay, Layer::Top];
/// Layers drawn below the windows, topmost first.
pub const BELOW: [Layer; 2] = [Layer::Bottom, Layer::Background];

/// Special handling requested for a layer surface by a connected bar client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerRole {
    /// Placed on the empty page and moves along with the strip.
    EmptyPage,
    /// Animated by its owning client rather than by `panels.rs`.
    SelfAnimated,
}

#[derive(Default)]
struct SurfaceRoles {
    empty_page: AtomicBool,
    self_animated: AtomicBool,
}

/// Marks a layer surface with a role requested by its owning bar client.
pub fn set_layer_role(surface: &WlSurface, role: LayerRole) {
    with_states(surface, |states| {
        states
            .data_map
            .insert_if_missing_threadsafe(SurfaceRoles::default);
        if let Some(roles) = states.data_map.get::<SurfaceRoles>() {
            match role {
                LayerRole::EmptyPage => roles.empty_page.store(true, Ordering::Relaxed),
                LayerRole::SelfAnimated => roles.self_animated.store(true, Ordering::Relaxed),
            }
        }
    });
}

pub fn is_empty_page(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        states
            .data_map
            .get::<SurfaceRoles>()
            .is_some_and(|roles| roles.empty_page.load(Ordering::Relaxed))
    })
}

pub fn is_self_animated(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        states
            .data_map
            .get::<SurfaceRoles>()
            .is_some_and(|roles| roles.self_animated.load(Ordering::Relaxed))
    })
}

/// Marks a surface that was a layer surface and is no longer.
#[derive(Default)]
struct Retired(AtomicBool);

/// Lets programs use a surface after taking it off its layer, as some launchers do.
/// Smithay goes on checking the size, which is 0 by then, and would
/// disconnect the program. Must be called before the surface gets its role, so that
/// this runs before that check.
pub fn allow_retired_layers(surface: &WlSurface) {
    add_pre_commit_hook::<App, _>(surface, |_app, _display, surface| {
        with_states(surface, |states| {
            let retired = states.data_map.get::<Retired>();
            if retired.is_some_and(|retired| retired.0.load(Ordering::Relaxed)) {
                let mut layer = states.cached_state.get::<LayerSurfaceCachedState>();
                layer.pending().size = (1, 1).into();
            }
        });
    });
}

fn set_retired(surface: &WlSurface, retired: bool) {
    with_states(surface, |states| {
        states
            .data_map
            .insert_if_missing_threadsafe(Retired::default);
        if let Some(mark) = states.data_map.get::<Retired>() {
            if mark.0.swap(retired, Ordering::Relaxed) && !retired {
                let mut layer = states.cached_state.get::<LayerSurfaceCachedState>();
                layer.pending().size = (0, 0).into();
            }
        }
    });
}

impl WlrLayerShellHandler for App {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.protocols.layer_shell
    }

    fn new_layer_surface(
        &mut self,
        surface: WlrLayerSurface,
        output: Option<WlOutput>,
        _layer: Layer,
        namespace: String,
    ) {
        set_retired(surface.wl_surface(), false);
        // Keys have to be where fingers can reach them. Everything else goes where it wants, or
        // to the screen in use.
        let client = surface.wl_surface().client();
        let monitor = if client.is_some_and(|client| self.is_own_on_screen_keyboard(&client)) {
            let tablet = self.monitors.tablet();
            if tablet.enabled {
                tablet
            } else {
                self.monitors.in_use()
            }
        } else {
            let wanted = output.and_then(|output| self.monitors.with_output(&output));
            wanted.unwrap_or_else(|| self.monitors.in_use())
        };
        let Some(output) = &monitor.output else {
            surface.send_close();
            return;
        };
        let layer = LayerSurface::new(surface, namespace);
        layer.with_surfaces(|_, states| monitor.send_scale(states));
        if let Err(err) = layer_map_for_output(output).map_layer(&layer) {
            warn!(%err, "could not add a layer surface");
        }
    }

    fn new_popup(&mut self, _parent: WlrLayerSurface, popup: PopupSurface) {
        // It was placed before its parent was known, so place it again.
        let positioner = popup.with_pending_state(|state| state.positioner);
        self.place_popup(&popup, positioner);
    }

    fn layer_destroyed(&mut self, surface: WlrLayerSurface) {
        set_retired(surface.wl_surface(), true);
        for id in self.monitors.ids() {
            let Some(output) = self.monitors.output_of(id) else {
                continue;
            };
            let mut map = layer_map_for_output(output);
            let layer = map
                .layers()
                .find(|layer| *layer.layer_surface() == surface)
                .cloned();
            let Some(layer) = layer else { continue };
            map.unmap_layer(&layer);
            drop(map);
            self.update_usable_area(id);
            self.monitors.redraw(id);
        }
    }
}

delegate_layer_shell!(App);

impl Monitor {
    /// Layer surfaces of this screen on the given layers with their positions, in the order
    /// given and newest first within a layer.
    pub fn layers(&self, wanted: &[Layer]) -> Vec<(LayerSurface, Point<f64, Logical>)> {
        let Some(output) = &self.output else {
            return Vec::new();
        };
        let placed = |(layer, origin): (LayerSurface, Point<i32, Logical>)| {
            let mut origin = origin.to_f64();
            if is_empty_page(layer.wl_surface()) {
                origin += self.empty_page_offset();
            }
            (layer, origin)
        };
        layers_of(output, wanted).into_iter().map(placed).collect()
    }

    pub fn layer_surface_under(
        &self,
        wanted: &[Layer],
        point: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        self.layers(wanted).into_iter().find_map(|(layer, origin)| {
            let (surface, offset) = layer.surface_under(point - origin, WindowSurfaceType::ALL)?;
            Some((surface, origin + offset.to_f64()))
        })
    }

    /// Whether the windows on screen have drawn themselves at their latest size.
    pub fn is_filled(&self) -> bool {
        let mut visible = self.strip.visible();
        visible.all(|placed| has_caught_up(placed.item))
    }

    /// The surface a bar placed on the empty page. Keys go there, because there is
    /// nothing else to type into.
    pub fn list_of_apps(&self) -> Option<LayerSurface> {
        let layers = self.layers(&BELOW).into_iter().map(|(layer, _)| layer);
        layers
            .filter(|layer| is_empty_page(layer.wl_surface()))
            .find(|layer| layer.can_receive_keyboard_focus() && has_content(layer.wl_surface()))
    }

    /// Area of this screen in the coordinates of the popup's parent, which is `window` if that
    /// is one, to keep it visible.
    pub fn screen_around(
        &self,
        popup: &PopupKind,
        window: Option<&Window>,
    ) -> Rectangle<i32, Logical> {
        self.around_popup(popup, window, Rectangle::from_size(self.output_size()))
    }

    /// The same for a part of the screen.
    pub fn around_popup(
        &self,
        popup: &PopupKind,
        window: Option<&Window>,
        mut area: Rectangle<i32, Logical>,
    ) -> Rectangle<i32, Logical> {
        let of_window = |window| {
            let on_strip = || self.strip.placed().find(|placed| placed.item == window);
            self.float_place(window)
                .or_else(|| on_strip().map(|placed| self.slot(&placed)))
                .map(|place| place.loc.to_i32_round())
        };
        let of_layer = || {
            let root = find_popup_root_surface(popup).ok()?;
            let map = layer_map_for_output(self.output.as_ref()?);
            let layer = map.layer_for_surface(&root, WindowSurfaceType::TOPLEVEL)?;
            Some(map.layer_geometry(layer)?.loc)
        };
        let origin = window.and_then(of_window).or_else(of_layer);
        area.loc -= origin.unwrap_or(self.usable.loc) + get_popup_toplevel_coords(popup);
        area
    }
}

impl App {
    /// Layer surfaces of all screens on the given layers. The screen in use comes first.
    fn all_layers(&self, wanted: &[Layer]) -> Vec<LayerSurface> {
        self.monitors
            .from_in_use()
            .filter_map(|monitor| monitor.output.as_ref())
            .flat_map(|output| layers_of(output, wanted))
            .map(|(layer, _)| layer)
            .collect()
    }

    /// Handle a commit if the surface is a layer surface.
    pub fn commit_layer(&mut self, surface: &WlSurface) -> bool {
        let of_monitor = |monitor: &Monitor| {
            let mut map = layer_map_for_output(monitor.output.as_ref()?);
            let layer = map.layer_for_surface(surface, WindowSurfaceType::TOPLEVEL);
            let layer = layer.cloned()?;
            map.arrange();
            Some((monitor.id, layer))
        };
        let Some((id, layer)) = self.monitors.iter().find_map(of_monitor) else {
            return false;
        };
        let configured = with_states(surface, |states| {
            states
                .data_map
                .get::<LayerSurfaceData>()
                .and_then(|data| data.lock().ok().map(|data| data.initial_configure_sent))
                .unwrap_or(true)
        });
        if !configured {
            layer.layer_surface().send_configure();
        }
        self.update_usable_area(id);
        true
    }

    /// Panels can reserve space along an edge. Fit the windows into the rest.
    pub fn update_usable_area(&mut self, id: MonitorId) {
        let Some(monitor) = self.monitors.get(id) else {
            return;
        };
        let Some(usable) = self.unreserved_area(monitor, false) else {
            return;
        };
        // Ignore panels that claim everything.
        if usable != monitor.usable && usable.size.w > 0 && usable.size.h > 0 {
            if let Some(monitor) = self.monitors.get_mut(id) {
                monitor.usable = usable;
            }
            self.resize_windows(id);
        }
    }

    /// A screen without the space that panels reserve. Smithay can work this
    /// out too, but counts panels before they have drawn anything, which leaves
    /// a hole for a moment.
    ///
    /// `over_lock` leaves out only what may show over the lock screen, where it is then.
    pub fn unreserved_area(
        &self,
        monitor: &Monitor,
        over_lock: bool,
    ) -> Option<Rectangle<i32, Logical>> {
        let output = monitor.output.as_ref()?;
        let size = monitor.output_size();
        let (mut left, mut top, mut right, mut bottom) = (0, 0, size.w, size.h);
        let map = layer_map_for_output(output);
        for layer in map.layers() {
            let state = layer.cached_state();
            let ExclusiveZone::Exclusive(amount) = state.exclusive_zone else {
                continue;
            };
            let surface = layer.wl_surface();
            if !has_content(surface)
                || (over_lock && !self.is_allowed_over_lock(surface))
                || self.is_in_motion(monitor, layer)
            {
                continue;
            }
            let Some(mut area) = map.layer_geometry(layer) else {
                continue;
            };
            if over_lock {
                area.loc.y += drop_to_edge(layer, area, size.h);
            }
            let amount = amount as i32;
            let at = |edge| state.anchor.contains(edge);
            // It has to be along one edge, not in a corner or the middle.
            match (
                at(Anchor::LEFT),
                at(Anchor::RIGHT),
                at(Anchor::TOP),
                at(Anchor::BOTTOM),
            ) {
                (l, r, true, false) if l == r => top = top.max(area.loc.y + amount),
                (l, r, false, true) if l == r => {
                    bottom = bottom.min(area.loc.y + area.size.h - amount);
                }
                (true, false, t, b) if t == b => left = left.max(area.loc.x + amount),
                (false, true, t, b) if t == b => {
                    right = right.min(area.loc.x + area.size.w - amount);
                }
                _ => {}
            }
        }
        let size = (right - left, bottom - top);
        (size.0 > 0 && size.1 > 0).then(|| Rectangle::new((left, top).into(), size.into()))
    }

    /// The surface that wants the keyboard ahead of the windows, such as a
    /// launcher.
    pub fn exclusive_layer(&self) -> Option<LayerSurface> {
        self.all_layers(&ABOVE).into_iter().find(|layer| {
            layer.cached_state().keyboard_interactivity == KeyboardInteractivity::Exclusive
                && has_content(layer.wl_surface())
        })
    }

    /// Give the keyboard to a panel that was touched, if it wants it, or back
    /// to the windows.
    pub fn focus_touched_layer(&mut self, touched: Option<&WlSurface>) {
        match touched.and_then(|surface| self.layer_of(surface)) {
            // It may be an on-screen keyboard, which types into whatever has
            // focus, so leave that alone.
            Some(layer) if !layer.can_receive_keyboard_focus() => {}
            layer => self.focused_layer = layer,
        }
    }

    /// The layer surface that a surface, such as its menu, belongs to.
    pub fn layer_of(&self, surface: &WlSurface) -> Option<LayerSurface> {
        let root = self.root_window_surface(surface)?;
        self.all_layers(&ABOVE)
            .into_iter()
            .chain(self.all_layers(&BELOW))
            .find(|layer| *layer.wl_surface() == root)
    }

    pub fn is_on_screen_keyboard(&self, surface: &WlSurface) -> bool {
        self.is_typing_client(surface) && self.layer_of(surface).is_some()
    }

    pub fn is_typing_client(&self, surface: &WlSurface) -> bool {
        let client = surface.client().map(|client| client.id());
        client.is_some_and(|id| self.virtual_keyboards.has(&id))
    }

    /// Whether this moves like an on-screen keyboard. Desktop shells can type as well, so
    /// it has to be at the bottom, too.
    pub fn is_shown_as_keyboard(&self, layer: &LayerSurface) -> bool {
        let anchor = layer.cached_state().anchor;
        anchor.contains(Anchor::BOTTOM)
            && !anchor.contains(Anchor::TOP)
            && self.is_typing_client(layer.wl_surface())
    }

    /// Whether this panel of a screen is still coming in, or is an on-screen keyboard that is about to
    /// go. Windows reach behind it then, so that there is no hole.
    fn is_in_motion(&self, monitor: &Monitor, layer: &LayerSurface) -> bool {
        if self.keyboards.is_hiding() && self.is_typing_client(layer.wl_surface()) {
            return true;
        }
        let kind = if self.is_shown_as_keyboard(layer) {
            Kind::OnScreenKeyboard
        } else {
            Kind::PanelOpen
        };
        let animations = &self.settings.config.animations;
        !animations.timing(kind).is_instant()
            && !self.lock.is_locked()
            && ABOVE.contains(&layer.layer())
            && !monitor.panels.has_arrived(layer, animations)
    }

    /// Whether the on-screen keyboard can slide out of a screen, because the windows have taken its
    /// place. Without an animation it stays until its program has ended.
    pub fn is_keyboard_leaving(&self, monitor: &Monitor) -> bool {
        let timing = self
            .settings
            .config
            .animations
            .timing(Kind::OnScreenKeyboard);
        self.keyboards.is_hiding() && !timing.is_instant() && monitor.is_filled()
    }

    /// Close an open launcher if something else was touched. Returns whether
    /// there was one to close.
    pub fn dismiss_launcher_outside(&mut self, touched: Option<&WlSurface>) -> bool {
        let Some(layer) = self.exclusive_layer() else {
            return false;
        };
        let id = layer.wl_surface().id();
        if touched.is_some_and(|surface| surface.id().same_client_as(&id)) {
            return false;
        }
        // Typing into the launcher.
        if touched.is_some_and(|surface| self.is_on_screen_keyboard(surface)) {
            return false;
        }
        layer.layer_surface().send_close();
        true
    }
}

fn layers_of(output: &Output, wanted: &[Layer]) -> Vec<(LayerSurface, Point<i32, Logical>)> {
    let map = layer_map_for_output(output);
    wanted
        .iter()
        .flat_map(|layer| map.layers_on(*layer).rev())
        .filter_map(|layer| Some((layer.clone(), map.layer_geometry(layer)?.loc)))
        .collect()
}

/// How far down a layer surface at the bottom has to move to be at the edge of the screen.
/// Smithay puts it above the space that a bar reserves, which is empty on the lock screen.
pub fn drop_to_edge(layer: &LayerSurface, area: Rectangle<i32, Logical>, screen: i32) -> i32 {
    let state = layer.cached_state();
    if !state.anchor.contains(Anchor::BOTTOM) || state.anchor.contains(Anchor::TOP) {
        return 0;
    }
    screen - state.margin.bottom - area.loc.y - area.size.h
}

pub fn has_content(surface: &WlSurface) -> bool {
    with_renderer_surface_state(surface, |state| state.buffer().is_some()).unwrap_or(false)
}
