//! One screen: its size, and where the windows on it are.
//!
//! Its floating windows are in `floating.rs`, and what a bar does to the others in `bar.rs`.

use std::time::Duration;

use smithay::{
    desktop::{space::SpaceElement, Window, WindowSurfaceType},
    output::{Mode, Output},
    reexports::wayland_server::{backend::GlobalId, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, Rectangle, Size},
    wayland::{compositor::SurfaceData, fractional_scale::with_fractional_scale},
};

use super::{MonitorId, Screenful};
use crate::{
    animation::{Animations, Kind},
    bar::Bar,
    floating::Floats,
    input::Holder,
    lock::LockScreen,
    overview::Overview,
    panels::Panels,
    presentation::{refresh_interval, Waiting},
    render::Separator,
    rotation::Rotation,
    state::{has_caught_up, set_size},
    strip::{Page, Placed, Strip, Timings},
};

/// What each screen has its own of.
#[derive(Debug)]
pub struct Monitor {
    pub id: MonitorId,
    pub output: Option<Output>,
    /// What programs find it by.
    pub global: Option<GlobalId>,
    /// False when disabled via `wlr-output-management` (still connected).
    pub enabled: bool,
    /// Modes reported by the display hardware or backend.
    pub modes: Vec<Mode>,
    pub preferred_mode: Option<Mode>,
    /// Explicit global position set via `wlr-output-management`.
    pub custom_position: Option<Point<i32, Logical>>,
    pub needs_redraw: bool,
    pub frame_pending: bool,
    /// Who wants to know when that frame shows.
    pub waiting: Waiting,
    /// When the display last switched to a new frame, unless it has been off since.
    pub refreshed: Option<Duration>,
    /// The refresh that the newest frame was meant for, if that could be told.
    pub drawn_for: Option<Duration>,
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

impl Monitor {
    /// A screen without an output or windows yet.
    pub fn blank(id: MonitorId, separator_width: i32) -> Self {
        Self {
            id,
            output: None,
            global: None,
            enabled: true,
            modes: Vec::new(),
            preferred_mode: None,
            custom_position: None,
            needs_redraw: true,
            frame_pending: false,
            waiting: Waiting::default(),
            refreshed: None,
            drawn_for: None,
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

    /// The first refresh after `now`, going by the last one and the refresh rate.
    pub fn next_refresh(&self, now: Duration) -> Option<Duration> {
        let interval = self.output.as_ref().and_then(refresh_interval)?;
        self.refreshed
            .map(|last| refresh_after(now, last, interval))
    }

    // ---- Size and place ----

    /// Screen size in logical pixels.
    pub fn output_size(&self) -> Size<i32, Logical> {
        let Some(output) = &self.output else {
            return (1, 1).into();
        };
        let scale = output.current_scale().fractional_scale();
        output
            .current_mode()
            .map(|mode| self.rotation.current().transform_size(mode.size))
            .map(|size| size.to_f64().to_logical(scale).to_i32_round())
            .unwrap_or_else(|| (1, 1).into())
    }

    /// The place of this screen next to the others, in logical pixels.
    pub fn place(&self) -> Option<Rectangle<i32, Logical>> {
        let output = self.output.as_ref()?;
        let size = output.current_mode()?.size;
        // In a window, the picture is upside down for OpenGL, which does not count.
        let size = output.current_transform().transform_size(size);
        let scale = output.current_scale().fractional_scale();
        let size = size.to_f64().to_logical(scale).to_i32_round();
        Some(Rectangle::new(output.current_location(), size))
    }

    /// The corner of this screen, as the mouse pointer has it.
    pub fn origin(&self) -> Point<f64, Logical> {
        let output = self.output.as_ref();
        output
            .map(|output| output.current_location().to_f64())
            .unwrap_or_default()
    }

    pub fn send_scale(&self, states: &SurfaceData) {
        if let Some(output) = &self.output {
            let scale = output.current_scale().fractional_scale();
            with_fractional_scale(states, |fractional| fractional.set_preferred_scale(scale));
        }
    }

    /// Hand the settings for animations to what moves on this screen.
    pub fn set_timings(&mut self, animations: &Animations) {
        let timing = |kind| animations.timing(kind);
        let timings = Timings {
            slide: timing(Kind::Slide),
            split: timing(Kind::Split),
            open: timing(Kind::WindowOpen),
            close: timing(Kind::WindowClose),
        };
        self.floats.set_timings(timings.open, timings.close);
        self.overview.timing = timing(Kind::Overview);
        self.strip.set_timings(timings);
    }

    /// The part of the screen that it shows, as the mouse pointer has it.
    pub fn area(&self) -> Rectangle<i32, Logical> {
        Rectangle::new(self.origin().to_i32_round(), self.output_size())
    }

    /// Whether the next frame of this screen will differ even if nothing else happens.
    pub fn is_moving(&self, animations: &Animations) -> bool {
        self.strip.is_moving()
            || self.floats_are_moving()
            || self.overview.is_moving()
            || self.panels.is_moving(animations)
            || self.bar.is_moving()
    }

    // ---- Windows ----

    /// Every open window on this screen.
    pub fn windows_here(&self) -> impl Iterator<Item = &Window> {
        self.strip.items().chain(self.floats.windows())
    }

    /// Whether this window is on this screen, on the strip or over it.
    pub fn holds(&self, window: &Window) -> bool {
        self.strip.page_of(window).is_some() || self.floats.contains(window)
    }

    /// Go to a window of this screen.
    pub fn go_to(&mut self, window: &Window, now: Duration) {
        if !self.go_to_float(window, now) {
            self.strip.focus(window, now);
        }
        self.needs_redraw = true;
    }

    /// The part of the screen that belongs to a window.
    pub fn slot(&self, placed: &Placed<Window>) -> Rectangle<f64, Logical> {
        Rectangle::new(
            self.usable.loc.to_f64() + Point::from((placed.x, placed.y)),
            Size::from((placed.width, placed.height)).to_f64(),
        )
    }

    /// Where the window's surface sits on screen. A window may draw shadows
    /// outside its geometry, so this can be outside its slot.
    pub fn surface_origin(&self, placed: &Placed<Window>) -> Point<f64, Logical> {
        self.slot(placed).loc - placed.item.geometry().loc.to_f64()
    }

    /// The surface of a window under a point, and where that surface starts.
    pub fn window_surface_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let window = |placed: Placed<Window>, kind| {
            let origin = self.surface_origin(&placed);
            let (surface, offset) = placed.item.surface_under(point - origin, kind)?;
            Some((surface, origin + offset.to_f64()))
        };
        // Of the windows on the strip, menus may reach over the one next to theirs, but
        // nothing else does.
        let menu = || {
            self.strip
                .visible()
                .find_map(|placed| window(placed, WindowSurfaceType::POPUP))
        };
        let body = || {
            let kind = WindowSurfaceType::TOPLEVEL | WindowSurfaceType::SUBSURFACE;
            self.strip
                .visible()
                .filter(|placed| self.slot(placed).contains(point))
                .find_map(|placed| window(placed, kind))
        };
        self.float_surface_under(point).or_else(menu).or_else(body)
    }

    /// Fit the strip to the usable part of the screen. With `stack_in_portrait`, two windows
    /// that share a tall screen are one above the other.
    pub fn fit_strip(&mut self, stack_in_portrait: bool) {
        let screen = self.output_size();
        // The usable part gets wide while an on-screen keyboard shows, but that turns nothing.
        let stacked = stack_in_portrait && screen.h > screen.w;
        if stacked != self.strip.is_stacked() {
            self.separator_drag = None;
        }
        self.strip.resize(self.usable.size.into(), stacked);
        self.needs_redraw = true;
    }

    /// Tell the windows on this screen their sizes, and which is the active one.
    /// `in_use` says whether this screen has the keyboard.
    pub fn update_windows(&mut self, in_use: bool) {
        let focused = self.focused_window().filter(|_| in_use).cloned();
        for window in self.floats.windows() {
            window.set_activated(Some(window) == focused.as_ref());
        }
        // This also tells them whether they are active.
        self.resize_floats();
        for placed in self.strip.placed() {
            let window = placed.item;
            window.set_activated(Some(window) == focused.as_ref());
            // While the separator moves, let slow apps finish one size before
            // asking for the next.
            if self.separator_drag.is_none() || has_caught_up(window) {
                set_size(window, (placed.width, placed.height).into());
            }
            if let Some(toplevel) = window.toplevel() {
                toplevel.send_pending_configure();
            }
        }
    }

    pub fn move_focus(&mut self, step: isize, now: Duration) {
        self.strip.move_focus(step, now);
        if self.overview.is_open() && self.strip.focused().is_none() {
            // It only shows windows.
            self.strip.move_focus(-1, now);
        }
        self.needs_redraw = true;
    }

    /// Whether any of this window on the strip can be seen on this screen.
    pub fn shows_on_strip(&self, window: &Window) -> bool {
        let mut on_screen = self.strip.visible().chain(self.strip.drawn());
        // Small windows leave room for some of the next ones.
        self.overview.is_showing()
            || self.bar.has_room()
            || self.bar.shows(window)
            || on_screen.any(|placed| placed.item == window)
    }

    /// Windows that can be seen while the screen is not locked.
    pub fn visible_windows(&self) -> impl Iterator<Item = &Window> {
        let placed = self.strip.placed().map(|placed| placed.item);
        let on_strip = placed.filter(|window| self.shows_on_strip(window));
        on_strip.chain(self.visible_floats().map(|float| float.window))
    }

    pub fn send_hidden_frames(&self, now: Duration) {
        let Some(output) = &self.output else {
            return;
        };
        for window in self.windows_here() {
            window.send_frame(output, now, Some(Duration::ZERO), |_, _| None);
        }
    }

    // ---- Overview ----

    /// Every window with its place on the screen as the strip has it, except for those that
    /// float over the empty screen.
    pub fn slots(&self) -> Vec<(Window, Rectangle<f64, Logical>)> {
        let floats = (0..self.strip.pages().len()).flat_map(|page| self.floats_on_page(page));
        let floats = floats.filter_map(|(w, _)| Some((w.clone(), self.float_place(w)?)));
        let placed = self.strip.placed();
        floats
            .chain(placed.map(|p| (p.item.clone(), self.slot(&p))))
            .collect()
    }

    /// The screenful that a window is on, whether or not it floats.
    pub fn page_with(&self, window: &Window) -> Option<usize> {
        let mut pages = 0..self.strip.page_count();
        self.strip.page_of(window).or_else(|| {
            pages.find(|page| self.floats_on_page(*page).any(|(float, _)| float == window))
        })
    }

    /// The windows of this screen for the overview, by screenful, with their places in it.
    pub fn overview_pages(&self) -> Vec<Vec<(Window, Rectangle<f64, Logical>)>> {
        self.strip
            .pages()
            .iter()
            .enumerate()
            .map(|(index, page)| {
                let floats = self.floats_on_page(index).map(|(w, at)| (w.clone(), at));
                let windows = page.iter().map(|p| {
                    let size = Size::from((p.width, p.height)).to_f64();
                    (p.item.clone(), Rectangle::new((p.x, p.y).into(), size))
                });
                floats.chain(windows).collect()
            })
            .collect()
    }

    /// Show all windows small.
    pub fn open_overview(&mut self, now: Duration) {
        self.separator_drag = None;
        self.strip.drag_cancel(now);
        let slots = self.slots();
        self.overview.open(slots.into_iter(), now);
    }

    /// Let the windows move back, with the focused one on screen. Returns false if the
    /// overview was not open.
    pub fn leave_overview(&mut self, now: Duration) -> bool {
        if !self.overview.is_open() {
            return false;
        }
        self.strip.jump();
        let slots = self.slots();
        self.overview.leave(slots.into_iter(), now);
        self.needs_redraw = true;
        true
    }

    // ---- Moving windows between screens ----

    /// Tell windows that they are on this screen now.
    pub fn enter(&self, window: &Window) {
        if let Some(output) = &self.output {
            window.output_enter(output, Rectangle::from_size(self.output_size()));
            window.refresh();
        }
        window.with_surfaces(|_, states| self.send_scale(states));
    }

    /// Put windows on this screen as the page at `index`, and show them.
    pub(super) fn put_screenful(&mut self, screenful: Screenful, index: usize, now: Duration) {
        screenful.windows().for_each(|w| self.enter(w));
        self.floats.put(screenful.floats);
        if let Some(page) = screenful.page {
            self.strip.put_page(page, index, now);
        }
        self.fill_empty_screen();
    }

    /// Put windows after all others on this screen, without going there.
    pub(super) fn append_screenful(&mut self, screenful: Screenful) {
        screenful.windows().for_each(|w| self.enter(w));
        self.floats.put(screenful.floats);
        if let Some(page) = screenful.page {
            self.strip.append(page);
        }
        self.fill_empty_screen();
    }

    /// Windows may have come to the empty screen after the last one. What floated there
    /// belongs to them now.
    fn fill_empty_screen(&mut self) {
        let focused = self.strip.focused().cloned();
        if focused.is_some() {
            self.floats.move_over(None, focused.as_ref());
        }
        self.needs_redraw = true;
    }

    /// The windows that share a page with this one, taken off this screen.
    pub(super) fn take_screenful(&mut self, window: &Window, now: Duration) -> Option<Screenful> {
        // One may float over the empty screen after the last window.
        let index = match self.page_with(window) {
            Some(index) => index,
            None if self.floats.contains(window) => usize::MAX,
            None => return None,
        };
        let windows: Vec<_> = self
            .strip
            .pages()
            .get(index)
            .map(|page| page.iter().map(|placed| placed.item.clone()).collect())
            .unwrap_or_default();
        let floats = if windows.is_empty() {
            self.floats.take_over(None)
        } else {
            let over = windows.iter();
            over.flat_map(|w| self.floats.take_over(Some(w))).collect()
        };
        let page = self.strip.take_page(index, now);
        Some(self.leaving(Screenful { page, floats }))
    }

    /// Only this window with what floats over it, taken off this screen.
    pub(super) fn take_one(&mut self, window: &Window, now: Duration) -> Option<Screenful> {
        if !self.strip.shares_page(window) {
            return self.take_screenful(window, now);
        }
        let floats = self.floats.take_over(Some(window));
        self.strip.remove(window, now);
        let page = Some(Page::single(window.clone()));
        Some(self.leaving(Screenful { page, floats }))
    }

    fn leaving(&mut self, screenful: Screenful) -> Screenful {
        if let Some(output) = &self.output {
            for window in screenful.windows() {
                window.output_leave(output);
            }
        }
        self.needs_redraw = true;
        screenful
    }
}

/// The first of the refreshes, one each `interval` from `last`, that is after `now`.
fn refresh_after(now: Duration, last: Duration, interval: Duration) -> Duration {
    let now = now.max(last);
    let into = (now - last).as_nanos() % interval.as_nanos();
    now + interval - Duration::from_nanos(into as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_for_the_refresh_after_it() {
        let ms = Duration::from_millis;
        for (now, next) in [(100, 116), (115, 116), (116, 132), (150, 164), (90, 116)] {
            assert_eq!(refresh_after(ms(now), ms(100), ms(16)), ms(next));
        }
    }
}
