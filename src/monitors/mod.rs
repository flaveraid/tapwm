//! The screens: the one of the tablet and the monitors that are plugged in.
//!
//! Each has its own strip of windows, and more, see [`Monitor`]. [`Monitors`] has all of them, and
//! knows which one is in use, which is the tablet's and which has the mouse pointer. Code that is
//! about one screen says which: it is a method of [`Monitor`], is given one, or is given the number
//! of one if it changes more than that screen. A screen can be gone by the time that its number is
//! used, and then there is nothing to do.
//!
//! Places on a screen are measured from its own corner. Only the mouse pointer goes from one
//! to the other, so its place is measured from the corner of the tablet's screen.

use std::time::Duration;

use serde::{de::IgnoredAny, Deserialize};
use smithay::{
    desktop::{layer_map_for_output, Window, WindowSurfaceType},
    output::{Mode, Output, PhysicalProperties, Scale},
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::{backend::GlobalId, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Physical, Point, Rectangle, Size},
    wayland::seat::WaylandFocus,
};
use tracing::{info, warn};

use crate::{config, floating::Float, presentation::Waiting, state::App, strip::Page};

mod all;
mod monitor;

pub use all::Monitors;
pub use monitor::Monitor;

/// Tells screens apart. They are numbered in the order in which they were connected.
pub type MonitorId = usize;

/// Programs may still ask for a monitor for this long after it is gone.
const GLOBAL_TIME: Duration = Duration::from_secs(5);

/// Where something is, as seen from something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Side {
    Left,
    #[default]
    Right,
    Above,
    Below,
}

impl Side {
    /// The side of `from` that `to` is on.
    pub fn between(from: Rectangle<i32, Logical>, to: Rectangle<i32, Logical>) -> Self {
        let (a, b) = (from, to);
        if b.loc.x >= a.loc.x + a.size.w {
            Self::Right
        } else if b.loc.x + b.size.w <= a.loc.x {
            Self::Left
        } else if b.loc.y < a.loc.y {
            Self::Above
        } else {
            Self::Below
        }
    }
}

/// The settings.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Settings {
    /// Files from when monitors could mirror the tablet can still have this.
    #[serde(rename = "mode")]
    _mode: Option<IgnoredAny>,
    /// Which side of the tablet they are on.
    pub position: Side,
    /// Chosen to suit each when not set.
    pub scale: Option<f64>,
}

impl Settings {
    /// Put numbers that are out of range back to their defaults.
    pub fn check(&mut self, problems: &mut Vec<String>) {
        if let Some(scale) = self.scale.take_if(|scale| !(0.5..=8.0).contains(scale)) {
            problems.push(format!(
                "scale of monitors must be from 0.5 to 8, not {scale}"
            ));
        }
    }
}

/// Windows that share a page, with those that float over them.
pub struct Screenful {
    page: Option<Page<Window>>,
    floats: Vec<Float>,
}

struct MonitorSerial(String);

/// The EDID serial number stored on an output, if any.
pub fn serial_of(output: &Output) -> Option<String> {
    output
        .user_data()
        .get::<MonitorSerial>()
        .map(|serial| serial.0.clone())
}

/// What tells a monitor from others when it is plugged in again.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Identity {
    connector: String,
    model: String,
    serial: Option<String>,
}

impl Identity {
    fn of(output: &Output) -> Self {
        let serial = output.user_data().get::<MonitorSerial>();
        Self {
            connector: output.name(),
            model: output.physical_properties().model,
            serial: serial.map(|serial| serial.0.clone()),
        }
    }

    /// Which of these it is. Without a serial number, only the connector tells it from others of
    /// the same model. Some models have the same number on each, so the connector counts first.
    fn find<'a>(&self, known: impl Iterator<Item = &'a Self> + Clone) -> Option<usize> {
        let is_moved = |other: &Self| {
            self.serial.is_some() && (&self.model, &self.serial) == (&other.model, &other.serial)
        };
        known
            .clone()
            .position(|other| other == self)
            .or_else(|| known.clone().position(is_moved))
    }
}

/// The windows that a monitor had when it was unplugged, from left to right.
#[derive(Debug)]
pub(super) struct Away {
    identity: Identity,
    windows: Vec<Window>,
}

impl App {
    /// The screen that shows a surface, which may be a part or a menu of a window or panel.
    pub fn monitor_showing(&self, surface: &WlSurface) -> Option<&Monitor> {
        self.showing(surface).map(|(monitor, _)| monitor)
    }

    /// The same, with the window if it is one of those on the strip or that float.
    pub fn showing(&self, surface: &WlSurface) -> Option<(&Monitor, Option<Window>)> {
        let root = crate::handlers::surface_root(surface);
        let root = self.root_window_surface(&root)?;
        let window = self
            .monitors
            .windows()
            .find(|w| w.wl_surface().as_deref() == Some(&root));
        if let Some(window) = window {
            return Some((self.monitors.holding(window)?, Some(window.clone())));
        }
        let on_layer = |output: &Output| {
            let map = layer_map_for_output(output);
            let layer = map.layer_for_surface(&root, WindowSurfaceType::TOPLEVEL);
            layer.is_some()
        };
        self.monitors
            .iter()
            .find(|monitor| monitor.output.as_ref().is_some_and(on_layer))
            .map(|monitor| (monitor, None))
    }

    // ---- Where the screens are ----

    /// Put the monitors next to the anchor screen, keeping any explicit positions.
    pub fn place_monitors(&mut self) {
        let has_pointer = self.monitors.with_pointer();
        let pointer = has_pointer
            .place()
            .map(|place| self.input.pointer.current_location() - place.loc.to_f64());
        let Some(anchor_id) = self.monitors.preferred_enabled() else {
            return;
        };
        let specs: Vec<_> = self
            .monitors
            .enabled_iter()
            .filter_map(|monitor| {
                Some(PlacementSpec {
                    id: monitor.id,
                    size: monitor.place()?.size,
                    custom: monitor.custom_position,
                })
            })
            .collect();
        let side = self.settings.config.monitors.position;
        for (id, loc) in layout_rects(&specs, anchor_id, side) {
            if let Some(output) = self.monitors.output_of(id) {
                if loc != output.current_location() {
                    output.change_current_state(None, None, None, Some(loc));
                }
            }
        }
        // It stays where it is on its screen.
        let has_pointer = self.monitors.with_pointer();
        if let (Some(at), Some(place)) = (pointer, has_pointer.place()) {
            self.input
                .pointer
                .set_location(within(place, place.loc.to_f64() + at));
        }
    }

    /// Where the mouse pointer goes that is moved to `point`. It cannot leave the screens.
    pub fn lead_pointer(&mut self, point: Point<f64, Logical>) -> Point<f64, Logical> {
        if let Some(id) = self.monitors.at(point) {
            self.monitors.put_pointer_on(id);
            return point;
        }
        match self.monitors.with_pointer().place() {
            Some(place) => within(place, point),
            None => point,
        }
    }

    // ---- Plugging in and unplugging ----

    /// Announce a screen. The first one is the tablet's own.
    pub fn add_output(
        &mut self,
        name: String,
        physical: PhysicalProperties,
        mode: Mode,
    ) -> MonitorId {
        self.add_output_with_serial(name, physical, mode, None)
    }

    /// Announce a screen with an optional EDID serial number for restoring unplugged windows.
    pub fn add_output_with_serial(
        &mut self,
        name: String,
        physical: PhysicalProperties,
        mode: Mode,
        serial: Option<String>,
    ) -> MonitorId {
        self.add_output_with_modes(name, physical, vec![mode], mode, serial)
    }

    /// Announce a screen with all supported modes, a preferred mode, and an optional EDID serial.
    pub fn add_output_with_modes(
        &mut self,
        name: String,
        physical: PhysicalProperties,
        mut modes: Vec<Mode>,
        preferred: Mode,
        serial: Option<String>,
    ) -> MonitorId {
        if !modes.contains(&preferred) {
            modes.insert(0, preferred);
        }
        let is_first = self.monitors.tablet().output.is_none();
        let scale = if is_first {
            let scale = self.settings.scale();
            Scale::Integer(scale.unwrap_or_else(|| default_scale(physical.size, preferred.size)))
        } else {
            let scale = self.settings.config.monitors.scale;
            exact(scale.unwrap_or_else(|| monitor_scale(physical.size, preferred.size)))
        };
        info!(%name, model = physical.model, size = ?preferred.size, ?scale, "using output");
        let output = Output::new(name, physical);
        if let Some(serial) = serial.filter(|s| !s.is_empty()) {
            output
                .user_data()
                .insert_if_missing_threadsafe(|| MonitorSerial(serial));
        }
        output.set_preferred(preferred);
        let corner = Some((0, 0).into());
        output.change_current_state(Some(preferred), None, Some(scale), corner);
        let global = output.create_global::<App>(&self.display);
        let monitor = if is_first {
            self.monitors.tablet_mut()
        } else {
            self.report(&format!("Monitor connected: {}", monitor_name(&output)));
            self.monitors.add(self.settings.config.separator_width)
        };
        monitor.set_timings(&self.settings.config.animations);
        monitor.global = Some(global);
        monitor.output = Some(output.clone());
        monitor.enabled = true;
        monitor.modes = modes;
        monitor.preferred_mode = Some(preferred);
        monitor.custom_position = None;
        let id = monitor.id;
        self.output_resized(id);
        if !is_first {
            self.return_windows(id, &Identity::of(&output));
        }
        id
    }

    /// Give a monitor the windows that it had before.
    fn return_windows(&mut self, id: MonitorId, identity: &Identity) {
        let Some(away) = self.monitors.take_away(identity) else {
            return;
        };
        let now = self.now();
        for window in &away.windows {
            let screenful = self
                .monitors
                .holding_mut(window)
                .filter(|monitor| monitor.id != id)
                .and_then(|monitor| monitor.take_screenful(window, now));
            // Without one, it is closed by now, or came along with the one before.
            if let (Some(screenful), Some(monitor)) = (screenful, self.monitors.get_mut(id)) {
                let end = monitor.strip.pages().len();
                monitor.put_screenful(screenful, end, now);
            }
        }
        if let Some(monitor) = self.monitors.get_mut(id) {
            monitor.strip.focus_page(0, Duration::ZERO);
            monitor.strip.jump();
        }
    }

    /// Take a monitor's windows to `fallback`, close its layer surfaces, and retire its global.
    fn evacuate_monitor(&mut self, id: MonitorId, fallback: MonitorId, was_in_use: bool) {
        let now = self.now();
        let Some(monitor) = self.monitors.get_mut(id) else {
            return;
        };
        let focused = monitor.focused_window().cloned();
        let mut screenfuls = Vec::new();
        loop {
            let Some(window) = monitor.windows_here().next().cloned() else {
                break;
            };
            let Some(screenful) = monitor.take_screenful(&window, now) else {
                break;
            };
            screenfuls.push(screenful);
        }
        let global = monitor.global.take();
        monitor.lock_screen = crate::lock::LockScreen::default();
        monitor.separator_drag = None;
        monitor.overview.end();
        let output = monitor.output.clone();

        let mut windows = Vec::new();
        if let Some(target) = self.monitors.get_mut(fallback) {
            for screenful in screenfuls {
                windows.extend(screenful.page.iter().flat_map(|p| p.windows()).cloned());
                target.append_screenful(screenful);
            }
            if let Some(window) = focused.filter(|_| was_in_use) {
                target.go_to(&window, now);
            }
        }
        if let Some(global) = global {
            self.retire_global(global);
        }
        self.input.pressed_on.take_if(|on| *on == id);
        self.end_gamma(id);
        if let Some(output) = output {
            let mut map = layer_map_for_output(&output);
            let layers: Vec<_> = map.layers().cloned().collect();
            for layer in layers {
                layer.layer_surface().send_close();
                map.unmap_layer(&layer);
            }
            drop(map);
            let identity = Identity::of(&output);
            self.monitors.remember(Away { identity, windows });
        }
    }

    fn center_pointer_on(&mut self, id: MonitorId) {
        if let Some(place) = self.monitors.get(id).and_then(Monitor::place) {
            let middle = place.loc + place.size.downscale(2).to_point();
            self.input.pointer.set_location(middle.to_f64());
        }
    }

    /// Disable a connected monitor while keeping it known to `wlr-output-management`.
    /// Returns `false` if already disabled or if it is the last enabled screen.
    pub fn disable_monitor(&mut self, id: MonitorId) -> bool {
        if !self.monitors.get(id).is_some_and(|m| m.enabled) {
            return false;
        }
        let was_in_use = self.monitors.in_use().id == id;
        let had_pointer = self.monitors.with_pointer().id == id;
        let Some(fallback) = self.monitors.shift_roles_from(id) else {
            return false;
        };
        if let Some(monitor) = self.monitors.get_mut(id) {
            monitor.enabled = false;
            monitor.frame_pending = false;
            monitor.waiting = Waiting::default();
            monitor.needs_redraw = false;
        }
        if id == self.monitors.tablet().id {
            self.touch_cancelled();
            self.pen_left(self.now());
        }
        self.evacuate_monitor(id, fallback, was_in_use);
        self.place_monitors();
        if had_pointer {
            self.center_pointer_on(fallback);
        }
        self.monitors.redraw_all();
        true
    }

    /// Re-enable a previously disabled monitor, announcing its `wl_output` global again.
    pub fn enable_monitor(&mut self, id: MonitorId) {
        let Some(output) = self
            .monitors
            .get(id)
            .filter(|m| !m.enabled)
            .and_then(|m| m.output.clone())
        else {
            return;
        };
        let global = output.create_global::<App>(&self.display);
        if let Some(monitor) = self.monitors.get_mut(id) {
            monitor.enabled = true;
            monitor.global = Some(global);
            monitor.needs_redraw = true;
        }
        self.output_resized(id);
        self.scale_changed(id);
        self.return_windows(id, &Identity::of(&output));
        self.monitors.redraw_all();
    }

    /// A screen was unplugged. Returns false if it is the only one, which is kept.
    pub fn remove_output(&mut self, id: MonitorId) -> bool {
        let Some(output) = self.remove_monitor(id) else {
            return false;
        };
        self.report(&format!("Monitor disconnected: {}", monitor_name(&output)));
        true
    }

    /// Take a monitor away from programs, and its windows to an enabled screen.
    fn remove_monitor(&mut self, id: MonitorId) -> Option<Output> {
        let was_in_use = self.monitors.in_use().id == id;
        let had_pointer = self.monitors.with_pointer().id == id;
        let fallback = self
            .monitors
            .enabled_iter()
            .find(|m| m.id != id)
            .or_else(|| self.monitors.iter().find(|m| m.id != id))?
            .id;
        // If unplugging the last enabled monitor in clamshell mode, wake the remaining one.
        let need_wake = !self.monitors.get(fallback)?.enabled;
        if need_wake {
            self.enable_monitor(fallback);
        }
        self.evacuate_monitor(id, fallback, was_in_use);
        let monitor = self.monitors.remove(id)?;
        self.place_monitors();
        if had_pointer {
            self.center_pointer_on(self.monitors.with_pointer().id);
        }
        self.monitors.redraw_all();
        monitor.output
    }

    /// Stop offering a screen to programs. Some may be about to ask for it, so it goes in two
    /// steps.
    fn retire_global(&self, global: GlobalId) {
        self.display.disable_global::<App>(global.clone());
        let timer = Timer::from_duration(GLOBAL_TIME);
        let timer = self.loop_handle.insert_source(timer, move |_, _, app| {
            app.display.remove_global::<App>(global.clone());
            TimeoutAction::Drop
        });
        if let Err(err) = timer {
            warn!(%err, "could not forget a monitor");
        }
    }

    /// The settings may put the monitors elsewhere.
    pub fn use_monitor_settings(&mut self, before: &config::Config) {
        let (old, new) = (&before.monitors, self.settings.config.monitors.clone());
        if old.position != new.position {
            for monitor in self.monitors.iter_mut() {
                monitor.custom_position = None;
            }
        }
        if old.scale != new.scale {
            let tablet = self.monitors.tablet().id;
            for id in self.monitors.ids() {
                let Some(output) = self.monitors.output_of(id).filter(|_| id != tablet) else {
                    continue;
                };
                let Some(mode) = output.current_mode() else {
                    continue;
                };
                let physical = output.physical_properties().size;
                let next = new
                    .scale
                    .unwrap_or_else(|| monitor_scale(physical, mode.size));
                output.change_current_state(None, None, Some(exact(next)), None);
                self.output_resized(id);
                self.scale_changed(id);
            }
        }
        self.place_monitors();
    }

    // ---- Moving windows between screens ----

    /// Move the screenful that a window is on to be number `index` on a screen.
    pub fn move_screenful(&mut self, window: &Window, to: MonitorId, index: usize) {
        let now = self.now();
        // It may be gone.
        let is_there = self.monitors.get(to).is_some();
        let Some(from) = self.monitors.holding_mut(window).filter(|_| is_there) else {
            return;
        };
        if from.id == to {
            if let Some(page) = from.page_with(window) {
                from.strip.move_page(page, index);
            }
            from.needs_redraw = true;
            self.report("Window moved");
            return;
        }
        let screenful = from.take_screenful(window, now);
        if let (Some(screenful), Some(there)) = (screenful, self.monitors.get_mut(to)) {
            there.put_screenful(screenful, index, now);
            self.report_move(to);
        }
    }

    fn report_move(&self, to: MonitorId) {
        let name = self
            .monitors
            .output_of(to)
            .map(monitor_name)
            .unwrap_or_default();
        self.report(&format!("Window moved to {name}"));
    }

    /// Go to the next screen.
    pub fn go_to_next_monitor(&mut self) {
        let Some(next) = self.monitors.next() else {
            self.report("There is no other monitor");
            return;
        };
        self.focused_layer = None;
        self.monitors.use_one(next);
        let name = self
            .monitors
            .output_of(next)
            .map(monitor_name)
            .unwrap_or_default();
        self.report(&format!("Now on {name}"));
    }

    /// Take the window that has focus to the next screen, and go there too.
    pub fn move_to_next_monitor(&mut self) {
        let Some(next) = self.monitors.next() else {
            self.report("There is no other monitor");
            return;
        };
        let now = self.now();
        let here = self.monitors.in_use_mut();
        let Some(window) = here.focused_window().cloned() else {
            return;
        };
        // A dialog stays with its window.
        let window = here.floats.window_below(&window).cloned().unwrap_or(window);
        let is_open = here.overview.is_open();
        let Some(screenful) = here.take_one(&window, now) else {
            return;
        };
        if let Some(there) = self.monitors.get_mut(next) {
            let index = there.strip.next_page();
            there.put_screenful(screenful, index, now);
        }
        self.report_move(next);
        if !is_open {
            self.focused_layer = None;
            self.monitors.use_one(next);
        }
    }
}

impl Screenful {
    fn windows(&self) -> impl Iterator<Item = &Window> {
        let page = self.page.iter().flat_map(|page| page.windows());
        page.chain(self.floats.iter().map(Float::window))
    }
}

/// What to call a monitor.
pub fn monitor_name(output: &Output) -> String {
    let model = output.physical_properties().model;
    if model.is_empty() || model == "Unknown" {
        output.name()
    } else {
        model
    }
}

#[derive(Clone, Copy)]
struct PlacementSpec {
    id: MonitorId,
    size: Size<i32, Logical>,
    custom: Option<Point<i32, Logical>>,
}

/// Lay out enabled monitors, honoring explicit positions and moving auto-placed screens beside
/// any colliding rectangle so they do not overlap.
fn layout_rects(
    specs: &[PlacementSpec],
    anchor_id: MonitorId,
    side: Side,
) -> Vec<(MonitorId, Point<i32, Logical>)> {
    let mut occupied: Vec<Rectangle<i32, Logical>> = specs
        .iter()
        .filter_map(|spec| Some(Rectangle::new(spec.custom?, spec.size)))
        .collect();
    let mut before: Option<Rectangle<i32, Logical>> = specs
        .iter()
        .find(|spec| spec.id == anchor_id)
        .and_then(|spec| Some(Rectangle::new(spec.custom?, spec.size)));
    let mut placed = Vec::with_capacity(specs.len());
    for spec in specs {
        if let Some(loc) = spec.custom {
            placed.push((spec.id, loc));
            continue;
        }
        let mut rect = match before {
            Some(prev) if spec.id != anchor_id => beside(prev, spec.size, side),
            _ => Rectangle::new(Point::default(), spec.size),
        };
        while let Some(hit) = occupied.iter().find(|other| other.overlaps(rect)).copied() {
            rect = beside(hit, spec.size, side);
        }
        occupied.push(rect);
        before = Some(rect);
        placed.push((spec.id, rect.loc));
    }
    placed
}

/// A place of this size on one side of another, with the middles in line.
fn beside(
    other: Rectangle<i32, Logical>,
    size: Size<i32, Logical>,
    side: Side,
) -> Rectangle<i32, Logical> {
    let middle = other.loc + (other.size - size).downscale(2).to_point();
    let corner = match side {
        Side::Left => (other.loc.x - size.w, middle.y),
        Side::Right => (other.loc.x + other.size.w, middle.y),
        Side::Above => (middle.x, other.loc.y - size.h),
        Side::Below => (middle.x, other.loc.y + other.size.h),
    };
    Rectangle::new(corner.into(), size)
}

/// The nearest point that is still on a screen.
fn within(place: Rectangle<i32, Logical>, point: Point<f64, Logical>) -> Point<f64, Logical> {
    let place = place.to_f64();
    let last = place.loc + (place.size - Size::from((1.0, 1.0))).to_point();
    (
        point.x.clamp(place.loc.x, last.x.max(place.loc.x)),
        point.y.clamp(place.loc.y, last.y.max(place.loc.y)),
    )
        .into()
}

pub fn exact(scale: f64) -> Scale {
    if scale.fract() == 0.0 {
        Scale::Integer(scale as i32)
    } else {
        Scale::Fractional(scale)
    }
}

fn dots_per_inch(
    millimetres: Size<i32, smithay::utils::Raw>,
    pixels: Size<i32, Physical>,
) -> Option<f64> {
    (millimetres.w > 0).then(|| f64::from(pixels.w) * 25.4 / f64::from(millimetres.w))
}

/// Use 2x on high-density panels, which includes every Surface.
fn default_scale(millimetres: Size<i32, smithay::utils::Raw>, pixels: Size<i32, Physical>) -> i32 {
    match dots_per_inch(millimetres, pixels) {
        Some(dpi) if dpi >= 180.0 => 2,
        _ => 1,
    }
}

/// The same for monitors. Those with 4K are often in between.
fn monitor_scale(millimetres: Size<i32, smithay::utils::Raw>, pixels: Size<i32, Physical>) -> f64 {
    match dots_per_inch(millimetres, pixels) {
        Some(dpi) if dpi >= 180.0 => 2.0,
        Some(dpi) if dpi >= 130.0 && pixels.w >= 2560 => 1.5,
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_density_is_scaled() {
        assert_eq!(default_scale((260, 173).into(), (2736, 1824).into()), 2);
        assert_eq!(default_scale((527, 296).into(), (1920, 1080).into()), 1);
        assert_eq!(default_scale((0, 0).into(), (1920, 1080).into()), 1);
        // 24 and 27 inch with 4K, and a portable one with 1080p.
        assert_eq!(monitor_scale((527, 296).into(), (3840, 2160).into()), 2.0);
        assert_eq!(monitor_scale((597, 336).into(), (3840, 2160).into()), 1.5);
        assert_eq!(monitor_scale((344, 194).into(), (1920, 1080).into()), 1.0);
    }

    #[test]
    fn monitors_touch_the_side_they_are_on() {
        let tablet = Rectangle::from_size((600, 400).into());
        for side in [Side::Left, Side::Right, Side::Above, Side::Below] {
            let monitor = beside(tablet, (1000, 800).into(), side);
            assert!(!tablet.overlaps(monitor), "{side:?}");
            assert_eq!(Side::between(tablet, monitor), side);
            // Crossing over in the middle leads there.
            let step = match side {
                Side::Left => (-1, 200),
                Side::Right => (600, 200),
                Side::Above => (300, -1),
                Side::Below => (300, 400),
            };
            assert!(monitor.contains(Point::from(step)), "{side:?}");
        }
    }

    #[test]
    fn auto_placed_anchor_moves_beside_custom_origin() {
        let spec = |id, size: (i32, i32), custom: Option<(i32, i32)>| PlacementSpec {
            id,
            size: size.into(),
            custom: custom.map(Into::into),
        };
        let edp = spec(0, (1368, 912), None);
        let dp = spec(1, (1080, 1920), Some((0, 0)));
        let placed = layout_rects(
            &[
                spec(0, (1368, 912), None),
                spec(1, (1080, 1920), Some((0, 0))),
            ],
            0,
            Side::Right,
        );
        assert_eq!(placed, vec![(0, (1080, 504).into()), (1, (0, 0).into())]);

        // Non-overlapping custom position leaves anchor at (0, 0).
        let dp_right = spec(1, (1080, 1920), Some((1368, 0)));
        let placed = layout_rects(&[edp, dp_right], 0, Side::Right);
        assert_eq!(placed, vec![(0, (0, 0).into()), (1, (1368, 0).into())]);

        // Two explicit positions are respected verbatim.
        let edp_custom = spec(0, (1368, 912), Some((0, 0)));
        let placed = layout_rects(&[edp_custom, dp], 0, Side::Right);
        assert_eq!(placed, vec![(0, (0, 0).into()), (1, (0, 0).into())]);
    }

    #[test]
    fn monitors_are_known_again() {
        let monitor = |connector: &str, model: &str, serial: Option<&str>| Identity {
            connector: connector.into(),
            model: model.into(),
            serial: serial.map(Into::into),
        };
        let known = [
            monitor("DP-1", "Same", Some("1")),
            monitor("DP-2", "Same", Some("1")),
            monitor("DP-3", "Own", Some("7")),
            monitor("DP-4", "None", None),
        ];
        let find = |connector, model, serial| monitor(connector, model, serial).find(known.iter());
        assert_eq!(find("DP-2", "Same", Some("1")), Some(1));
        // On another connector, if it has a number.
        assert_eq!(find("DP-9", "Own", Some("7")), Some(2));
        assert_eq!(find("DP-4", "None", None), Some(3));
        assert_eq!(find("DP-9", "None", None), None);
        // Others on a connector that was in use.
        assert_eq!(find("DP-3", "Own", Some("8")), None);
        assert_eq!(find("DP-4", "Other", None), None);
    }
}
