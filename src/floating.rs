//! Windows that float over the others instead of going on the strip, such as dialogs and
//! password prompts.
//!
//! Each belongs to the window that it opened over and moves along the strip with it. It opens
//! in the middle of the screen, at the size that its app wants, and can be dragged from there.

use std::time::Duration;

use smithay::{
    backend::renderer::element::Id,
    desktop::{space::SpaceElement, Window, WindowSurfaceType},
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{protocol::wl_surface::WlSurface, Resource},
    },
    utils::{Logical, Point, Rectangle, Serial, Size},
    wayland::{
        compositor::with_states,
        seat::WaylandFocus,
        shell::xdg::{SurfaceCachedState, ToplevelSurface, XdgToplevelSurfaceData},
    },
};

use tracing::info;

use crate::{
    animation::Timing,
    input::{Holder, TouchOwner},
    layers::ABOVE,
    monitors::{Monitor, MonitorId},
    state::{app_id, configure_size, is_configured, App},
    strip::Placed,
};

/// Some apps only say after opening a window what it is. This is how long tapwm goes along
/// with that.
const MAKING_UP_ITS_MIND: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub struct Float {
    window: Window,
    /// The window on the strip that it belongs to. Without one, it is on the empty screen
    /// after the last window.
    over: Option<Window>,
    /// It gets the keyboard when its place on the strip has focus.
    active: bool,
    opened: Duration,
    /// The size that the app chose, once it has.
    natural: Option<Size<i32, Logical>>,
    /// How far it was dragged away from the middle.
    moved: Point<f64, Logical>,
    outline: [Id; 4],
    handle: [Id; 2],
}

impl Float {
    pub fn window(&self) -> &Window {
        &self.window
    }
}

/// A floating window and where it goes on the screen.
pub struct Floating<'a> {
    pub window: &'a Window,
    pub place: Rectangle<f64, Logical>,
    /// How much there is to see of it, from 0 to 1.
    pub shown: f64,
    /// What tells the parts of its outline apart.
    pub outline: &'a [Id; 4],
    /// The same for its handle and the outline of that.
    pub handle: &'a [Id; 2],
}

/// A floating window that is being dragged.
#[derive(Debug)]
struct Drag {
    holder: Holder,
    window: Window,
    /// From the corner of the window to where it is held.
    held_at: Point<f64, Logical>,
}

/// A finger or mouse button that an app gave up, so that its window can be dragged.
pub struct AppDrag {
    pub holder: Holder,
    /// Where it landed, and where it is now.
    pub start: Point<f64, Logical>,
    pub pos: Point<f64, Logical>,
}

#[derive(Debug, Default)]
pub struct Floats {
    /// Topmost last.
    floats: Vec<Float>,
    closing: crate::animation::ClosingList<Window>,
    drag: Option<Drag>,
    /// All windows that have just opened, and when.
    recent: Vec<(Window, Duration)>,
    /// The time of the last tick.
    now: Duration,
    /// How windows come and go.
    open: Timing,
    close: Timing,
}

impl Floats {
    pub fn contains(&self, window: &Window) -> bool {
        self.floats.iter().any(|float| float.window == *window)
    }

    /// Topmost first.
    pub fn windows(&self) -> impl Iterator<Item = &Window> {
        self.floats.iter().rev().map(|float| &float.window)
    }

    fn get(&self, window: &Window) -> Option<&Float> {
        self.floats.iter().find(|float| float.window == *window)
    }

    /// Put it on top and give it the keyboard.
    fn raise(&mut self, window: &Window) {
        if let Some(index) = self.floats.iter().position(|f| f.window == *window) {
            let mut float = self.floats.remove(index);
            float.active = true;
            self.floats.push(float);
        }
    }

    /// The window that this one floats over.
    pub fn window_below(&self, window: &Window) -> Option<&Window> {
        self.get(window)?.over.as_ref()
    }

    /// Take away those over `window`, or over the empty screen, to put them on another screen.
    pub fn take_over(&mut self, window: Option<&Window>) -> Vec<Float> {
        self.drag = None;
        let floats = std::mem::take(&mut self.floats);
        let (taken, rest) = floats.into_iter().partition(|f| f.over.as_ref() == window);
        self.floats = rest;
        taken
    }

    pub fn put(&mut self, floats: Vec<Float>) {
        self.floats.extend(floats);
    }

    /// Those over `window` now belong to another one.
    pub fn move_over(&mut self, window: Option<&Window>, to: Option<&Window>) {
        for float in &mut self.floats {
            if float.over.as_ref() == window {
                float.over = to.cloned();
            }
        }
    }

    pub fn set_timings(&mut self, open: Timing, close: Timing) {
        (self.open, self.close) = (open, close);
    }

    pub fn is_closing(&self, window: &Window) -> bool {
        self.closing.contains(window)
    }
}

/// Room for the handle above a window, if there is any to spare.
const HANDLE_ROOM: f64 = 16.0;
/// From the middle of the handle down to the window.
const HANDLE_ABOVE: f64 = 9.0;
/// How far from the middle of the handle it can be grabbed, across and down.
const FINGER_REACH: (f64, f64) = (60.0, 20.0);
const MOUSE_REACH: (f64, f64) = (34.0, 6.0);

/// Whether a handle can be grabbed from this far away.
pub fn is_on_handle(holder: Holder, away: Point<f64, Logical>) -> bool {
    let reach = match holder {
        Holder::Finger(_) => FINGER_REACH,
        Holder::Mouse | Holder::Pen => MOUSE_REACH,
    };
    away.x.abs() <= reach.0 && away.y.abs() <= reach.1
}

/// Where the corner of something of this size goes that was moved away from the middle. All
/// of it stays in view, or at least its top left corner if it does not fit.
fn position(
    size: Size<i32, Logical>,
    area: Size<i32, Logical>,
    moved: Point<f64, Logical>,
) -> Point<f64, Logical> {
    let place = |size: i32, area: i32, moved: f64, start: f64| {
        let spare = f64::from((area - size).max(0));
        ((spare / 2.0).floor() + moved).clamp(start.min(spare), spare)
    };
    let x = place(size.w, area.w, moved.x, 0.0);
    (x, place(size.h, area.h, moved.y, HANDLE_ROOM)).into()
}

/// The most that a window should take that could fill the screen, so that it can be told that
/// it floats.
fn room(area: Size<i32, Logical>) -> Size<i32, Logical> {
    (area.w * 9 / 10, area.h * 9 / 10).into()
}

/// The size to ask for, or `None` to let the app decide. `shrunk` says whether it was asked
/// for a size before.
fn wanted_size(
    natural: Option<Size<i32, Logical>>,
    area: Size<i32, Logical>,
    shrunk: bool,
) -> Option<Size<i32, Logical>> {
    let natural = natural?;
    let limit = room(area);
    let fit = |size: i32, area: i32, limit: i32| if size < area { size } else { limit };
    let fitting = Size::from((
        fit(natural.w, area.w, limit.w),
        fit(natural.h, area.h, limit.h),
    ));
    (shrunk || fitting != natural).then_some(fitting)
}

/// The smallest and largest size that the app allows, where 0 is no limit.
fn limits(toplevel: &ToplevelSurface) -> (Size<i32, Logical>, Size<i32, Logical>) {
    with_states(toplevel.wl_surface(), |states| {
        let mut state = states.cached_state.get::<SurfaceCachedState>();
        let state = state.current();
        (state.min_size, state.max_size)
    })
}

/// Whether the app does not let anyone resize this window, and it is smaller than `area`.
fn is_small_and_fixed(toplevel: &ToplevelSurface, area: Size<i32, Logical>) -> bool {
    let (min, max) = limits(toplevel);
    min == max && min.w > 0 && min.h > 0 && (min.w < area.w || min.h < area.h)
}

/// Whether the app marked it as a dialog that has to be answered first.
fn is_modal(toplevel: &ToplevelSurface) -> bool {
    with_states(toplevel.wl_surface(), |states| {
        let data = states.data_map.get::<XdgToplevelSurfaceData>();
        data.and_then(|data| data.lock().ok())
            .is_some_and(|data| data.modal)
    })
}

fn is_fullscreen(toplevel: &ToplevelSurface) -> bool {
    toplevel.with_pending_state(|state| state.states.contains(xdg_toplevel::State::Fullscreen))
}

impl Monitor {
    /// Why a window should float when it opens, or `None` if it should not.
    fn reason_to_float(&self, window: &Window, apps: &[String]) -> Option<&'static str> {
        let toplevel = window.toplevel()?;
        let app = app_id(window);
        let mut listed = apps.iter();
        if is_fullscreen(toplevel) {
            None
        } else if toplevel.parent().is_some() {
            Some("it belongs to another window")
        } else if is_modal(toplevel) {
            Some("it is a dialog")
        } else if is_small_and_fixed(toplevel, self.usable.size) {
            Some("it has a fixed size")
        } else if listed.any(|name| name.eq_ignore_ascii_case(&app)) {
            Some("its app is in the settings")
        } else {
            None
        }
    }

    pub fn wants_to_float(&self, window: &Window, apps: &[String]) -> bool {
        self.reason_to_float(window, apps).is_some()
    }

    /// Tell a window that has not opened yet what size to be. `apps` are those that float.
    pub fn configure_new(&self, window: &Window, apps: &[String]) {
        if self.wants_to_float(window, apps) {
            self.configure_float(window, None);
        } else {
            configure_size(window, self.usable.size);
        }
        if let Some(toplevel) = window.toplevel() {
            if !is_configured(window) {
                toplevel.send_configure();
            }
        }
    }

    fn configure_float(&self, window: &Window, size: Option<Size<i32, Logical>>) {
        if let Some(toplevel) = window.toplevel() {
            toplevel.with_pending_state(|state| {
                state.size = size;
                state.bounds = Some(room(self.usable.size));
                state.states.unset(xdg_toplevel::State::Maximized);
            });
            if is_configured(window) {
                toplevel.send_pending_configure();
            }
        }
    }

    fn add_to_strip(&mut self, window: Window, now: Duration) {
        let was_empty = self.strip.focused().is_none();
        self.strip.insert(window.clone(), now);
        if was_empty {
            // It took the empty screen, with what was there.
            self.floats.move_over(None, Some(&window));
        }
    }

    /// Put a window over the strip, over `parent` if that is here.
    fn add_float(&mut self, window: Window, parent: Option<Window>, now: Duration) {
        let over = parent.and_then(|parent| match self.floats.get(&parent) {
            Some(float) => float.over.clone(),
            None => self.strip.page_of(&parent).map(|_| parent),
        });
        if let Some(over) = &over {
            self.strip.focus(over, now);
        }
        self.floats.closing.remove(&window);
        self.floats.floats.push(Float {
            over: over.or_else(|| self.strip.focused().cloned()),
            active: true,
            opened: now,
            natural: None,
            moved: Point::default(),
            handle: std::array::from_fn(|_| Id::new()),
            outline: std::array::from_fn(|_| Id::new()),
            window,
        });
        self.note_float_size();
    }

    /// Note the size of the topmost one if its app chose it.
    fn note_float_size(&mut self) {
        if let Some(window) = self.floats.floats.last().map(|f| f.window.clone()) {
            self.float_committed(&window);
        }
    }

    /// Take a window away. Returns false if it is not open.
    pub fn take_window(&mut self, window: &Window, now: Duration) -> bool {
        self.floats.recent.retain(|(recent, _)| recent != window);
        self.floats.drag.take_if(|drag| drag.window == *window);
        if self.strip.remove(window, now) {
            let next = self.strip.focused().cloned();
            self.floats.move_over(Some(window), next.as_ref());
            return true;
        }
        let place = self.float_place(window);
        self.floats.floats.retain(|float| float.window != *window);
        if let Some(place) = place {
            self.floats.closing.push(window.clone(), place, now);
        }
        place.is_some()
    }

    /// A floating window has drawn itself.
    pub fn float_committed(&mut self, window: &Window) {
        let size = window.geometry().size;
        let given = window
            .toplevel()
            .and_then(|toplevel| toplevel.current_state().size);
        let mut floats = self.floats.floats.iter_mut();
        let Some(float) = floats.find(|float| float.window == *window) else {
            return;
        };
        // After it was made to fit once, it always gets a size, but may still need more room.
        let grew = float
            .natural
            .is_some_and(|n| given == Some(n) && (size.w > n.w || size.h > n.h));
        if given.is_none() || grew {
            float.natural = Some(size);
        }
    }

    /// Make them fit the usable part of the screen.
    pub fn resize_floats(&self) {
        for float in &self.floats.floats {
            let shrunk = float
                .window
                .toplevel()
                .is_some_and(|toplevel| toplevel.with_pending_state(|state| state.size.is_some()));
            let size = wanted_size(float.natural, self.usable.size, shrunk);
            self.configure_float(&float.window, size);
        }
    }

    fn float_page(&self, float: &Float) -> usize {
        let page = float.over.as_ref().and_then(|w| self.strip.page_of(w));
        page.unwrap_or_else(|| self.strip.pages().len())
    }

    /// Where it goes, relative to its place on the strip.
    fn place_on_page(&self, float: &Float) -> Rectangle<f64, Logical> {
        let size = float.window.geometry().size;
        let corner = position(size, self.usable.size, float.moved);
        Rectangle::new(corner, size.to_f64())
    }

    fn place_of(&self, float: &Float) -> Rectangle<f64, Logical> {
        let mut place = self.place_on_page(float);
        place.loc += self.usable.loc.to_f64();
        place.loc.x += self.strip.offset(self.float_page(float));
        place
    }

    /// Where a floating window is on the screen.
    pub fn float_place(&self, window: &Window) -> Option<Rectangle<f64, Logical>> {
        self.floats.get(window).map(|float| self.place_of(float))
    }

    /// Those that are at least partly on screen, topmost first.
    pub fn visible_floats(&self) -> impl Iterator<Item = Floating<'_>> {
        let screen = Rectangle::from_size(self.output_size()).to_f64();
        let timing = self.floats.open;
        self.floats.floats.iter().rev().filter_map(move |float| {
            let place = self.place_of(float);
            place.overlaps(screen).then(|| Floating {
                window: &float.window,
                place,
                shown: timing.progress(float.opened, self.floats.now),
                outline: &float.outline,
                handle: &float.handle,
            })
        })
    }

    /// Closed ones that are still showing, with how much there is to see of them.
    pub fn closing_floats(&self) -> impl Iterator<Item = (&Window, Rectangle<f64, Logical>, f64)> {
        self.floats.closing.iter(self.floats.close, self.floats.now)
    }

    /// Those of each page, topmost first, with their places on it.
    pub fn floats_on_page(
        &self,
        page: usize,
    ) -> impl Iterator<Item = (&Window, Rectangle<f64, Logical>)> {
        let floats = self.floats.floats.iter().rev();
        floats
            .filter(move |float| self.float_page(float) == page)
            .map(|float| (&float.window, self.place_on_page(float)))
    }

    /// The surface of a floating window under a point on screen, and where it starts.
    pub fn float_surface_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let find = |float: &Floating, kind| {
            let origin = float.place.loc - float.window.geometry().loc.to_f64();
            let (surface, offset) = float.window.surface_under(point - origin, kind)?;
            Some((surface, origin + offset.to_f64()))
        };
        self.visible_floats().find_map(|float| {
            find(&float, WindowSurfaceType::POPUP).or_else(|| {
                // Not its shadow.
                let kind = WindowSurfaceType::TOPLEVEL | WindowSurfaceType::SUBSURFACE;
                let inside = float.place.contains(point);
                inside.then(|| find(&float, kind)).flatten()
            })
        })
    }

    pub fn is_on_float(&self, point: Point<f64, Logical>) -> bool {
        self.visible_floats()
            .any(|float| float.place.contains(point))
    }

    /// The middle of the handle that floating windows have above them, for one at `place`.
    pub fn handle_of(&self, place: Rectangle<f64, Logical>) -> Point<f64, Logical> {
        let top = f64::from(self.usable.loc.y) + HANDLE_ROOM - HANDLE_ABOVE;
        let y = (place.loc.y - HANDLE_ABOVE).max(top);
        (place.loc.x + place.size.w / 2.0, y).into()
    }

    /// The floating window whose handle is at this point, and where its corner is.
    pub fn float_handle_at(
        &self,
        holder: Holder,
        pos: Point<f64, Logical>,
    ) -> Option<(Window, Point<f64, Logical>)> {
        let on_handle = |float: &Floating| is_on_handle(holder, pos - self.handle_of(float.place));
        // The window itself keeps what lands on it, except where the handle has to cover it.
        let found = self.visible_floats().find_map(|float| {
            let covered = float.place.loc.y < self.handle_of(float.place).y;
            if float.place.contains(pos) && !covered {
                return Some(None);
            }
            if on_handle(&float) {
                return Some(Some((float.window.clone(), float.place.loc)));
            }
            float.place.contains(pos).then_some(None)
        });
        found.flatten()
    }

    pub fn is_holding_float(&self) -> bool {
        self.floats.drag.is_some()
    }

    fn hold_float(&mut self, holder: Holder, window: Window, held_at: Point<f64, Logical>) {
        self.floats.drag = Some(Drag {
            holder,
            window,
            held_at,
        });
        self.needs_redraw = true;
    }

    /// Hold a floating window at a point that is this far from its corner.
    fn start_float_drag(&mut self, holder: Holder, window: Window, held_at: Point<f64, Logical>) {
        self.focus_touched(&window);
        self.hold_float(holder, window, held_at);
    }

    /// Returns false if this held no floating window.
    pub fn let_go_of_float(&mut self, holder: Holder) -> bool {
        let held = self.floats.drag.take_if(|drag| drag.holder == holder);
        self.needs_redraw |= held.is_some();
        held.is_some()
    }

    /// Returns false if this is not what holds a floating window.
    pub fn drag_float(&mut self, holder: Holder, pos: Point<f64, Logical>) -> bool {
        let Some(drag) = self.floats.drag.as_ref().filter(|d| d.holder == holder) else {
            return false;
        };
        let (window, corner) = (drag.window.clone(), pos - drag.held_at);
        let Some(float) = self.floats.get(&window) else {
            return false;
        };
        let size = window.geometry().size;
        let area = self.usable.size;
        let mut corner = corner - self.usable.loc.to_f64();
        corner.x -= self.strip.offset(self.float_page(float));
        let middle = Point::from((
            f64::from((area.w - size.w).max(0) / 2),
            f64::from((area.h - size.h).max(0) / 2),
        ));
        // Without the part that would take it off the screen, or it would seem stuck when it is
        // dragged back later.
        let moved = position(size, area, corner - middle) - middle;
        let mut floats = self.floats.floats.iter_mut();
        if let Some(float) = floats.find(|float| float.window == window) {
            float.moved = moved;
        }
        self.needs_redraw = true;
        true
    }

    pub fn is_float_held(&self, window: &Window) -> bool {
        let drag = self.floats.drag.as_ref();
        drag.is_some_and(|drag| drag.window == *window)
    }

    /// The window that gets the keyboard.
    pub fn focused_window(&self) -> Option<&Window> {
        let page = self.strip.focused_page();
        let mut floats = self.floats.floats.iter().rev();
        floats
            .find(|float| float.active && self.float_page(float) == page)
            .map(|float| &float.window)
            .or_else(|| self.strip.focused())
    }

    /// The windows to mark as the active one of two. There is none where a floating window
    /// has the keyboard instead.
    pub fn marked_windows(&self) -> impl Iterator<Item = Placed<'_, Window>> {
        self.strip.active_of_two().filter(|placed| {
            let page = self.strip.page_of(placed.item);
            let mut floats = self.floats.floats.iter();
            !floats.any(|float| float.active && Some(self.float_page(float)) == page)
        })
    }

    /// Show a floating window. Returns false if it is not one.
    pub fn go_to_float(&mut self, window: &Window, now: Duration) -> bool {
        let Some(float) = self.floats.get(window) else {
            return false;
        };
        let page = self.float_page(float);
        self.floats.raise(window);
        self.strip.focus_page(page, now);
        true
    }

    /// Give focus to a window that was touched, unless it is only on screen while it slides
    /// out.
    pub fn focus_touched(&mut self, window: &Window) {
        let page = self.strip.focused_page();
        if let Some(float) = self.floats.get(window) {
            if self.float_page(float) == page {
                self.floats.raise(window);
            }
        } else if self.strip.page_of(window) == Some(page) {
            self.strip.focus_touched(window);
            let pages: Vec<_> = self
                .floats
                .floats
                .iter()
                .map(|f| self.float_page(f))
                .collect();
            for (float, on) in self.floats.floats.iter_mut().zip(pages) {
                float.active &= on != page;
            }
        }
    }

    /// Whether the next frame will differ even if nothing else happens.
    pub fn floats_are_moving(&self) -> bool {
        let floats = &self.floats;
        let opening = |float: &Float| !floats.open.is_over(float.opened, floats.now);
        !floats.closing.is_empty() || floats.floats.iter().any(opening)
    }

    /// Advance the animations to `now`.
    pub fn tick_floats(&mut self, now: Duration) {
        self.floats.now = now;
        self.floats.closing.tick(self.floats.close, now);
    }
}

impl App {
    /// Log what an app says about its window and what follows from that on a screen.
    fn log_window(&self, monitor: &Monitor, window: &Window, event: &str) {
        let Some(toplevel) = window.toplevel() else {
            return;
        };
        let (min, max) = limits(toplevel);
        info!(
            app_id = app_id(window),
            program = self.program_of(toplevel.wl_surface()),
            parent = toplevel.parent().is_some(),
            dialog = is_modal(toplevel),
            min = format!("{}x{}", min.w, min.h),
            max = format!("{}x{}", max.w, max.h),
            floats = monitor
                .reason_to_float(window, &self.settings.config.floating_apps)
                .unwrap_or("no"),
            "{event}"
        );
    }

    /// Give a new window its place, on the strip of the screen in use or over it.
    pub fn place_new(&mut self, window: Window) {
        let now = self.now();
        self.log_window(self.monitors.in_use(), &window, "New window");
        let monitor = self.monitors.in_use_mut();
        monitor.floats.recent.push((window.clone(), now));
        if monitor.wants_to_float(&window, &self.settings.config.floating_apps) {
            let id = monitor.id;
            self.open_float(id, window);
        } else {
            monitor.add_to_strip(window, now);
        }
    }

    /// Put a window of a screen over the strip, on the screen of the one that it belongs to.
    fn open_float(&mut self, id: MonitorId, window: Window) {
        let now = self.now();
        let parent = window.toplevel().and_then(|toplevel| toplevel.parent());
        let parent = parent.and_then(|parent| self.window_for(&parent).cloned());
        let there = parent.as_ref().and_then(|w| self.monitors.holding(w));
        let to = there.map_or(id, |monitor| monitor.id);
        if to != id {
            if let Some(output) = self.monitors.output_of(id) {
                window.output_leave(output);
            }
        }
        if let Some(monitor) = self.monitors.get_mut(to) {
            if to != id {
                monitor.enter(&window);
            }
            monitor.add_float(window, parent, now);
            monitor.needs_redraw = true;
        }
    }

    /// Put a window on the strip if it floats, or the other way round.
    pub fn toggle_float(&mut self, window: &Window) {
        let Some(id) = self.monitors.holding(window).map(|monitor| monitor.id) else {
            return;
        };
        self.leave_overview(id);
        let now = self.now();
        let Some(monitor) = self.monitors.get_mut(id) else {
            return;
        };
        let floats = monitor.floats.contains(window);
        monitor.take_window(window, now);
        monitor.needs_redraw = true;
        if floats {
            // It is not gone, so there is nothing to fade out.
            monitor.floats.closing.remove(window);
            monitor.add_to_strip(window.clone(), now);
        } else {
            self.open_float(id, window.clone());
        }
    }

    /// Put a window on the strip that asks for the whole screen.
    pub fn stop_floating(&mut self, surface: &WlSurface) {
        let window = self.window_for(surface).cloned();
        if let Some(window) = window.filter(|window| self.is_floating(window)) {
            self.toggle_float(&window);
        }
    }

    pub fn is_floating(&self, window: &Window) -> bool {
        let mut monitors = self.monitors.iter();
        monitors.any(|monitor| monitor.floats.contains(window))
    }

    /// The app may have told more about a window that it has just opened.
    pub fn reconsider_float(&mut self, surface: &WlSurface) {
        let now = self.now();
        let mut found = None;
        for monitor in self.monitors.iter_mut() {
            let recent = &mut monitor.floats.recent;
            recent.retain(|(_, opened)| now < *opened + MAKING_UP_ITS_MIND);
            let mut recent = recent.iter().map(|(window, _)| window);
            found = found.or(recent
                .find(|window| window.wl_surface().as_deref() == Some(surface))
                .cloned());
        }
        let Some(window) = found else { return };
        // It may have moved to another screen since.
        let Some(monitor) = self.monitors.holding(&window) else {
            return;
        };
        let apps = &self.settings.config.floating_apps;
        if monitor.wants_to_float(&window, apps) && !monitor.floats.contains(&window) {
            self.log_window(monitor, &window, "Window changed");
            self.toggle_float(&window);
        }
    }

    /// Start dragging a floating window of a screen if its handle is at this point.
    pub fn grab_float(&mut self, id: MonitorId, holder: Holder, pos: Point<f64, Logical>) -> bool {
        let Some(monitor) = self.monitors.get_mut(id) else {
            return false;
        };
        if monitor.is_holding_float()
            || self.lock.is_locked()
            || monitor.layer_surface_under(&ABOVE, pos).is_some()
        {
            return false;
        }
        let Some((window, corner)) = monitor.float_handle_at(holder, pos) else {
            return false;
        };
        monitor.start_float_drag(holder, window, pos - corner);
        self.report("Floating window grabbed");
        true
    }

    /// An app wants its window to follow the finger, mouse or pen that is on its title bar.
    pub fn move_requested(&mut self, surface: &WlSurface, serial: Serial) {
        let Some(window) = self.window_for(surface).cloned() else {
            return;
        };
        let Some(monitor) = self.monitors.holding(&window) else {
            return;
        };
        let Some(place) = monitor.float_place(&window) else {
            return;
        };
        if monitor.is_holding_float() || self.lock.is_locked() {
            return;
        }
        let (id, origin) = (monitor.id, monitor.origin());
        if let Some(drag) = self.take_app_drag(origin, surface, serial) {
            if let Holder::Finger(slot) = drag.holder {
                self.input.set_touch_owner(slot, TouchOwner::Float);
            }
            if let Some(monitor) = self.monitors.get_mut(id) {
                monitor.start_float_drag(drag.holder, window, drag.start - place.loc);
                monitor.drag_float(drag.holder, drag.pos);
                self.report("Floating window grabbed");
            }
        }
    }

    /// Take the finger, pen or mouse button with this serial away from the app that it is on, for
    /// dragging. The places are on the screen of the app, whose corner is at `origin`.
    fn take_app_drag(
        &mut self,
        origin: Point<f64, Logical>,
        surface: &WlSurface,
        serial: Serial,
    ) -> Option<AppDrag> {
        // Firefox sends the serial of what it heard last, which need not be the touch. That
        // is fine for the window that the touch is on.
        let is_on_it = |focus: &WlSurface| crate::handlers::surface_root(focus) == *surface;
        let ours = |focus: Option<&WlSurface>, is_its_serial: bool| {
            focus.is_some_and(|focus| {
                is_on_it(focus) || is_its_serial && focus.id().same_client_as(&surface.id())
            })
        };
        if let Some(start) = self.input.touch.grab_start_data() {
            let focus = start.focus.as_ref().map(|(surface, _)| surface);
            if ours(focus, self.input.touch.has_grab(serial)) {
                let slot = start.slot;
                let pos = self.input.active_touch_pos(slot)?;
                // From here on, the finger is no longer the app's.
                self.take_app_touches();
                return Some(AppDrag {
                    holder: Holder::Finger(slot),
                    start: start.location,
                    pos,
                });
            }
        }
        if let Some((focus, landed)) = self.input.pen.app_below_tip() {
            if ours(Some(focus), landed == serial) {
                return self.take_pen_drag();
            }
        }
        let start = self.input.pointer.grab_start_data()?;
        let focus = start.focus.as_ref().map(|(surface, _)| surface);
        ours(focus, self.input.pointer.has_grab(serial)).then(|| AppDrag {
            holder: Holder::Mouse,
            start: start.location - origin,
            pos: self.input.pointer.current_location() - origin,
        })
    }

    pub fn release_float(&mut self, id: MonitorId, holder: Holder) -> bool {
        let monitor = self.monitors.get_mut(id);
        let held = monitor.is_some_and(|monitor| monitor.let_go_of_float(holder));
        if held {
            self.report("Floating window released");
        }
        held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_are_in_the_middle_until_they_are_moved_and_stay_in_view() {
        let place = |w, h, moved: (f64, f64)| {
            let place = position((w, h).into(), (600, 400).into(), moved.into());
            (place.x, place.y)
        };
        let still = (0.0, 0.0);
        assert_eq!(place(200, 100, still), (200.0, 150.0));
        assert_eq!(place(700, 100, still), (0.0, 150.0));
        assert_eq!(place(200, 500, still), (200.0, 0.0));
        assert_eq!(place(200, 390, still), (200.0, 10.0));
        assert_eq!(place(200, 100, (50.0, -20.0)), (250.0, 130.0));
        assert_eq!(place(200, 100, (900.0, 900.0)), (400.0, 300.0));
        assert_eq!(place(200, 100, (-900.0, -900.0)), (0.0, 16.0));
    }

    #[test]
    fn floats_shrink_to_fit_and_grow_back() {
        let area = |h| Size::from((600, h));
        let natural = Some((300, 350).into());
        assert_eq!(wanted_size(None, area(400), false), None);
        assert_eq!(wanted_size(natural, area(400), false), None);
        let fitting = Some((300, 180).into());
        assert_eq!(wanted_size(natural, area(200), false), fitting);
        assert_eq!(wanted_size(natural, area(400), true), natural);
    }
}
