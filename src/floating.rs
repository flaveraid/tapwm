//! Windows that float over the others instead of going on the strip, such as dialogs and
//! password prompts.
//!
//! Each belongs to the window that it opened over and moves along the strip with it. It is
//! always in the middle of the screen, at the size that its app wants.

use std::time::Duration;

use smithay::{
    backend::renderer::element::Id,
    desktop::{Window, WindowSurfaceType},
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, Size},
    wayland::{
        compositor::with_states,
        seat::WaylandFocus,
        shell::xdg::{SurfaceCachedState, ToplevelSurface, XdgToplevelSurfaceData},
    },
};

use tracing::info;

use crate::{
    animation::Kind,
    state::{app_id, configure_size, is_configured, App},
    strip::Placed,
};

/// Some apps only say after opening a window what it is. This is how long tapwm goes along
/// with that.
const MAKING_UP_ITS_MIND: Duration = Duration::from_secs(2);

#[derive(Debug)]
struct Float {
    window: Window,
    /// The window on the strip that it belongs to. Without one, it is on the empty screen
    /// after the last window.
    over: Option<Window>,
    /// It gets the keyboard when its place on the strip has focus.
    active: bool,
    opened: Duration,
    /// The size that the app chose, once it has.
    natural: Option<Size<i32, Logical>>,
    outline: [Id; 4],
}

/// One that is gone but still showing.
#[derive(Debug)]
struct Closing {
    window: Window,
    place: Rectangle<f64, Logical>,
    since: Duration,
}

/// A floating window and where it goes on the screen.
pub struct Floating<'a> {
    pub window: &'a Window,
    pub place: Rectangle<f64, Logical>,
    /// How much there is to see of it, from 0 to 1.
    pub shown: f64,
    /// What tells the parts of its outline apart.
    pub outline: &'a [Id; 4],
}

#[derive(Debug, Default)]
pub struct Floats {
    /// Topmost last.
    floats: Vec<Float>,
    closing: Vec<Closing>,
    /// All windows that have just opened, and when.
    recent: Vec<(Window, Duration)>,
    /// The time of the last tick.
    now: Duration,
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

    /// Those over `window` now belong to another one.
    fn move_over(&mut self, window: Option<&Window>, to: Option<&Window>) {
        for float in &mut self.floats {
            if float.over.as_ref() == window {
                float.over = to.cloned();
            }
        }
    }

    pub fn is_closing(&self, window: &Window) -> bool {
        self.closing.iter().any(|closing| closing.window == *window)
    }
}

/// Where something of this size goes to be in the middle. If it does not fit, its top left
/// corner stays in view.
fn centred(size: Size<i32, Logical>, area: Size<i32, Logical>) -> Point<i32, Logical> {
    let middle = |size: i32, area: i32| ((area - size) / 2).max(0);
    (middle(size.w, area.w), middle(size.h, area.h)).into()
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

impl App {
    /// Why a window should float when it opens, or `None` if it should not.
    fn reason_to_float(&self, window: &Window) -> Option<&'static str> {
        let toplevel = window.toplevel()?;
        let app = app_id(window);
        let mut listed = self.config.floating_apps.iter();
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

    fn wants_to_float(&self, window: &Window) -> bool {
        self.reason_to_float(window).is_some()
    }

    /// Log what an app says about its window and what follows from that.
    fn log_window(&self, window: &Window, event: &str) {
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
            floats = self.reason_to_float(window).unwrap_or("no"),
            "{event}"
        );
    }

    /// Tell a window that has not opened yet what size to be.
    pub fn configure_new(&self, window: &Window) {
        if self.wants_to_float(window) {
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

    /// Give a new window its place, on the strip or over it.
    pub fn place_new(&mut self, window: Window) {
        let now = self.now();
        self.log_window(&window, "New window");
        self.floats.recent.push((window.clone(), now));
        if self.wants_to_float(&window) {
            self.add_float(window);
        } else {
            self.add_to_strip(window);
        }
    }

    fn add_to_strip(&mut self, window: Window) {
        let now = self.now();
        let was_empty = self.strip.focused().is_none();
        self.strip.insert(window.clone(), now);
        if was_empty {
            // It took the empty screen, with what was there.
            self.floats.move_over(None, Some(&window));
        }
    }

    fn add_float(&mut self, window: Window) {
        let now = self.now();
        let parent = window.toplevel().and_then(|toplevel| toplevel.parent());
        let parent = parent.and_then(|parent| self.window_for(&parent).cloned());
        let over = parent.and_then(|parent| match self.floats.get(&parent) {
            Some(float) => float.over.clone(),
            None => self.strip.page_of(&parent).map(|_| parent),
        });
        if let Some(over) = &over {
            self.strip.focus(over, now);
        }
        self.floats.closing.retain(|c| c.window != window);
        self.floats.floats.push(Float {
            over: over.or_else(|| self.strip.focused().cloned()),
            active: true,
            opened: now,
            natural: None,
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
    pub fn take_window(&mut self, window: &Window) -> bool {
        let now = self.now();
        self.floats.recent.retain(|(recent, _)| recent != window);
        if self.strip.remove(window, now) {
            let next = self.strip.focused().cloned();
            self.floats.move_over(Some(window), next.as_ref());
            return true;
        }
        let place = self.float_place(window);
        self.floats.floats.retain(|float| float.window != *window);
        if let Some(place) = place {
            self.floats.closing.push(Closing {
                window: window.clone(),
                place,
                since: now,
            });
        }
        place.is_some()
    }

    /// Put a window on the strip if it floats, or the other way round.
    pub fn toggle_float(&mut self, window: &Window) {
        self.leave_overview();
        if self.floats.contains(window) {
            self.take_window(window);
            // It is not gone, so there is nothing to fade out.
            self.floats.closing.retain(|c| c.window != *window);
            self.add_to_strip(window.clone());
        } else if self.take_window(window) {
            self.add_float(window.clone());
        }
        self.needs_redraw = true;
    }

    /// Put a window on the strip that asks for the whole screen.
    pub fn stop_floating(&mut self, surface: &WlSurface) {
        let window = self.window_for(surface).cloned();
        if let Some(window) = window.filter(|window| self.floats.contains(window)) {
            self.toggle_float(&window);
        }
    }

    /// The app may have told more about a window that it has just opened.
    pub fn reconsider_float(&mut self, surface: &WlSurface) {
        let now = self.now();
        self.floats
            .recent
            .retain(|(_, opened)| now < *opened + MAKING_UP_ITS_MIND);
        let mut recent = self.floats.recent.iter();
        let window = recent.find(|(w, _)| w.wl_surface().as_deref() == Some(surface));
        let Some((window, _)) = window.cloned() else {
            return;
        };
        if self.wants_to_float(&window) && !self.floats.contains(&window) {
            self.log_window(&window, "Window changed");
            self.toggle_float(&window);
        }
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
        Rectangle::new(centred(size, self.usable.size), size).to_f64()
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
        let timing = self.config.animations.timing(Kind::WindowOpen);
        self.floats.floats.iter().rev().filter_map(move |float| {
            let place = self.place_of(float);
            place.overlaps(screen).then(|| Floating {
                window: &float.window,
                place,
                shown: timing.progress(float.opened, self.floats.now),
                outline: &float.outline,
            })
        })
    }

    /// Closed ones that are still showing, with how much there is to see of them.
    pub fn closing_floats(&self) -> impl Iterator<Item = (&Window, Rectangle<f64, Logical>, f64)> {
        let timing = self.config.animations.timing(Kind::WindowClose);
        self.floats.closing.iter().map(move |closing| {
            let gone = timing.progress(closing.since, self.floats.now);
            (&closing.window, closing.place, 1.0 - gone)
        })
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

    /// Every open window.
    pub fn windows(&self) -> impl Iterator<Item = &Window> {
        self.strip.items().chain(self.floats.windows())
    }

    /// Show a floating window. Returns false if it is not one.
    pub fn go_to_float(&mut self, window: &Window) -> bool {
        let Some(float) = self.floats.get(window) else {
            return false;
        };
        let (page, now) = (self.float_page(float), self.now());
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
        let timing = self.config.animations.timing(Kind::WindowOpen);
        let floats = &self.floats;
        let opening = |float: &Float| !timing.is_over(float.opened, floats.now);
        !floats.closing.is_empty() || floats.floats.iter().any(opening)
    }

    /// Advance the animations to `now`.
    pub fn tick_floats(&mut self, now: Duration) {
        let timing = self.config.animations.timing(Kind::WindowClose);
        self.floats.now = now;
        self.floats
            .closing
            .retain(|closing| !timing.is_over(closing.since, now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_are_centred_and_keep_their_top_left_corner_in_view() {
        let place = |w, h| {
            let place = centred((w, h).into(), (600, 400).into());
            (place.x, place.y)
        };
        assert_eq!(place(200, 100), (200, 150));
        assert_eq!(place(700, 100), (0, 150));
        assert_eq!(place(200, 500), (200, 0));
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
