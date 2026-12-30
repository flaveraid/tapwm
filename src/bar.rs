//! Works together with a bar that is a map of the strip (`tap-shell/`), by a protocol of
//! their own.
//!
//! The bar only draws itself and watches the fingers on it. The strip moves here, so that
//! windows keep up with a finger without waiting for another program, and so do the shrinking
//! of windows for the bar and the small pictures of them on it.

use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use smithay::{
    desktop::Window,
    reexports::wayland_server::{
        backend::ClientId, protocol::wl_surface::WlSurface, Client, DataInit, Dispatch,
        DisplayHandle, Resource,
    },
    utils::{Logical, Point, Rectangle, Size},
    wayland::seat::WaylandFocus,
};

use crate::{
    animation::Kind,
    config::{ActionKind, Command, ShowKeys},
    layers::{set_layer_role, LayerRole, ABOVE},
    monitors::MonitorId,
    sandbox::is_trusted,
    state::{app_id, window_title, App, ClientState},
};
pub use protocol::tapwm_bar_v1::GestureKind;
use protocol::{
    tapwm_bar_manager_v1::{self, TapwmBarManagerV1},
    tapwm_bar_v1::{self, PairPin, SurfaceRole, TapwmBarV1},
};

/// Generated from the description of the protocol.
pub mod protocol {
    #![allow(missing_docs, non_camel_case_types, non_upper_case_globals)]
    #![allow(unused, clippy::all)]

    use smithay::reexports::{wayland_server, wayland_server::protocol::*};

    pub mod __interfaces {
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/tapwm-bar-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("protocols/tapwm-bar-v1.xml");
}

type Rect = Rectangle<f64, Logical>;

/// Setting value that asks a connected bar client to handle the launcher.
pub const ON_BAR: &str = "bar";
/// Windows shrink on a spring that does not bounce.
const STIFFNESS: f64 = 400.0;
const DAMPING: f64 = 40.0;
/// It is worked out in steps no longer than this, in seconds.
const STEP: f64 = 0.004;
/// Space between small windows, and with how much room it is all there.
const GAP: f64 = 16.0;
const ALL_GAP: f64 = 60.0;
/// The most of the height that a bar can take from windows.
const MOST_ROOM: f64 = 0.6;
/// More previews than this are not from a bar that means well.
const MOST_PREVIEWS: usize = 512;
/// Faster than any finger, and it fits into a message.
const FASTEST: f64 = 100_000.0;

/// A bar and its surface.
#[derive(Debug)]
struct Link {
    bar: TapwmBarV1,
    surface: WlSurface,
}

/// The room that a bar takes from the windows, in logical pixels.
#[derive(Debug)]
struct Room {
    spring: tap_gesture::Spring,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            spring: tap_gesture::Spring::new(STIFFNESS, DAMPING, STEP),
        }
    }
}

impl Room {
    fn is_moving(&self) -> bool {
        self.spring.is_moving()
    }

    fn tick(&mut self, passed: Duration, instant: bool) {
        self.spring.tick(passed);
        if instant || self.spring.is_settled(0.4, 4.0) {
            self.spring.jump(self.spring.target);
        }
    }
}

/// A small picture of a window, with its place on the bar.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub window: Window,
    pub place: Rect,
}

/// What a bar is told about a window.
#[derive(Debug, Clone, PartialEq)]
struct Listed {
    number: u32,
    page: u32,
    width: i32,
    height: i32,
    process: u32,
    app_id: String,
    title: String,
}

/// What a bar is told about the strip.
#[derive(Debug, PartialEq)]
struct Told {
    windows: Vec<Listed>,
    pages: u32,
    focus: u32,
    active: u32,
    page_width: i32,
    height: i32,
    below: i32,
    keyboard: bool,
    rotation_locked: bool,
    show_keys: tapwm_bar_v1::ShowKeys,
}

/// What a bar is told about a shortcut: its name, its keys now, and its longest ones.
type Known = (String, String, String);

/// The bar of a screen, if it has one.
#[derive(Debug, Default)]
pub struct Bar {
    link: Option<Link>,
    room: Room,
    /// Those that come with `show_previews`, and those that show with the next commit.
    added: Vec<Preview>,
    ready: Option<Vec<Preview>>,
    previews: Vec<Preview>,
    told: Option<Told>,
    shortcuts: Option<Vec<Known>>,
    x11: Option<String>,
    /// Whether it knows that the overview is open.
    knows_overview: bool,
    /// What it said meanwhile about pinning two windows.
    pins: Vec<([u32; 2], PairPin)>,
    position: Option<f64>,
    /// Active continuous gesture sent to the bar, if any.
    gesture: Option<GestureKind>,
    /// The time of the last frame.
    now: Duration,
}

impl Bar {
    pub fn is_moving(&self) -> bool {
        self.room.is_moving()
    }

    pub fn is_there(&self) -> bool {
        self.link.is_some()
    }

    /// Whether windows are small, and only pictures.
    pub fn has_room(&self) -> bool {
        self.room.spring.value > 0.0 || self.room.spring.target > 0.0
    }

    /// The small pictures for a surface, which are for the bar only.
    pub fn previews_on(&self, surface: &WlSurface) -> &[Preview] {
        match &self.link {
            Some(link) if link.surface == *surface => &self.previews,
            _ => &[],
        }
    }

    /// Whether two windows are pinned as a pair, or `None` if they cannot be.
    pub fn pin_of(&self, first: &Window, second: &Window) -> Option<bool> {
        let both = [number(first), number(second)];
        let (_, pin) = self.pins.iter().find(|(known, _)| *known == both)?;
        match pin {
            PairPin::Pinned => Some(true),
            PairPin::Unpinned => Some(false),
            _ => None,
        }
    }

    /// Have two windows pinned as a pair, or no longer.
    pub fn pin(&self, first: &Window, second: &Window, pinned: bool) {
        if let Some(link) = &self.link {
            let (first, second) = (number(first), number(second));
            link.bar.pin_pair(first, second, pinned.into());
        }
    }

    pub fn shows(&self, window: &Window) -> bool {
        self.previews
            .iter()
            .any(|preview| preview.window == *window)
    }
}

struct Number(u32);

/// A number for a window that stays the same. 0 is for none.
fn number(window: &Window) -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let new = || Number(NEXT.fetch_add(1, Ordering::Relaxed));
    window.user_data().get_or_insert_threadsafe(new).0
}

pub fn create_global(display: &DisplayHandle) {
    display.create_global::<App, TapwmBarManagerV1, _>(1, ());
}

/// How the strip looks while a bar takes room from it.
#[derive(Debug, Clone, Copy)]
pub struct Shrunk {
    pub zoom: f64,
    /// Space between pages.
    gap: f64,
    /// The part of the screen for windows.
    area: Rect,
    /// Where the strip is, in pages.
    position: f64,
}

impl Shrunk {
    /// From one page to the next.
    fn pitch(&self) -> f64 {
        self.area.size.w * self.zoom + self.gap
    }

    /// Where something goes that is at `place` on a page.
    pub fn place(&self, page: usize, place: Rect) -> Rect {
        let middle = self.area.size.w / 2.0;
        let x = middle
            + (page as f64 - self.position) * self.pitch()
            + (place.loc.x - middle) * self.zoom;
        let corner = Point::from((x, place.loc.y * self.zoom));
        Rectangle::new(self.area.loc + corner, place.size.upscale(self.zoom))
    }
}

impl App {
    /// How to draw the strip, if not in the normal way.
    pub fn shrunk(&self) -> Option<Shrunk> {
        let area = self.monitor.usable.to_f64();
        if self.monitor.bar.room.spring.value <= 0.0 || area.size.h <= 0.0 {
            return None;
        }
        let room = self
            .monitor
            .bar
            .room
            .spring
            .value
            .min(area.size.h * MOST_ROOM);
        Some(Shrunk {
            zoom: 1.0 - room / area.size.h,
            gap: GAP * (room / ALL_GAP).min(1.0),
            area,
            position: self.monitor.strip.position(),
        })
    }

    /// Where the strip or the overview is, in pages from the first one.
    pub fn position_in_pages(&self) -> f64 {
        let position = self.monitor.overview.position();
        position.unwrap_or_else(|| self.monitor.strip.position())
    }

    /// How far the empty page is from where it fills the screen.
    pub fn empty_page_offset(&self) -> Point<f64, Logical> {
        let page = self.monitor.strip.empty_page();
        match self.shrunk() {
            Some(shrunk) => {
                let lift = shrunk.area.size.h * (1.0 - shrunk.zoom);
                let away = (page as f64 - shrunk.position) * shrunk.pitch();
                (away, -lift).into()
            }
            None => (self.monitor.strip.offset(page), 0.0).into(),
        }
    }

    /// Whether a finger that lands here is for the bar.
    pub fn is_on_bar(&self, pos: Point<f64, Logical>) -> bool {
        let Some(link) = &self.monitor.bar.link else {
            return false;
        };
        !self.lock.is_locked()
            && self
                .layer_surface_under(&ABOVE, pos)
                .is_some_and(|(surface, _)| surface == link.surface)
    }

    /// Move what a bar has moving. Run before drawing.
    pub fn tick_bar(&mut self, now: Duration) {
        let instant = self.config.animations.timing(Kind::Slide).is_instant();
        let passed = now.saturating_sub(self.monitor.bar.now);
        self.monitor.bar.now = now;
        if self.monitor.bar.room.is_moving() {
            self.monitor.bar.room.tick(passed, instant);
        }
        let position = self.position_in_pages();
        if let Some(link) = &self.monitor.bar.link {
            if self.monitor.bar.position != Some(position) {
                self.monitor.bar.position = Some(position);
                link.bar.position(position);
            }
        }
    }

    /// The bar has drawn itself, so what it asked for before goes with that.
    pub fn commit_bar(&mut self, surface: &WlSurface) {
        let link = self.monitor.bar.link.as_ref();
        if link.is_some_and(|link| link.surface == *surface) {
            if let Some(previews) = self.monitor.bar.ready.take() {
                self.monitor.bar.previews = previews;
                self.monitor.needs_redraw = true;
            }
        }
    }

    /// Tell the bar of this screen if anything about the strip changed.
    pub fn update_bar(&mut self) {
        let rotation_locked = self.monitor.bar.is_there() && self.is_rotation_locked();
        let Some(link) = &self.monitor.bar.link else {
            return;
        };
        if !link.bar.is_alive() || !link.surface.is_alive() {
            self.let_go_of_bar();
            return;
        }
        let shortcuts = self.shortcuts_now();
        if self.monitor.bar.shortcuts.as_ref() != Some(&shortcuts) {
            for (name, keys, longest) in shortcuts.clone() {
                link.bar.shortcut(name, keys, longest);
            }
            link.bar.shortcuts();
            self.monitor.bar.shortcuts = Some(shortcuts);
        }
        let x11 = self.x11.display_in_use();
        if self.monitor.bar.x11 != x11 {
            link.bar.x11(x11.clone().unwrap_or_default());
            self.monitor.bar.x11 = x11;
        }
        let is_open = self.monitor.overview.is_open();
        if self.monitor.bar.knows_overview != is_open {
            link.bar.overview(is_open.into());
            self.monitor.bar.knows_overview = is_open;
            self.monitor.bar.pins.clear();
        }
        let pages = self.monitor.strip.pages();
        let this = &*self;
        let windows = pages.iter().enumerate().flat_map(|(page, windows)| {
            windows.iter().map(move |placed| Listed {
                number: number(placed.item),
                page: page as u32,
                width: placed.width,
                height: placed.height,
                process: this.process_of(placed.item),
                app_id: app_id(placed.item),
                title: window_title(placed.item),
            })
        });
        let told = Told {
            windows: windows.collect(),
            pages: pages.len() as u32,
            focus: self.monitor.strip.focused_page() as u32,
            active: self.monitor.strip.focused().map_or(0, number),
            page_width: self.monitor.usable.size.w + self.config.separator_width,
            height: self.monitor.usable.size.h,
            below: self.output_size().h - self.monitor.usable.loc.y - self.monitor.usable.size.h,
            keyboard: self.keyboards.is_attached(),
            rotation_locked,
            show_keys: self.show_keys_setting(),
        };
        if self.monitor.bar.told.as_ref() == Some(&told) {
            return;
        }
        for window in &told.windows {
            let (app_id, title) = (window.app_id.clone(), window.title.clone());
            link.bar.window(
                window.number,
                window.page,
                window.width,
                window.height,
                window.process,
                app_id,
                title,
            );
        }
        link.bar.strip(
            told.pages,
            told.focus,
            told.active,
            told.page_width,
            told.height,
            told.below,
            told.keyboard.into(),
            told.rotation_locked.into(),
            told.show_keys,
        );
        self.monitor.bar.told = Some(told);
        // Also when nothing is drawn, as this can be the first time.
        self.monitor.bar.position = None;
        self.monitor.needs_redraw = true;
        let there = |preview: &Preview| self.monitor.strip.page_of(&preview.window).is_some();
        self.monitor.bar.previews.retain(there);
    }

    fn shortcuts_now(&self) -> Vec<Known> {
        let differ = self.config.terminal_shortcuts;
        let known = self.config.shortcuts.iter().map(|shortcut| {
            let keys = shortcut.keys_for(&self.shortcut_target, differ);
            let keys = keys.map_or(String::new(), |keys| keys.to_string());
            (shortcut.name.clone(), keys, shortcut.longest(differ))
        });
        known.collect()
    }

    /// When the on-screen keyboard comes up by itself, for the bar.
    fn show_keys_setting(&self) -> tapwm_bar_v1::ShowKeys {
        use tapwm_bar_v1::ShowKeys as Told;
        if self.config.on_screen_keyboard.is_empty() {
            return Told::Unavailable;
        }
        match self.config.on_screen_keyboard_auto {
            ShowKeys::Never => Told::Never,
            ShowKeys::Tap => Told::Tap,
            ShowKeys::Focus => Told::Focus,
            ShowKeys::Auto => Told::Auto,
        }
    }

    fn set_show_keys(&mut self, when: tapwm_bar_v1::ShowKeys) {
        use tapwm_bar_v1::ShowKeys as Wanted;
        let value = match when {
            Wanted::Never => "never",
            Wanted::Tap => "tap",
            Wanted::Focus => "focus",
            Wanted::Auto => "auto",
            _ => return,
        };
        self.change_setting("on-screen-keyboard-auto", value);
    }

    /// Which process a window is from, or 0. This helps to find its tray icon.
    fn process_of(&self, window: &Window) -> u32 {
        let client = window.wl_surface().and_then(|surface| surface.client());
        let process = client.and_then(|client| ClientState::process_of(&client));
        process.map_or(0, |process| process.max(0) as u32)
    }

    /// The bar is gone. Nothing stays the way it had it.
    fn let_go_of_bar(&mut self) {
        let mut room = std::mem::take(&mut self.monitor.bar.room);
        room.spring.target = 0.0;
        self.monitor.bar = Bar {
            room,
            now: self.monitor.bar.now,
            ..Bar::default()
        };
        let now = self.now();
        self.monitor.strip.fling(0.0, now);
        self.monitor.needs_redraw = true;
    }

    /// The window on this strip with a number.
    fn numbered(&self, wanted: u32) -> Option<Window> {
        let mut windows = self.monitor.strip.items();
        windows.find(|window| number(window) == wanted).cloned()
    }

    fn bar_request(&mut self, client: &Client, request: tapwm_bar_v1::Request) {
        use tapwm_bar_v1::Request;
        let now = self.now();
        if self.lock.is_locked()
            && !matches!(
                request,
                Request::ShowPreviews | Request::SetRoom { .. } | Request::SetSurfaceRole { .. }
            )
        {
            return;
        }
        match request {
            Request::SetSurfaceRole { surface, role } => {
                if surface.client().as_ref() != Some(client) {
                    return;
                }
                let role = match role.into_result() {
                    Ok(SurfaceRole::EmptyPage) => LayerRole::EmptyPage,
                    Ok(SurfaceRole::SelfAnimated) => LayerRole::SelfAnimated,
                    _ => return,
                };
                set_layer_role(&surface, role);
            }
            Request::GoToWindow { window } => {
                let page = self.numbered(window).and_then(|window| {
                    self.monitor.strip.focus_on_page(&window);
                    self.monitor.strip.page_of(&window)
                });
                if let Some(page) = page {
                    self.bar_goes_to(page);
                }
            }
            Request::Pair { first, second } => {
                if let (Some(first), Some(second)) = (self.numbered(first), self.numbered(second)) {
                    if let Some(page) = self.monitor.strip.pair(&first, &second, now) {
                        self.bar_goes_to(page);
                    }
                }
            }
            Request::SetPairPin { first, second, pin } => {
                let both = [first, second];
                let is_there = both.iter().all(|window| self.numbered(*window).is_some());
                if let (Ok(pin), true) = (
                    pin.into_result(),
                    is_there && self.monitor.bar.knows_overview,
                ) {
                    self.monitor.bar.pins.retain(|(known, _)| *known != both);
                    self.monitor.bar.pins.push((both, pin));
                }
            }
            Request::CloseWindow { window } => {
                if let Some(window) = self.numbered(window) {
                    self.close_window(&window);
                }
            }
            Request::GoToPage { page } => self.bar_goes_to(page as usize),
            Request::Slide { position } if position.is_finite() => {
                self.bar_moves_strip();
                self.monitor.strip.slide_to(position, now);
            }
            Request::Grab => {
                self.bar_moves_strip();
                self.monitor.strip.drag_begin();
            }
            Request::Drag { distance } => {
                let Some(distance) = finite_scaled(distance, self.bar_scale()) else {
                    return;
                };
                self.monitor.strip.drag_to(distance);
            }
            Request::Fling { speed } => {
                let Some(speed) = finite_scaled(speed, self.bar_scale()) else {
                    return;
                };
                self.monitor.strip.fling(speed, now);
            }
            Request::SetRoom { height } => {
                self.dismiss_popups();
                self.monitor.bar.room.spring.target = f64::from(height.max(0));
                // Time that passed while nothing moved does not count.
                self.monitor.bar.now = now;
            }
            Request::AddPreview {
                window,
                x,
                y,
                width,
                height,
            } => {
                if self.monitor.bar.added.len() < MOST_PREVIEWS && width > 0.0 && height > 0.0 {
                    let place = Rectangle::new((x, y).into(), Size::from((width, height)));
                    let window = self.numbered(window);
                    let preview = window.map(|window| Preview { window, place });
                    self.monitor.bar.added.extend(preview);
                }
            }
            Request::ShowPreviews => {
                self.monitor.bar.ready = Some(std::mem::take(&mut self.monitor.bar.added))
            }
            Request::SetShowKeys { when } => {
                if let Ok(when) = when.into_result() {
                    self.set_show_keys(when);
                }
            }
            Request::SendShortcut { shortcut } => {
                self.send_shortcut(&shortcut);
            }
            Request::Run { command } => {
                let command = match command.into_result() {
                    Ok(tapwm_bar_v1::Command::Overview) => Command::Action(ActionKind::Overview),
                    Ok(tapwm_bar_v1::Command::Launcher) => Command::Action(ActionKind::Launcher),
                    Ok(tapwm_bar_v1::Command::OnScreenKeyboard) => {
                        Command::Action(ActionKind::OnScreenKeyboard)
                    }
                    Ok(tapwm_bar_v1::Command::RotationLock) => {
                        Command::Action(ActionKind::RotationLock)
                    }
                    Ok(tapwm_bar_v1::Command::Lock) => Command::Action(ActionKind::Lock),
                    Ok(tapwm_bar_v1::Command::LogOut) => Command::Action(ActionKind::Quit),
                    Ok(tapwm_bar_v1::Command::Type) => return self.show_keys_by_request(),
                    Ok(tapwm_bar_v1::Command::StopTyping) => {
                        return self.hide_on_screen_keyboard();
                    }
                    _ => return,
                };
                self.run_command(&command);
            }
            _ => {}
        }
        self.monitor.needs_redraw = true;
    }

    /// The program of the bar also has the control panel.
    pub fn toggle_control_panel(&self) {
        if let Some(link) = &self.monitor.bar.link {
            link.bar.toggle_panel();
        }
    }

    /// The same for its page to turn the computer off. Returns whether there is one.
    pub fn toggle_power_menu(&self) -> bool {
        if let Some(link) = &self.monitor.bar.link {
            link.bar.toggle_power_menu();
        }
        self.monitor.bar.link.is_some()
    }

    /// So it does for a launcher.
    pub fn toggle_search(&self) {
        if let Some(link) = &self.monitor.bar.link {
            link.bar.toggle_search();
        }
    }

    /// Begin a bar-driven gesture (`PanelPull` or `Previews`) centered at `x`, if known.
    pub fn begin_bar_gesture(&mut self, kind: GestureKind, x: Option<f64>) {
        if kind == GestureKind::Previews && self.monitor.overview.is_open() {
            return;
        }
        self.dismiss_popups();
        let x = x.unwrap_or(f64::from(self.output_size().w) / 2.0);
        if let Some(link) = &self.monitor.bar.link {
            self.monitor.bar.gesture = Some(kind);
            link.bar.gesture_begin(kind, x);
        }
    }

    pub fn update_bar_gesture(&self, kind: GestureKind, distance: f64) {
        if self.monitor.bar.gesture == Some(kind) {
            if let Some(link) = &self.monitor.bar.link {
                link.bar.gesture_update(distance);
            }
        }
    }

    pub fn end_bar_gesture(&mut self, kind: GestureKind, speed: f64) {
        if self.monitor.bar.gesture == Some(kind) {
            self.monitor.bar.gesture = None;
            if let Some(link) = &self.monitor.bar.link {
                let speed = if kind == GestureKind::PanelPull {
                    speed.clamp(-FASTEST, FASTEST)
                } else {
                    0.0
                };
                link.bar.gesture_end(speed);
            }
        }
    }

    pub fn cancel_bar_gesture(&mut self, kind: GestureKind) {
        if self.monitor.bar.gesture == Some(kind) {
            self.monitor.bar.gesture = None;
            if let Some(link) = &self.monitor.bar.link {
                link.bar.gesture_cancel();
            }
        }
    }

    /// Strip pixels for one that a finger moves over windows, which are smaller with a bar.
    fn bar_scale(&self) -> f64 {
        let stride = f64::from(self.monitor.usable.size.w + self.config.separator_width);
        self.shrunk().map_or(1.0, |shrunk| stride / shrunk.pitch())
    }

    fn bar_moves_strip(&mut self) {
        self.dismiss_popups();
        self.focused_layer = None;
        self.leave_overview();
        self.use_this_monitor();
    }

    fn bar_goes_to(&mut self, page: usize) {
        self.bar_moves_strip();
        let now = self.now();
        self.monitor.strip.spring_to_page(page, now);
    }
}

fn finite_scaled(value: f64, scale: f64) -> Option<f64> {
    let scaled = value.is_finite().then_some(value * scale)?;
    scaled.is_finite().then_some(scaled)
}

crate::state::plain_global!(
    TapwmBarManagerV1 => |client| is_trusted(&client)
);

impl Dispatch<TapwmBarManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        _manager: &TapwmBarManagerV1,
        request: tapwm_bar_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let tapwm_bar_manager_v1::Request::GetBar { id, surface } = request else {
            // The only other one is to destroy it.
            return;
        };
        let monitor = app.monitor_showing(&surface);
        let bar = data_init.init(id, monitor);
        let link = Link { bar, surface };
        if let Some(monitor) = monitor {
            app.on(monitor, |app| {
                // The newest one counts.
                app.let_go_of_bar();
                app.monitor.bar.link = Some(link);
            });
        }
    }
}

impl Dispatch<TapwmBarV1, Option<MonitorId>> for App {
    fn request(
        app: &mut Self,
        client: &Client,
        bar: &TapwmBarV1,
        request: tapwm_bar_v1::Request,
        monitor: &Option<MonitorId>,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let Some(monitor) = *monitor else { return };
        app.on(monitor, |app| {
            let link = app.monitor.bar.link.as_ref();
            if link.is_some_and(|link| link.bar == *bar) {
                app.bar_request(client, request);
            }
        });
    }

    fn destroyed(app: &mut Self, _client: ClientId, bar: &TapwmBarV1, monitor: &Option<MonitorId>) {
        let Some(monitor) = *monitor else { return };
        app.on(monitor, |app| {
            let link = app.monitor.bar.link.as_ref();
            if link.is_some_and(|link| link.bar == *bar) {
                app.let_go_of_bar();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_and_fling_values_must_be_finite() {
        assert_eq!(finite_scaled(12.5, 2.0), Some(25.0));
        assert_eq!(finite_scaled(-3.0, 1.5), Some(-4.5));
        assert_eq!(finite_scaled(f64::NAN, 1.0), None);
        assert_eq!(finite_scaled(f64::INFINITY, 1.0), None);
        assert_eq!(finite_scaled(f64::NEG_INFINITY, 1.0), None);
        assert_eq!(finite_scaled(f64::MAX, 2.0), None);
        assert_eq!(finite_scaled(f64::NAN, 0.0), None);
    }
}
