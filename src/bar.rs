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
        DisplayHandle, GlobalDispatch, New, Resource,
    },
    utils::{Logical, Point, Rectangle, Size},
    wayland::seat::WaylandFocus,
};

use crate::{
    animation::Kind,
    config::{Command, ShowKeys},
    layers::{set_layer_role, LayerRole, ABOVE},
    limits::{may, Feature},
    monitors::MonitorId,
    state::{app_id, window_title, App, ClientState},
};
use protocol::{
    tapwm_bar_manager_v1::{self, TapwmBarManagerV1},
    tapwm_bar_v1::{self, GestureKind, PairPin, SurfaceRole, TapwmBarV1},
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

/// Setting value that asks a connected bar client to handle the launcher or wallpaper.
pub const ON_BAR: &str = "bar";
/// Windows shrink on a spring that does not bounce.
const STIFFNESS: f64 = 400.0;
const DAMPING: f64 = 40.0;
/// It is worked out in steps no longer than this, in seconds.
const STEP: f64 = 0.004;
/// A pause between frames counts as no more than this.
const LONGEST_FRAME: Duration = Duration::from_millis(40);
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
#[derive(Debug, Default)]
struct Room {
    now: f64,
    wanted: f64,
    /// In pixels per second.
    velocity: f64,
}

impl Room {
    fn is_moving(&self) -> bool {
        self.now != self.wanted
    }

    fn tick(&mut self, passed: Duration, instant: bool) {
        let passed = passed.min(LONGEST_FRAME).as_secs_f64();
        let steps = (passed / STEP).ceil();
        for _ in 0..steps as usize {
            let step = passed / steps;
            self.velocity +=
                ((self.wanted - self.now) * STIFFNESS - self.velocity * DAMPING) * step;
            self.now += self.velocity * step;
        }
        if instant || ((self.wanted - self.now).abs() < 0.4 && self.velocity.abs() < 4.0) {
            (self.now, self.velocity) = (self.wanted, 0.0);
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
    /// The picture that it was asked to show.
    wallpaper: String,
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
        self.room.now > 0.0 || self.room.wanted > 0.0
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
        let area = self.usable.to_f64();
        if self.bar.room.now <= 0.0 || area.size.h <= 0.0 {
            return None;
        }
        let room = self.bar.room.now.min(area.size.h * MOST_ROOM);
        Some(Shrunk {
            zoom: 1.0 - room / area.size.h,
            gap: GAP * (room / ALL_GAP).min(1.0),
            area,
            position: self.strip.position(),
        })
    }

    /// Where the strip or the overview is, in pages from the first one.
    pub fn position_in_pages(&self) -> f64 {
        let position = self.overview.position();
        position.unwrap_or_else(|| self.strip.position())
    }

    /// How far the empty page is from where it fills the screen.
    pub fn empty_page_offset(&self) -> Point<f64, Logical> {
        let page = self.strip.empty_page();
        match self.shrunk() {
            Some(shrunk) => {
                let lift = shrunk.area.size.h * (1.0 - shrunk.zoom);
                let away = (page as f64 - shrunk.position) * shrunk.pitch();
                (away, -lift).into()
            }
            None => (self.strip.offset(page), 0.0).into(),
        }
    }

    /// Whether a finger that lands here is for the bar.
    pub fn is_on_bar(&self, pos: Point<f64, Logical>) -> bool {
        let Some(link) = &self.bar.link else {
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
        let passed = now.saturating_sub(self.bar.now);
        self.bar.now = now;
        if self.bar.room.is_moving() {
            self.bar.room.tick(passed, instant);
        }
        let position = self.position_in_pages();
        if let Some(link) = &self.bar.link {
            if self.bar.position != Some(position) {
                self.bar.position = Some(position);
                link.bar.position(position);
            }
        }
    }

    /// The bar has drawn itself, so what it asked for before goes with that.
    pub fn commit_bar(&mut self, surface: &WlSurface) {
        let link = self.bar.link.as_ref();
        if link.is_some_and(|link| link.surface == *surface) {
            if let Some(previews) = self.bar.ready.take() {
                self.bar.previews = previews;
                self.needs_redraw = true;
            }
        }
    }

    /// Tell the bar of this screen if anything about the strip changed.
    pub fn update_bar(&mut self) {
        let rotation_locked = self.bar.is_there() && self.is_rotation_locked();
        let Some(link) = &self.bar.link else { return };
        if !link.bar.is_alive() || !link.surface.is_alive() {
            self.let_go_of_bar();
            return;
        }
        let shortcuts = self.shortcuts_now();
        if self.bar.shortcuts.as_ref() != Some(&shortcuts) {
            for (name, keys, longest) in shortcuts.clone() {
                link.bar.shortcut(name, keys, longest);
            }
            link.bar.shortcuts();
            self.bar.shortcuts = Some(shortcuts);
        }
        let x11 = self.x11.display_in_use();
        if self.bar.x11 != x11 {
            link.bar.x11(x11.clone().unwrap_or_default());
            self.bar.x11 = x11;
        }
        let wallpaper = self.wallpaper.for_bar();
        if self.bar.wallpaper != wallpaper {
            link.bar.wallpaper(wallpaper.to_string());
            self.bar.wallpaper = wallpaper.to_string();
        }
        let is_open = self.overview.is_open();
        if self.bar.knows_overview != is_open {
            link.bar.overview(is_open.into());
            self.bar.knows_overview = is_open;
            self.bar.pins.clear();
        }
        let pages = self.strip.pages();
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
            focus: self.strip.focused_page() as u32,
            active: self.strip.focused().map_or(0, number),
            page_width: self.usable.size.w + self.config.separator_width,
            height: self.usable.size.h,
            below: self.output_size().h - self.usable.loc.y - self.usable.size.h,
            keyboard: self.keyboards.is_attached(),
            rotation_locked,
            show_keys: self.show_keys_setting(),
        };
        if self.bar.told.as_ref() == Some(&told) {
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
        self.bar.told = Some(told);
        // Also when nothing is drawn, as this can be the first time.
        self.bar.position = None;
        self.needs_redraw = true;
        let there = |preview: &Preview| self.strip.page_of(&preview.window).is_some();
        self.bar.previews.retain(there);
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
        let room = std::mem::take(&mut self.bar.room);
        self.bar = Bar {
            room: Room {
                wanted: 0.0,
                ..room
            },
            now: self.bar.now,
            ..Bar::default()
        };
        let now = self.now();
        self.strip.fling(0.0, now);
        self.needs_redraw = true;
    }

    /// The window on this strip with a number.
    fn numbered(&self, wanted: u32) -> Option<Window> {
        let mut windows = self.strip.items();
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
                    self.strip.focus_on_page(&window);
                    self.strip.page_of(&window)
                });
                if let Some(page) = page {
                    self.bar_goes_to(page);
                }
            }
            Request::Pair { first, second } => {
                if let (Some(first), Some(second)) = (self.numbered(first), self.numbered(second)) {
                    if let Some(page) = self.strip.pair(&first, &second, now) {
                        self.bar_goes_to(page);
                    }
                }
            }
            Request::SetPairPin { first, second, pin } => {
                let both = [first, second];
                let is_there = both.iter().all(|window| self.numbered(*window).is_some());
                if let (Ok(pin), true) = (pin.into_result(), is_there && self.bar.knows_overview) {
                    self.bar.pins.retain(|(known, _)| *known != both);
                    self.bar.pins.push((both, pin));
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
                self.strip.slide_to(position, now);
            }
            Request::Grab => {
                self.bar_moves_strip();
                self.strip.drag_begin();
            }
            Request::Drag { distance } => self.strip.drag_to(distance * self.bar_scale()),
            Request::Fling { speed } => self.strip.fling(speed * self.bar_scale(), now),
            Request::SetRoom { height } => {
                self.dismiss_popups();
                self.bar.room.wanted = f64::from(height.max(0));
                // Time that passed while nothing moved does not count.
                self.bar.now = now;
            }
            Request::AddPreview {
                window,
                x,
                y,
                width,
                height,
            } => {
                if self.bar.added.len() < MOST_PREVIEWS && width > 0.0 && height > 0.0 {
                    let place = Rectangle::new((x, y).into(), Size::from((width, height)));
                    let window = self.numbered(window);
                    let preview = window.map(|window| Preview { window, place });
                    self.bar.added.extend(preview);
                }
            }
            Request::ShowPreviews => self.bar.ready = Some(std::mem::take(&mut self.bar.added)),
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
                    Ok(tapwm_bar_v1::Command::Overview) => Command::Overview,
                    Ok(tapwm_bar_v1::Command::Launcher) => Command::Launcher,
                    Ok(tapwm_bar_v1::Command::OnScreenKeyboard) => Command::OnScreenKeyboard,
                    Ok(tapwm_bar_v1::Command::RotationLock) => Command::RotationLock,
                    Ok(tapwm_bar_v1::Command::Lock) => Command::Lock,
                    Ok(tapwm_bar_v1::Command::LogOut) => Command::Quit,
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
        self.needs_redraw = true;
    }

    /// The program of the bar also has the control panel.
    pub fn toggle_control_panel(&self) {
        if let Some(link) = &self.bar.link {
            link.bar.toggle_panel();
        }
    }

    /// The same for its page to turn the computer off. Returns whether there is one.
    pub fn toggle_power_menu(&self) -> bool {
        if let Some(link) = &self.bar.link {
            link.bar.toggle_power_menu();
        }
        self.bar.link.is_some()
    }

    /// So it does for a launcher.
    pub fn toggle_search(&self) {
        if let Some(link) = &self.bar.link {
            link.bar.toggle_search();
        }
    }

    /// Pull the control panel down with fingers centered at `x`, if that is known.
    pub fn pull_control_panel(&mut self, x: Option<f64>) {
        self.dismiss_popups();
        let x = x.unwrap_or(f64::from(self.output_size().w) / 2.0);
        if let Some(link) = &self.bar.link {
            self.bar.gesture = Some(GestureKind::PanelPull);
            link.bar.gesture_begin(GestureKind::PanelPull, x);
        }
    }

    pub fn move_control_panel(&self, distance: f64) {
        if self.bar.gesture == Some(GestureKind::PanelPull) {
            if let Some(link) = &self.bar.link {
                link.bar.gesture_update(distance);
            }
        }
    }

    pub fn let_go_of_control_panel(&mut self, speed: f64) {
        if self.bar.gesture == Some(GestureKind::PanelPull) {
            self.bar.gesture = None;
            if let Some(link) = &self.bar.link {
                link.bar.gesture_end(speed.clamp(-FASTEST, FASTEST));
            }
        }
    }

    pub fn cancel_control_panel(&mut self) {
        if self.bar.gesture == Some(GestureKind::PanelPull) {
            self.bar.gesture = None;
            if let Some(link) = &self.bar.link {
                link.bar.gesture_cancel();
            }
        }
    }

    /// Fingers hold still on the windows. `x` is their middle, if that is known.
    pub fn hold_bar(&mut self, x: Option<f64>) {
        if self.overview.is_open() {
            return;
        }
        self.dismiss_popups();
        let x = x.unwrap_or(f64::from(self.output_size().w) / 2.0);
        if let Some(link) = &self.bar.link {
            self.bar.gesture = Some(GestureKind::Previews);
            link.bar.gesture_begin(GestureKind::Previews, x);
        }
    }

    pub fn move_held_bar(&self, distance: f64) {
        if self.bar.gesture == Some(GestureKind::Previews) {
            if let Some(link) = &self.bar.link {
                link.bar.gesture_update(distance);
            }
        }
    }

    pub fn let_go_of_held_bar(&mut self) {
        if self.bar.gesture == Some(GestureKind::Previews) {
            self.bar.gesture = None;
            if let Some(link) = &self.bar.link {
                link.bar.gesture_end(0.0);
            }
        }
    }

    pub fn cancel_held_bar(&mut self) {
        if self.bar.gesture == Some(GestureKind::Previews) {
            self.bar.gesture = None;
            if let Some(link) = &self.bar.link {
                link.bar.gesture_cancel();
            }
        }
    }

    /// Strip pixels for one that a finger moves over windows, which are smaller with a bar.
    fn bar_scale(&self) -> f64 {
        let stride = f64::from(self.usable.size.w + self.config.separator_width);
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
        self.strip.spring_to_page(page, now);
    }
}

impl GlobalDispatch<TapwmBarManagerV1, ()> for App {
    fn bind(
        _app: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<TapwmBarManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _data: &()) -> bool {
        may(&client, Feature::Windows) && may(&client, Feature::Panels)
    }
}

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
                app.bar.link = Some(link);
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
            let link = app.bar.link.as_ref();
            if link.is_some_and(|link| link.bar == *bar) {
                app.bar_request(client, request);
            }
        });
    }

    fn destroyed(app: &mut Self, _client: ClientId, bar: &TapwmBarV1, monitor: &Option<MonitorId>) {
        let Some(monitor) = *monitor else { return };
        app.on(monitor, |app| {
            let link = app.bar.link.as_ref();
            if link.is_some_and(|link| link.bar == *bar) {
                app.let_go_of_bar();
            }
        });
    }
}
