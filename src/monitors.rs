//! The screens: the one of the tablet and the monitors that are plugged in.
//!
//! Each has its own strip of windows, and more, see [`Monitor`]. Most of tapwm deals with
//! one screen at a time. That one lives in `App::monitor`, and the others wait in
//! `App::parked`. [`App::on`] swaps the two to do something on another screen. Whenever tapwm
//! waits for events, it is the turn of the screen in use, which is the one that has the keyboard
//! and gets new windows.
//!
//! Places on a screen are measured from its own corner. Only the mouse pointer goes from one
//! to the other, so its place is measured from the corner of the tablet's screen.
//!
//! A monitor that mirrors the tablet has no windows and apps do not know about it, so it is a
//! [`Mirror`] and not one of these.

use std::time::Duration;

use serde::Deserialize;
use smithay::{
    desktop::{layer_map_for_output, space::SpaceElement, Window, WindowSurfaceType},
    output::{Mode, Output, PhysicalProperties, Scale},
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::{
            backend::GlobalId,
            protocol::{wl_output::WlOutput, wl_surface::WlSurface},
        },
    },
    utils::{Logical, Physical, Point, Rectangle, Size},
    wayland::seat::WaylandFocus,
};
use tracing::{info, warn};

use crate::{
    bar::Bar,
    config,
    floating::{Float, Floats},
    input::Holder,
    lock::LockScreen,
    overview::Overview,
    panels::Panels,
    render::Separator,
    rotation::Rotation,
    state::App,
    strip::{Page, Strip},
};

/// Tells screens apart. They are numbered in the order in which they were connected.
pub type MonitorId = usize;

/// Programs may still ask for a monitor for this long after it is gone.
const GLOBAL_TIME: Duration = Duration::from_secs(5);

/// What to do with a monitor that is plugged in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Use {
    /// It has windows of its own.
    #[default]
    Extend,
    /// It shows the same as the tablet.
    Mirror,
}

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
    pub mode: Use,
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

/// What each screen has its own of.
#[derive(Debug)]
pub struct Monitor {
    pub id: MonitorId,
    pub output: Option<Output>,
    /// What programs find it by.
    pub global: Option<GlobalId>,
    pub needs_redraw: bool,
    pub frame_pending: bool,
    pub usable: Rectangle<i32, Logical>,
    pub strip: Strip<Window>,
    pub floats: Floats,
    pub overview: Overview<Window>,
    pub panels: Panels,
    pub bar: Bar,
    pub separator: Separator,
    pub separator_drag: Option<(Holder, f64)>,
    pub rotation: Rotation,
    pub lock_screen: LockScreen,
}

/// A monitor that shows the same as the tablet.
#[derive(Debug)]
pub struct Mirror {
    pub id: MonitorId,
    /// Programs are not told about it.
    pub output: Output,
    pub needs_redraw: bool,
    pub frame_pending: bool,
}

/// Windows that share a page, with those that float over them.
pub struct Screenful {
    page: Option<Page<Window>>,
    floats: Vec<Float>,
}

struct MonitorSerial(String);

/// The windows that a monitor had when it was unplugged, from left to right.
#[derive(Debug)]
pub struct Away {
    key: String,
    windows: Vec<Window>,
}

impl Monitor {
    /// A screen without an output or windows yet.
    pub fn blank(id: MonitorId, separator_width: i32) -> Self {
        Self {
            id,
            output: None,
            global: None,
            needs_redraw: true,
            frame_pending: false,
            usable: Rectangle::from_size((1, 1).into()),
            strip: Strip::new((1, 1), separator_width),
            floats: Floats::default(),
            overview: Overview::new(),
            panels: Panels::default(),
            bar: Bar::default(),
            separator: Separator::default(),
            separator_drag: None,
            rotation: Rotation::default(),
            lock_screen: LockScreen::default(),
        }
    }
}

impl App {
    // ---- Doing something on one of the screens ----

    /// Make this the screen that everything is about. Returns false if it is gone.
    fn switch_to(&mut self, id: MonitorId) -> bool {
        if id == self.monitor.id {
            return true;
        }
        let Some(index) = self.parked.iter().position(|monitor| monitor.id == id) else {
            return false;
        };
        std::mem::swap(&mut self.monitor, &mut self.parked[index]);
        true
    }

    /// Do something on this screen. Returns `None` if it is gone.
    pub fn on<O>(&mut self, id: MonitorId, what: impl FnOnce(&mut Self) -> O) -> Option<O> {
        let (before, in_use) = (self.monitor.id, self.in_use);
        if !self.switch_to(id) {
            return None;
        }
        let result = what(self);
        // Another one may be in use now.
        let back = if before == in_use {
            self.in_use
        } else {
            before
        };
        if !self.switch_to(back) {
            self.switch_to(self.in_use);
        }
        Some(result)
    }

    /// Do something on every screen.
    pub fn on_each(&mut self, mut what: impl FnMut(&mut Self)) {
        for id in self.monitor_ids() {
            self.on(id, &mut what);
        }
    }

    /// Give this screen the keyboard and new windows.
    pub fn use_monitor(&mut self, id: MonitorId) {
        if id != self.in_use && self.switch_to(id) {
            self.in_use = id;
            // What marks the window that has the keyboard changes on both.
            self.redraw_all();
        }
    }

    pub fn use_this_monitor(&mut self) {
        self.use_monitor(self.monitor.id);
    }

    // ---- Finding things on all screens ----

    /// The screen in use followed by the parked ones.
    pub fn monitors(&self) -> impl Iterator<Item = &Monitor> {
        std::iter::once(&self.monitor).chain(self.parked.iter())
    }

    /// Mutable view of the screen in use followed by the parked ones.
    pub fn monitors_mut(&mut self) -> impl Iterator<Item = &mut Monitor> {
        std::iter::once(&mut self.monitor).chain(self.parked.iter_mut())
    }

    /// All screens, in the order in which they were connected.
    pub fn monitor_ids(&self) -> Vec<MonitorId> {
        let mut ids: Vec<_> = self.monitors().map(|monitor| monitor.id).collect();
        ids.sort_unstable();
        ids
    }

    fn outputs(&self) -> impl Iterator<Item = (MonitorId, &Output)> {
        self.monitors()
            .filter_map(|monitor| Some((monitor.id, monitor.output.as_ref()?)))
    }

    pub fn output_of(&self, id: MonitorId) -> Option<&Output> {
        let output = self.outputs().find(|(monitor, _)| *monitor == id);
        let mirror = || self.mirrors.iter().find(|mirror| mirror.id == id);
        output
            .map(|(_, output)| output)
            .or_else(|| mirror().map(|mirror| &mirror.output))
    }

    /// The screen that a program means.
    pub fn monitor_for(&self, output: &WlOutput) -> Option<MonitorId> {
        let output = Output::from_resource(output)?;
        let found = self.outputs().find(|(_, known)| **known == output);
        found.map(|(id, _)| id)
    }

    /// Every open window on all screens.
    pub fn windows(&self) -> impl Iterator<Item = &Window> {
        self.monitors()
            .flat_map(|monitor| monitor.strip.items().chain(monitor.floats.windows()))
    }

    pub fn monitor_of(&self, window: &Window) -> Option<MonitorId> {
        let has = |strip: &Strip<Window>, floats: &Floats| {
            strip.page_of(window).is_some() || floats.contains(window)
        };
        self.monitors()
            .find(|monitor| has(&monitor.strip, &monitor.floats))
            .map(|monitor| monitor.id)
    }

    /// Do something on the screen that has this window.
    pub fn where_window_is<O>(
        &mut self,
        window: &Window,
        what: impl FnOnce(&mut Self) -> O,
    ) -> Option<O> {
        self.on(self.monitor_of(window)?, what)
    }

    /// The screen that shows a surface, which may be a part or a menu of a window or panel.
    pub fn monitor_showing(&self, surface: &WlSurface) -> Option<MonitorId> {
        self.showing(surface).map(|(monitor, _)| monitor)
    }

    /// The same, with the window if it is one of those on the strip or that float.
    pub fn showing(&self, surface: &WlSurface) -> Option<(MonitorId, Option<Window>)> {
        let root = crate::handlers::surface_root(surface);
        let root = self.root_window_surface(&root)?;
        let window = self
            .windows()
            .find(|w| w.wl_surface().as_deref() == Some(&root));
        if let Some(window) = window {
            return Some((self.monitor_of(window)?, Some(window.clone())));
        }
        let on_layer = |output: &Output| {
            let map = layer_map_for_output(output);
            let layer = map.layer_for_surface(&root, WindowSurfaceType::TOPLEVEL);
            layer.is_some()
        };
        self.outputs()
            .find(|(_, output)| on_layer(output))
            .map(|(id, _)| (id, None))
    }

    // ---- Where the screens are ----

    /// The place of a screen next to the others, in logical pixels.
    fn place_of_monitor(&self, id: MonitorId) -> Option<Rectangle<i32, Logical>> {
        let output = self.output_of(id)?;
        let size = output.current_mode()?.size;
        // In a window, the picture is upside down for OpenGL, which does not count.
        let size = output.current_transform().transform_size(size);
        let scale = output.current_scale().fractional_scale();
        let size = size.to_f64().to_logical(scale).to_i32_round();
        Some(Rectangle::new(output.current_location(), size))
    }

    /// The corner of this screen, as the mouse pointer has it.
    pub fn origin(&self) -> Point<f64, Logical> {
        let output = self.monitor.output.as_ref();
        output
            .map(|output| output.current_location().to_f64())
            .unwrap_or_default()
    }

    /// Put the monitors next to the tablet, one after the other.
    pub fn place_monitors(&mut self) {
        let pointer = self
            .place_of_monitor(self.pointer_on)
            .map(|place| self.pointer.current_location() - place.loc.to_f64());
        let Some(tablet) = self.place_of_monitor(self.tablet) else {
            return;
        };
        let mut before = Rectangle::from_size(tablet.size);
        let side = self.config.monitors.position;
        for id in self.monitor_ids() {
            let Some(place) = self.place_of_monitor(id) else {
                continue;
            };
            let loc = if id == self.tablet {
                Point::default()
            } else {
                before = beside(before, place.size, side);
                before.loc
            };
            if let Some(output) = self.output_of(id) {
                if loc != output.current_location() {
                    output.change_current_state(None, None, None, Some(loc));
                }
            }
        }
        // It stays where it is on its screen.
        if let (Some(at), Some(place)) = (pointer, self.place_of_monitor(self.pointer_on)) {
            self.pointer
                .set_location(within(place, place.loc.to_f64() + at));
        }
    }

    /// Where the mouse pointer goes that is moved to `point`. It cannot leave the screens.
    pub fn lead_pointer(&mut self, point: Point<f64, Logical>) -> Point<f64, Logical> {
        let on = self.monitor_ids().into_iter().find(|id| {
            let place = self.place_of_monitor(*id);
            place.is_some_and(|place| place.to_f64().contains(point))
        });
        if let Some(id) = on {
            if id != self.pointer_on {
                self.on(self.pointer_on, |app| app.monitor.needs_redraw = true);
                self.pointer_on = id;
            }
            return point;
        }
        match self.place_of_monitor(self.pointer_on) {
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
        let is_first = self.monitor.output.is_none();
        let scale = if is_first {
            let scale = self.options.scale.or(self.config.scale);
            Scale::Integer(scale.unwrap_or_else(|| default_scale(physical.size, mode.size)))
        } else {
            let scale = self.config.monitors.scale;
            exact(scale.unwrap_or_else(|| monitor_scale(physical.size, mode.size)))
        };
        info!(%name, model = physical.model, size = ?mode.size, ?scale, "using output");
        let output = Output::new(name, physical);
        if let Some(serial) = serial.filter(|s| !s.is_empty()) {
            output
                .user_data()
                .insert_if_missing_threadsafe(|| MonitorSerial(serial));
        }
        output.set_preferred(mode);
        let corner = Some((0, 0).into());
        output.change_current_state(Some(mode), None, Some(scale), corner);
        if is_first {
            self.monitor.global = Some(output.create_global::<App>(&self.display));
            self.monitor.output = Some(output);
            self.output_resized();
            return self.monitor.id;
        }
        let id = self.next_monitor;
        self.next_monitor += 1;
        self.report(&format!("Monitor connected: {}", monitor_name(&output)));
        if self.mirroring {
            self.add_mirror(id, output);
        } else {
            self.add_monitor(id, output);
        }
        id
    }

    fn add_mirror(&mut self, id: MonitorId, output: Output) {
        self.mirrors.push(Mirror {
            id,
            output,
            needs_redraw: true,
            frame_pending: false,
        });
    }

    /// Give a monitor a strip of its own, with the windows that it had before.
    fn add_monitor(&mut self, id: MonitorId, output: Output) {
        let key = monitor_key(&output);
        self.parked.push(Monitor {
            global: Some(output.create_global::<App>(&self.display)),
            output: Some(output),
            ..Monitor::blank(id, self.config.separator_width)
        });
        self.place_monitors();
        self.on(id, |app| {
            app.set_timings();
            app.output_resized();
        });
        let away = self.away.iter().position(|away| away.key == key);
        let Some(away) = away.map(|index| self.away.swap_remove(index)) else {
            return;
        };
        for window in &away.windows {
            let screenful = self.on(self.tablet, |app| app.take_screenful(window));
            let Some(screenful) = screenful.flatten() else {
                // It is closed by now, or came along with the one before.
                continue;
            };
            self.on(id, |app| {
                let end = app.monitor.strip.pages().len();
                app.put_screenful(screenful, end);
            });
        }
        self.on(id, |app| {
            app.monitor.strip.focus_page(0, Duration::ZERO);
            app.monitor.strip.jump();
        });
    }

    /// A screen was unplugged. Returns false if it is the only one, which is kept.
    pub fn remove_output(&mut self, id: MonitorId) -> bool {
        if let Some(index) = self.mirrors.iter().position(|mirror| mirror.id == id) {
            let mirror = self.mirrors.remove(index);
            self.report(&format!(
                "Monitor disconnected: {}",
                monitor_name(&mirror.output)
            ));
            return true;
        }
        if self.parked.is_empty() && !self.mirrors.is_empty() {
            // There is nothing left to mirror.
            self.set_mirroring(false);
        }
        let Some(output) = self.remove_monitor(id) else {
            return false;
        };
        self.report(&format!("Monitor disconnected: {}", monitor_name(&output)));
        true
    }

    /// Take a monitor away from programs, and its windows to the tablet.
    fn remove_monitor(&mut self, id: MonitorId) -> Option<Output> {
        let rest = self.monitor_ids().into_iter().find(|other| *other != id)?;
        if self.tablet == id {
            self.tablet = rest;
        }
        let now = self.now();
        let (screenfuls, focused) = self.on(id, |app| {
            app.monitor.overview.end();
            let focused = app.focused_window().cloned();
            let mut screenfuls = Vec::new();
            loop {
                let Some(window) = app.windows_here().next().cloned() else {
                    break;
                };
                let Some(screenful) = app.take_screenful(&window) else {
                    break;
                };
                screenfuls.push(screenful);
            }
            (screenfuls, focused)
        })?;
        let was_in_use = self.in_use == id;
        if was_in_use {
            self.use_monitor(self.tablet);
        }
        let pages = screenfuls.iter().filter_map(|s| s.page.as_ref());
        let windows = pages.flat_map(|page| page.windows()).cloned().collect();
        self.on(self.tablet, |app| {
            for screenful in screenfuls {
                app.append_screenful(screenful);
            }
            if let Some(window) = focused.filter(|_| was_in_use) {
                if !app.go_to_float(&window) {
                    app.monitor.strip.focus(&window, now);
                }
            }
        });
        self.switch_to(self.in_use);

        let index = self.parked.iter().position(|monitor| monitor.id == id)?;
        let monitor = self.parked.remove(index);
        if let Some(global) = monitor.global {
            self.retire_global(global);
        }
        if self.pressed_on == Some(id) {
            self.pressed_on = None;
        }
        self.end_gamma(id);
        self.place_monitors();
        if self.pointer_on == id {
            self.pointer_on = self.tablet;
            let place = self.place_of_monitor(self.tablet).unwrap_or_default();
            let middle = place.loc + place.size.downscale(2).to_point();
            self.pointer.set_location(middle.to_f64());
        }
        self.redraw_all();
        let output = monitor.output?;
        let mut map = layer_map_for_output(&output);
        let layers: Vec<_> = map.layers().cloned().collect();
        for layer in layers {
            layer.layer_surface().send_close();
            map.unmap_layer(&layer);
        }
        drop(map);
        let key = monitor_key(&output);
        self.away.retain(|away| away.key != key);
        self.away.push(Away { key, windows });
        Some(output)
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

    // ---- Mirroring ----

    pub fn toggle_mirroring(&mut self) {
        self.set_mirroring(!self.mirroring);
        self.report(if self.mirroring {
            "Monitors mirror the tablet"
        } else {
            "Monitors have their own windows"
        });
    }

    pub fn set_mirroring(&mut self, on: bool) {
        self.mirroring = on;
        if on {
            for id in self.monitor_ids() {
                if id == self.tablet {
                    continue;
                }
                if let Some(output) = self.remove_monitor(id) {
                    self.add_mirror(id, output);
                }
            }
        } else {
            for mirror in std::mem::take(&mut self.mirrors) {
                let scale = self.config.monitors.scale;
                let mode = mirror.output.current_mode();
                let physical = mirror.output.physical_properties().size;
                let scale = scale.or_else(|| Some(monitor_scale(physical, mode?.size)));
                // It had that of the tablet in the meantime.
                let scale = scale.map(exact);
                mirror.output.change_current_state(None, None, scale, None);
                self.add_monitor(mirror.id, mirror.output);
                self.set_frame_pending(mirror.id, mirror.frame_pending);
            }
        }
    }

    /// The settings may put the monitors elsewhere.
    pub fn use_monitor_settings(&mut self, before: &config::Config) {
        let (old, new) = (&before.monitors, self.config.monitors.clone());
        if old.mode != new.mode {
            let mirror = new.mode == Use::Mirror;
            if mirror != self.mirroring {
                self.set_mirroring(mirror);
            }
        }
        if old.scale != new.scale {
            for id in self.monitor_ids() {
                if id == self.tablet {
                    continue;
                }
                self.on(id, |app| {
                    let output = app.monitor.output.as_ref()?;
                    let mode = output.current_mode()?;
                    let physical = output.physical_properties().size;
                    let next = new
                        .scale
                        .unwrap_or_else(|| monitor_scale(physical, mode.size));
                    output.change_current_state(None, None, Some(exact(next)), None);
                    app.output_resized();
                    app.scale_changed();
                    Some(())
                });
            }
        }
        self.place_monitors();
    }

    // ---- Frames ----

    pub fn redraw_all(&mut self) {
        for monitor in self.monitors_mut() {
            monitor.needs_redraw = true;
        }
    }

    /// Note whether a frame is on its way to a screen, which may be a mirror.
    pub fn set_frame_pending(&mut self, id: MonitorId, pending: bool) {
        let monitors = std::iter::once(&mut self.monitor).chain(&mut self.parked);
        if let Some(monitor) = monitors.into_iter().find(|m| m.id == id) {
            monitor.frame_pending = pending;
        } else if let Some(mirror) = self.mirrors.iter_mut().find(|m| m.id == id) {
            mirror.frame_pending = pending;
        }
    }

    /// Show what the tablet shows on the monitors that mirror it.
    pub fn draw_mirrors(&mut self) {
        for index in 0..self.mirrors.len() {
            let mirror = &mut self.mirrors[index];
            if mirror.frame_pending || !std::mem::take(&mut mirror.needs_redraw) {
                continue;
            }
            let (id, output) = (mirror.id, mirror.output.clone());
            let drawn = self.on(self.tablet, |app| {
                let scale = app.monitor.output.as_ref()?.current_scale();
                if output.current_scale().fractional_scale() != scale.fractional_scale() {
                    // Everything is prepared for the tablet and then shrunk or enlarged.
                    output.change_current_state(None, None, Some(scale), None);
                }
                let mut backend = app.backend.take()?;
                let drawn = backend.draw_mirror(app, id);
                app.backend = Some(backend);
                Some(drawn)
            });
            if let Some(Some(Err(err))) = drawn {
                warn!(%err, "could not draw a mirrored frame");
                self.mirrors[index].needs_redraw = true;
                self.wait_one_frame(id);
            }
        }
    }

    // ---- Moving windows between screens ----

    /// The windows that share a page with this one, taken off this screen.
    fn take_screenful(&mut self, window: &Window) -> Option<Screenful> {
        let now = self.now();
        // One may float over the empty screen after the last window.
        let index = match self.page_with(window) {
            Some(index) => index,
            None if self.monitor.floats.contains(window) => usize::MAX,
            None => return None,
        };
        let windows: Vec<_> = self
            .monitor
            .strip
            .pages()
            .get(index)
            .map(|page| page.iter().map(|placed| placed.item.clone()).collect())
            .unwrap_or_default();
        let floats = if windows.is_empty() {
            self.monitor.floats.take_over(None)
        } else {
            let over = windows.iter();
            over.flat_map(|w| self.monitor.floats.take_over(Some(w)))
                .collect()
        };
        let page = self.monitor.strip.take_page(index, now);
        Some(self.leaving(Screenful { page, floats }))
    }

    /// Only this window with what floats over it, taken off this screen.
    fn take_one(&mut self, window: &Window) -> Option<Screenful> {
        let now = self.now();
        if !self.monitor.strip.shares_page(window) {
            return self.take_screenful(window);
        }
        let floats = self.monitor.floats.take_over(Some(window));
        self.monitor.strip.remove(window, now);
        let page = Some(Page::single(window.clone()));
        Some(self.leaving(Screenful { page, floats }))
    }

    fn leaving(&mut self, screenful: Screenful) -> Screenful {
        if let Some(output) = &self.monitor.output {
            for window in screenful.windows() {
                window.output_leave(output);
            }
        }
        self.monitor.needs_redraw = true;
        screenful
    }

    /// Tell windows that they are on this screen now.
    pub fn enter_monitor(&self, window: &Window) {
        if let Some(output) = &self.monitor.output {
            window.output_enter(output, Rectangle::from_size(self.output_size()));
            window.refresh();
        }
        window.with_surfaces(|_, states| self.send_scale(states));
    }

    /// Put windows on this screen as the page at `index`, and show them.
    fn put_screenful(&mut self, screenful: Screenful, index: usize) {
        let now = self.now();
        screenful.windows().for_each(|w| self.enter_monitor(w));
        self.monitor.floats.put(screenful.floats);
        if let Some(page) = screenful.page {
            self.monitor.strip.put_page(page, index, now);
        }
        self.fill_empty_screen();
    }

    /// Put windows after all others on this screen, without going there.
    fn append_screenful(&mut self, screenful: Screenful) {
        screenful.windows().for_each(|w| self.enter_monitor(w));
        self.monitor.floats.put(screenful.floats);
        if let Some(page) = screenful.page {
            self.monitor.strip.append(page);
        }
        self.fill_empty_screen();
    }

    /// Windows may have come to the empty screen after the last one. What floated there
    /// belongs to them now.
    fn fill_empty_screen(&mut self) {
        let focused = self.monitor.strip.focused().cloned();
        if focused.is_some() {
            self.monitor.floats.move_over(None, focused.as_ref());
        }
        self.monitor.needs_redraw = true;
    }

    /// Move the screenful that a window is on to be number `index` on a screen.
    pub fn move_screenful(&mut self, window: &Window, to: MonitorId, index: usize) {
        let Some(from) = self.monitor_of(window) else {
            return;
        };
        if from == to {
            self.on(from, |app| {
                if let Some(page) = app.page_with(window) {
                    app.monitor.strip.move_page(page, index);
                }
                app.monitor.needs_redraw = true;
            });
            self.report("Window moved");
            return;
        }
        let taken = self.on(from, |app| app.take_screenful(window)).flatten();
        if let Some(screenful) = taken {
            self.on(to, |app| app.put_screenful(screenful, index));
            self.report_move(to);
        }
    }

    fn report_move(&self, to: MonitorId) {
        let name = self.output_of(to).map(monitor_name).unwrap_or_default();
        self.report(&format!("Window moved to {name}"));
    }

    /// The screen after the one in use.
    fn next_monitor(&self) -> Option<MonitorId> {
        let ids = self.monitor_ids();
        let next = ids.iter().find(|id| **id > self.in_use).or(ids.first());
        next.copied().filter(|id| *id != self.in_use)
    }

    /// Go to the next screen.
    pub fn go_to_next_monitor(&mut self) {
        let Some(next) = self.next_monitor() else {
            self.report("There is no other monitor");
            return;
        };
        self.focused_layer = None;
        self.use_monitor(next);
        let name = self.output_of(next).map(monitor_name).unwrap_or_default();
        self.report(&format!("Now on {name}"));
    }

    /// Take the window that has focus to the next screen, and go there too.
    pub fn move_to_next_monitor(&mut self) {
        let Some(next) = self.next_monitor() else {
            self.report("There is no other monitor");
            return;
        };
        let Some(window) = self.focused_window().cloned() else {
            return;
        };
        // A dialog stays with its window.
        let window = self
            .monitor
            .floats
            .window_below(&window)
            .cloned()
            .unwrap_or(window);
        let Some(screenful) = self.take_one(&window) else {
            return;
        };
        self.on(next, |app| {
            let index = app.monitor.strip.next_page();
            app.put_screenful(screenful, index);
        });
        self.report_move(next);
        if !self.monitor.overview.is_open() {
            self.focused_layer = None;
            self.use_monitor(next);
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

/// Identity key for restoring unplugged monitor windows without colliding on shared model names.
fn monitor_key(output: &Output) -> String {
    let connector = output.name();
    let serial = output
        .user_data()
        .get::<MonitorSerial>()
        .filter(|serial| !serial.0.is_empty());
    match serial {
        Some(serial) => format!("{connector}:{}", serial.0),
        None => connector,
    }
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
    fn identical_monitors_get_distinct_away_keys() {
        let make = |connector: &str, serial: Option<&str>| {
            let output = Output::new(
                connector.into(),
                PhysicalProperties {
                    size: (600, 340).into(),
                    subpixel: smithay::output::Subpixel::Unknown,
                    make: "Dell".into(),
                    model: "DELL U2720Q".into(),
                },
            );
            if let Some(serial) = serial {
                output
                    .user_data()
                    .insert_if_missing_threadsafe(|| MonitorSerial(serial.into()));
            }
            output
        };
        let a = make("DP-1", None);
        let b = make("DP-2", None);
        assert_ne!(monitor_key(&a), monitor_key(&b));
        assert_eq!(monitor_key(&a), "DP-1");

        let s1 = make("DP-1", Some("SN-1"));
        let s2 = make("DP-1", Some("SN-2"));
        assert_ne!(monitor_key(&s1), monitor_key(&s2));
        assert_eq!(monitor_key(&s1), "DP-1:SN-1");
    }
}
