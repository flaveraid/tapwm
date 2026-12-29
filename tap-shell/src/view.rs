//! The bar of one screen: puts together the map, the fingers and the drawing.

use std::{error::Error, os::fd::BorrowedFd, path::Path, time::Duration};

use wayland_client::{
    protocol::{wl_buffer::WlBuffer, wl_output::WlOutput, wl_surface::WlSurface},
    Proxy, QueueHandle,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor as Edge, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use crate::{
    backend::{BarBackend, Capabilities, Command as Request, PairPin, ShowKeys, SurfaceRole},
    buffers::Buffers,
    card::damage,
    card::Cover,
    clock::Now,
    config::{Config, Mode},
    draw::{self, Canvas, Hover, Labels},
    finder,
    glass::Background,
    map::{self, Corner, Look, Piece, Rect, Strip, Window, RESERVED},
    motion::Spring,
    pills::{self, Pill, Shortcut},
    popup::{Anchor, Popup, Side},
    progress::Progress,
    sheet::{self, Sheet},
    touch::{Act, Command, Drag, DragAct, Options, Scene, Touch},
    tray::{Entry, Item},
    wallpaper::Wallpaper,
    wayland::{Globals, State},
};

/// Heights of the surface: while the bar is larger, and with previews.
const GROWN: f64 = 80.0;
const TALL: f64 = 256.0;
/// The bar goes back to the middle after this, and slower than other movements.
const RECENTER: Duration = Duration::from_millis(1200);
const RECENTER_PACE: f64 = 0.5;
/// How long the mouse has to rest on a piece for a preview, and how long that stays after.
const HOVER_DELAY: Duration = Duration::from_millis(280);
const HOVER_REST: Duration = Duration::from_millis(200);
/// How long until the preview goes along to another piece. The way to the cross on the
/// preview can lead over the next one.
const HOVER_SWITCH: Duration = Duration::from_millis(90);
/// One window for each turn of the wheel, and no more often than this.
const WHEEL: Duration = Duration::from_millis(180);
/// A finger that rests this long on a tray icon gets its menu, before that would open the
/// previews.
const TRAY_HOLD: Duration = Duration::from_millis(450);
/// Space between a piece and its menu, and the least height of one.
const MENU_GAP: f64 = 8.0;
const MENU_LEAST: f64 = 100.0;
/// Home is ready from the last window on, which is one page away from it. Being pulled further
/// away there does not count.
const NEAR: f64 = 1.9;
/// What the mouse goes by among fingers.
pub const MOUSE: i32 = -1;

/// Which of the surfaces of a bar something is about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part {
    Bar,
    /// Over the windows that are small, for fingers that move them.
    Cover,
    Menu,
    /// Everywhere else while there is a menu.
    MenuCover,
    Panel,
    PanelCover,
    /// A new notification.
    Bubble,
    /// The apps on the empty screen, and those that show over the windows.
    New,
    Finder,
    /// The picture behind the windows.
    Wallpaper,
}

/// What the bar needs from the tray and the rest.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// The menu of a window, to show at this place.
    Menu(u32, Anchor),
    /// Choose an entry of the icon with this key.
    Choose(String, i32),
    /// The entries below this one will show.
    Prepare(String, i32),
    /// A click on the tray icon with this key, and the menu of one. Both have the place for the
    /// menu, as a click can open that, too.
    Activate(String, Anchor),
    TrayMenu(String, Anchor),
    /// Put it on the bar, or take it away from there.
    PinTray(String),
    /// The menu is closed.
    Closed,
    /// Open the control panel.
    Panel,
    /// Search among windows and apps.
    Search,
    /// Pin this window and the one beside it to Home.
    PinPair(u32),
}

pub struct View {
    /// What the registry calls the screen.
    pub id: u32,
    pub output: WlOutput,
    pub scale: u32,
    pub surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    bar: Box<dyn BarBackend>,
    cover: Option<Cover>,
    wallpaper: Option<Wallpaper>,

    /// Not known until the compositor says so.
    width: Option<f64>,
    height: f64,
    pub strip: Strip,
    /// The overview is open on this screen.
    pub in_overview: bool,
    /// Windows that belong to the next list.
    incoming: Vec<Window>,
    /// What `Labels::needs` said about the strip.
    needs: Option<Vec<f64>>,
    /// Those with a name, and those that belong to the next list.
    shortcuts: Vec<Shortcut>,
    incoming_shortcuts: Vec<Shortcut>,
    pills: Vec<Pill>,

    pub touch: Touch,
    drag: Drag,
    open: bool,
    grown: Spring,
    opened: Spring,
    shift: Spring,
    recenter: Option<Duration>,
    room: i32,

    mouse: Option<(f64, f64)>,
    /// The height of the surface when a finger or a button went down on it. Until that is
    /// let go, the compositor counts from where the surface began then.
    held: Option<f64>,
    /// What the mouse rests on, and since when.
    pointed: Option<u32>,
    pointed_since: Duration,
    hover: Option<u32>,
    hover_x: Spring,
    /// How many pieces there is room for.
    units: Spring,
    wheel: Duration,

    now: Option<Now>,
    clock_width: f64,
    /// A finger on what is in a corner, and since when.
    on_corner: Option<(i32, Corner, Duration)>,
    /// Tray icons that are pinned.
    tray: Vec<Item>,

    pub popup: Option<Popup>,
    pub asks: Vec<Ask>,

    canvas: Option<Canvas>,
    background: Background,
    buffers: Buffers,
    previews: Vec<(u32, Rect)>,
    region: Vec<Rect>,
    needs_draw: bool,
    frame_pending: bool,
    ticked: Duration,
}

impl View {
    pub fn new(
        id: u32,
        output: WlOutput,
        globals: &Globals,
        qh: &QueueHandle<State>,
        make_bar: impl FnOnce(&WlSurface) -> Box<dyn BarBackend>,
    ) -> Self {
        let surface = globals.compositor.create_surface(qh, ());
        let layer = globals.layer_shell.get_layer_surface(
            &surface,
            Some(&output),
            Layer::Top,
            "tap-shell-bar".into(),
            qh,
            (id, Part::Bar),
        );
        layer.set_anchor(Edge::Bottom | Edge::Left | Edge::Right);
        layer.set_size(0, RESERVED as u32);
        layer.set_exclusive_zone(RESERVED as i32);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let bar = make_bar(&surface);
        surface.commit();
        Self {
            id,
            output,
            scale: 1,
            surface,
            layer,
            bar,
            cover: None,
            wallpaper: None,
            width: None,
            height: RESERVED,
            strip: Strip::default(),
            in_overview: false,
            incoming: Vec::new(),
            needs: None,
            shortcuts: Vec::new(),
            incoming_shortcuts: Vec::new(),
            pills: Vec::new(),
            touch: Touch::default(),
            drag: Drag::default(),
            open: false,
            grown: Spring::default(),
            opened: Spring::default(),
            shift: Spring::default(),
            recenter: None,
            room: 0,
            mouse: None,
            held: None,
            pointed: None,
            pointed_since: Duration::ZERO,
            hover: None,
            hover_x: Spring::default(),
            units: Spring::default(),
            wheel: Duration::ZERO,
            now: None,
            clock_width: 0.0,
            on_corner: None,
            tray: Vec::new(),
            popup: None,
            asks: Vec::new(),
            canvas: None,
            background: Background::default(),
            buffers: Buffers::default(),
            previews: Vec::new(),
            region: Vec::new(),
            needs_draw: true,
            frame_pending: false,
            ticked: Duration::ZERO,
        }
    }

    pub fn destroy(mut self) {
        self.uncover();
        self.drop_wallpaper();
        self.bar.destroy();
        self.layer.destroy();
        self.background.destroy();
        self.surface.destroy();
        self.close_popup();
        self.buffers.destroy();
        if self.output.version() >= 3 {
            self.output.release();
        }
    }

    pub fn capabilities(&self) -> Capabilities {
        self.bar.capabilities()
    }

    /// Which part of this bar a surface is.
    pub fn part(&self, surface: &WlSurface) -> Option<Part> {
        if self.surface == *surface {
            return Some(Part::Bar);
        }
        if let Some(part) = self.popup.as_ref().and_then(|popup| popup.part(surface)) {
            return Some(part);
        }
        let cover = self.cover.as_ref()?;
        (cover.surface == *surface).then_some(Part::Cover)
    }

    pub fn mark_empty_page(&self, surface: &WlSurface) {
        if self.bar.capabilities().strip_physics {
            self.bar.set_surface_role(surface, SurfaceRole::EmptyPage);
        }
    }

    pub fn mark_self_animated(&self, surface: &WlSurface) {
        self.bar
            .set_surface_role(surface, SurfaceRole::SelfAnimated);
    }

    /// Show the picture in this file behind the windows, or none with "".
    pub fn set_wallpaper(&mut self, path: &str, globals: &Globals, qh: &QueueHandle<State>) {
        let path = Path::new(path);
        match &mut self.wallpaper {
            _ if path.as_os_str().is_empty() => self.drop_wallpaper(),
            Some(wallpaper) => wallpaper.set_path(path),
            None => {
                let screen = (&self.output, self.id);
                self.wallpaper = Some(Wallpaper::new(path, screen, globals, qh));
            }
        }
    }

    pub fn drop_wallpaper(&mut self) {
        if let Some(wallpaper) = self.wallpaper.take() {
            wallpaper.destroy();
        }
    }

    pub fn update_wallpaper(
        &mut self,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        match &mut self.wallpaper {
            Some(wallpaper) => wallpaper.update(self.scale, self.id, globals, qh),
            None => Ok(()),
        }
    }

    /// Readable once the wallpaper has been read.
    pub fn wallpaper_fd(&self) -> Option<BorrowedFd<'_>> {
        self.wallpaper.as_ref().and_then(Wallpaper::fd)
    }

    /// Names or icons may be different now.
    pub fn restyle(&mut self) {
        self.needs = None;
        self.needs_draw = true;
    }

    pub fn set_scale(&mut self, scale: u32) {
        self.scale = scale;
        self.canvas = None;
        self.restyle();
    }

    // ---- What tapwm says ----

    pub fn configured(&mut self, part: Part, serial: u32, width: u32, height: u32) {
        if part == Part::Wallpaper {
            if let Some(wallpaper) = &mut self.wallpaper {
                wallpaper.configured(serial, width, height);
            }
            return;
        }
        match (part, &mut self.cover) {
            (Part::Bar, _) => {
                self.layer.ack_configure(serial);
                let width = Some(f64::from(width.max(1)));
                if self.width != width {
                    self.width = width;
                    self.canvas = None;
                    self.restyle();
                }
            }
            (Part::Cover, Some(cover)) => {
                cover.configured(serial, width, height);
            }
            (Part::Menu | Part::MenuCover, _) => {
                if let Some(popup) = &mut self.popup {
                    popup.configured(part, serial, width, height);
                }
            }
            _ => {}
        }
    }

    pub fn window_listed(&mut self, window: Window) {
        self.incoming.push(window);
    }

    /// All windows are listed, so this is the strip now.
    pub fn strip_changed(&mut self, strip: Strip) {
        let show_keys = strip
            .show_keys
            .filter(|_| self.bar.capabilities().show_keys);
        self.strip = Strip {
            windows: std::mem::take(&mut self.incoming),
            position: self.strip.position,
            show_keys,
            ..strip
        };
        self.units.to = map::units(&self.strip);
        if self.units.now == 0.0 {
            self.units.jump(self.units.to);
        }
        let is_there = |id: &u32| self.strip.windows.iter().any(|w| w.id == *id);
        self.hover = self.hover.filter(is_there);
        self.pointed = self.pointed.filter(is_there);
        let is_gone = |popup: &Popup| popup.window.is_some_and(|window| !is_there(&window));
        if self.popup.as_ref().is_some_and(is_gone) {
            self.close_popup();
        }
        self.restyle();
    }

    pub fn shortcut_listed(&mut self, shortcut: Shortcut) {
        if self.bar.capabilities().shortcuts {
            self.incoming_shortcuts.push(shortcut);
        }
    }

    /// The same for shortcuts.
    pub fn shortcuts_changed(&mut self) {
        if !self.bar.capabilities().shortcuts {
            self.incoming_shortcuts.clear();
            self.shortcuts.clear();
            return;
        }
        self.shortcuts = std::mem::take(&mut self.incoming_shortcuts);
        self.restyle();
    }

    pub fn moved(&mut self, position: f64) {
        self.strip.position = position;
        self.needs_draw = true;
    }

    pub fn frame_done(&mut self, part: Part) {
        match (part, &mut self.popup) {
            (Part::Bar, _) => self.frame_pending = false,
            (Part::Menu, Some(popup)) => popup.card.frame_done(),
            _ => {}
        }
    }

    pub fn buffer_released(&mut self, buffer: &WlBuffer) {
        self.buffers.released(buffer);
        if let Some(cover) = &mut self.cover {
            cover.buffers.released(buffer);
        }
        if let Some(popup) = &mut self.popup {
            popup.buffer_released(buffer);
        }
    }

    /// Say which windows have an icon in the tray, which want to be looked at, and how far they are.
    pub fn mark_windows(&mut self, marks: impl Fn(&Window) -> (bool, bool, Option<Progress>)) {
        for window in &mut self.strip.windows {
            let marks = marks(window);
            if (window.in_tray, window.attention, window.progress) != marks {
                (window.in_tray, window.attention, window.progress) = marks;
                self.needs_draw = true;
            }
        }
    }

    /// Show these tray icons beside the clock.
    pub fn set_tray(&mut self, items: Vec<Item>) {
        if self.tray != items {
            // The number may mean another one now.
            self.on_corner = self
                .on_corner
                .filter(|(_, corner, _)| !matches!(corner, Corner::Tray(_)));
            self.tray = items;
            self.restyle();
        }
    }

    // ---- The menu of a window ----

    /// Where the menu of a window goes: above its piece, or above the name on its preview.
    fn anchor(&self, window: u32, mouse: bool, config: &Config) -> Option<Anchor> {
        let look = self.look(config);
        let pieces = self.pieces(&look);
        let is_it = |piece: &&Piece| {
            let own = piece.window.map(|index| self.strip.windows[index].id);
            own == Some(window)
        };
        let place = pieces.iter().find(is_it)?.place;
        let bottom = if self.open {
            place.y + place.h - map::FOOT
        } else {
            place.y - MENU_GAP
        };
        Some(Anchor {
            x: match self.mouse {
                Some((x, _)) if mouse => x,
                _ => place.right(),
            },
            // The button is at that end of the preview.
            is_end: !mouse,
            side: Side::Above(look.height - RESERVED - bottom),
            mouse,
        })
    }

    fn ask_for_menu(&mut self, window: u32, mouse: bool, config: &Config) {
        self.close_popup();
        self.hover = None;
        self.needs_draw = true;
        let anchor = self.anchor(window, mouse, config);
        let ask = anchor.map(|anchor| Ask::Menu(window, anchor));
        self.asks.extend(ask);
    }

    /// Where the menu of a tray icon on the bar goes.
    fn tray_anchor(&self, index: usize, mouse: bool, config: &Config) -> Option<Anchor> {
        let look = self.look(config);
        let mut corners = map::corners(&look, &self.pills).into_iter();
        let place = corners.find_map(|(it, place)| (it == Corner::Tray(index)).then_some(place))?;
        Some(Anchor {
            x: place.right(),
            is_end: true,
            side: Side::Above(look.height - RESERVED - place.y + MENU_GAP),
            mouse,
        })
    }

    fn ask_for_tray_menu(&mut self, index: usize, mouse: bool, config: &Config) {
        let anchor = self.tray_anchor(index, mouse, config);
        let (Some(anchor), Some(item)) = (anchor, self.tray.get(index)) else {
            return;
        };
        let ask = Ask::TrayMenu(item.key.clone(), anchor);
        self.close_popup();
        self.hover = None;
        self.needs_draw = true;
        self.asks.push(ask);
    }

    /// `key` is for the tray icon that the entries are from. `offers` are whether there is a Home
    /// to pin windows to, and whether that icon is on the bar, if there is one.
    pub fn open_popup(
        &mut self,
        (window, anchor): (Option<u32>, Anchor),
        key: Option<String>,
        entries: Vec<Entry>,
        (has_home, is_pinned): (bool, Option<bool>),
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        self.close_popup();
        let is_there = |window| self.strip.windows.iter().any(|w| w.id == window);
        if !window.is_none_or(is_there) {
            return Ok(());
        }
        let room = match anchor.side {
            Side::Above(bottom) => self.strip.height - bottom,
            Side::Below(top) => self.screen().1 - top,
        };
        let mut sheet = Sheet::new(
            entries,
            window.is_some(),
            anchor.mouse,
            (room - MENU_GAP).max(MENU_LEAST),
        );
        if has_home
            && self.bar.capabilities().pair_pins
            && window.is_some_and(|window| self.beside(window).is_some())
        {
            sheet.offer_pair();
        }
        if let Some(is_pinned) = is_pinned {
            sheet.offer_tray(is_pinned);
        }
        let screen = ((&self.output, self.id), self.screen().0);
        let popup = Popup::new(window, key, sheet, anchor, screen, globals, qh);
        self.popup = Some(popup);
        Ok(())
    }

    pub fn close_popup(&mut self) {
        if let Some(popup) = self.popup.take() {
            popup.destroy();
            self.asks.push(Ask::Closed);
        }
    }

    fn sheet_act(&mut self, act: Option<sheet::Act>) {
        let (Some(act), Some(popup)) = (act, &mut self.popup) else {
            return;
        };
        let (window, key) = (popup.window, popup.key.clone());
        match act {
            sheet::Act::Redraw => popup.card.needs_draw = true,
            sheet::Act::Changed => popup.resized(),
            sheet::Act::Prepare(entry) => {
                popup.resized();
                self.asks.extend(key.map(|key| Ask::Prepare(key, entry)));
            }
            sheet::Act::Choose(entry) => {
                self.asks.extend(key.map(|key| Ask::Choose(key, entry)));
                self.leave_popup();
            }
            sheet::Act::PinPair => {
                self.asks.extend(window.map(Ask::PinPair));
                self.leave_popup();
            }
            sheet::Act::PinTray => {
                self.asks.extend(key.map(Ask::PinTray));
                self.leave_popup();
            }
            sheet::Act::CloseWindow => {
                if let Some(window) = window {
                    self.bar.close_window(window);
                }
                self.leave_popup();
            }
        }
    }

    /// Something was chosen, so the previews are not needed any more either.
    fn leave_popup(&mut self) {
        self.close_popup();
        if self.open {
            self.close();
        }
    }

    // ---- The state of the bar ----

    /// The size of the screen, except for what other bars reserve.
    pub fn screen(&self) -> (f64, f64) {
        (self.width.unwrap_or(1.0), self.strip.height + RESERVED)
    }

    /// It shows previews.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The middle and the width of the piece of a window.
    pub fn piece_of(&self, window: u32, config: &Config) -> Option<(f64, f64)> {
        let pieces = self.pieces(&self.look(config));
        let is_it = |piece: &&Piece| {
            let own = piece.window.map(|index| self.strip.windows[index].id);
            own == Some(window)
        };
        let place = pieces.iter().find(is_it)?.place;
        Some((place.x + place.w / 2.0, place.w))
    }

    /// The same for what has no window: the clock, or the middle.
    pub fn elsewhere(&self, config: &Config) -> (f64, f64) {
        let look = self.look(config);
        let clock = map::clock(&look);
        clock.map_or((look.width / 2.0, 120.0), |place| {
            (place.x + place.w / 2.0, place.w)
        })
    }

    pub fn go_to_window(&self, window: u32) {
        self.bar.go_to_window(window);
    }

    /// The two windows that share a page with this one, from the left or the top.
    pub fn beside(&self, window: u32) -> Option<[&Window; 2]> {
        let windows = &self.strip.windows;
        let page = windows.iter().find(|own| own.id == window)?.page;
        self.pairs().find(|[first, _]| first.page == page)
    }

    /// All windows that share a page with another one.
    pub fn pairs(&self) -> impl Iterator<Item = [&Window; 2]> {
        let pages = self.strip.windows.chunk_by(|a, b| a.page == b.page);
        pages.filter_map(|page| match page {
            [first, second] => Some([first, second]),
            _ => None,
        })
    }

    pub fn tell_pair_pin(&self, [first, second]: [u32; 2], pin: PairPin) {
        if self.bar.capabilities().pair_pins {
            self.bar.set_pair_pin(first, second, pin);
        }
    }

    /// Have these two share a page.
    pub fn pair(&self, first: u32, second: u32) {
        if self.bar.capabilities().strip_physics {
            self.bar.pair(first, second);
        }
    }

    /// Show the on-screen keyboard, or hide it.
    pub fn show_keys(&self, show: bool) {
        if !self.bar.capabilities().show_keys {
            return;
        }
        self.bar.run(if show {
            Request::Type
        } else {
            Request::StopTyping
        });
    }

    /// The windows follow a finger that is not on them.
    pub fn drag_strip(&self, act: &finder::Act) {
        if !self.bar.capabilities().strip_physics {
            return;
        }
        match act {
            finder::Act::Grab => self.bar.grab(),
            finder::Act::Drag(distance) => self.bar.drag(*distance),
            finder::Act::Fling(speed) => self.bar.fling(*speed),
            _ => {}
        }
    }

    /// The empty page after the last one is where the strip goes, or is.
    pub fn is_on_new(&self) -> bool {
        self.bar.capabilities().strip_physics && self.strip.focus >= self.strip.pages
    }

    /// Whether something of the empty page shows, or `None` if it is so far away that it does not
    /// have to be ready.
    pub fn empty_page(&self) -> Option<bool> {
        if !self.bar.capabilities().strip_physics {
            return None;
        }
        let strip = &self.strip;
        let width = self.width.filter(|_| strip.height > 0.0)?;
        let away = strip.pages as f64 - strip.position;
        let zoom = 1.0 - self.opened.now * f64::from(map::ROOM_OPEN) / strip.height;
        (away < NEAR).then_some(away * strip.page_width * zoom < width)
    }

    pub fn toggle_rotation_lock(&self) {
        self.bar.run(Request::RotationLock);
    }

    pub fn set_show_keys(&self, when: ShowKeys) {
        if self.bar.capabilities().show_keys {
            self.bar.set_show_keys(when);
        }
    }

    pub fn lock(&self) {
        self.bar.run(Request::Lock);
    }

    pub fn log_out(&self) {
        self.bar.run(Request::LogOut);
    }

    /// Whether there are names on the bar.
    pub fn is_desktop(&self, config: &Config) -> bool {
        match config.mode {
            Mode::Auto => self.strip.keyboard,
            mode => mode == Mode::Desktop,
        }
    }

    /// What the clock shows. `None` hides it.
    pub fn set_now(&mut self, now: Option<Now>) {
        if self.now != now {
            self.now = now;
            self.restyle();
        }
    }

    fn touch_options(&self, config: &Config) -> Options {
        let caps = self.bar.capabilities();
        Options {
            start_anywhere: config.start_anywhere,
            short_slides: config.short_slides,
            strip_physics: caps.strip_physics,
            live_previews: caps.live_previews,
            show_keys: caps.show_keys,
            compositor_edge_gestures: caps.compositor_edge_gestures,
        }
    }

    fn look(&self, config: &Config) -> Look {
        let is_desktop = self.is_desktop(config);
        let caps = self.bar.capabilities();
        Look {
            width: self.width.unwrap_or(1.0),
            height: self.height,
            desktop: is_desktop,
            grown: self.grown.now,
            open: self.opened.now,
            shift: self.shift.now,
            clock: if config.has_clock(is_desktop) {
                self.clock_width
            } else {
                0.0
            },
            keys: config.keyboard_button && caps.show_keys && self.strip.show_keys.is_some(),
            tray: self.tray.len(),
            pills: map::pills_width(&self.pills),
            // They go along with the last window, as they are of no use on Home.
            pills_shown: (self.strip.pages as f64 - self.strip.position).clamp(0.0, 1.0),
            units: self.units.now,
            need: map::widest_need(&self.strip, self.needs.as_deref().unwrap_or_default()),
        }
    }

    fn pieces(&self, look: &Look) -> Vec<Piece> {
        let needs = self.needs.as_deref().unwrap_or_default();
        map::pieces(&self.strip, needs, look)
    }

    /// Have fingers do something, with all that they need to know.
    fn touched(&mut self, config: &Config, what: impl FnOnce(&mut Touch, &Scene) -> Vec<Act>) {
        let look = self.look(config);
        let pieces = self.pieces(&look);
        let options = self.touch_options(config);
        let mut touch = std::mem::take(&mut self.touch);
        let acts = what(
            &mut touch,
            &Scene {
                strip: &self.strip,
                needs: self.needs.as_deref().unwrap_or_default(),
                pieces: &pieces,
                look: &look,
                options,
                open: self.open,
            },
        );
        self.touch = touch;
        for act in acts {
            self.perform(act, &look, config);
        }
    }

    fn perform(&mut self, act: Act, look: &Look, config: &Config) {
        let caps = self.bar.capabilities();
        match act {
            Act::Slide(position) => {
                if caps.strip_physics {
                    self.bar.slide(position);
                }
            }
            Act::Page(page) => {
                if caps.strip_physics {
                    self.bar.go_to_page(page as u32);
                }
            }
            Act::Window(window) => self.bar.go_to_window(window),
            Act::Grow(come) if caps.strip_physics => {
                self.grown.to = 1.0;
                self.come(come, look, false);
                if !look.desktop {
                    self.set_room(map::ROOM_GROWN);
                }
            }
            Act::Grow(_) => {}
            Act::Shrink if caps.strip_physics => {
                self.grown.to = 0.0;
                self.set_room(0);
                self.recenter = Some(self.ticked + RECENTER);
            }
            Act::Shrink => {}
            Act::Open(come) if caps.live_previews => {
                self.open = true;
                self.opened.to = 1.0;
                self.hover = None;
                self.come(come, look, true);
                self.set_room(map::ROOM_OPEN);
            }
            Act::Open(_) => {}
            Act::Close => self.close(),
            Act::Run(command) => self.bar.run(match command {
                Command::Overview => Request::Overview,
                Command::Keyboard => Request::OnScreenKeyboard,
            }),
            Act::New(page) => {
                if caps.strip_physics {
                    self.bar.go_to_page(page as u32);
                }
                if !config.search {
                    self.bar.run(Request::Launcher);
                } else if !caps.strip_physics {
                    self.asks.push(Ask::Search);
                }
            }
            Act::Search if config.search => self.asks.push(Ask::Search),
            Act::Search => self.bar.run(Request::Launcher),
            Act::Menu(window) => self.ask_for_menu(window, false, config),
        }
        self.needs_draw = true;
    }

    fn close(&mut self) {
        self.open = false;
        self.opened.to = 0.0;
        self.set_room(0);
        self.uncover();
        self.recenter = Some(self.ticked + RECENTER);
        self.needs_draw = true;
    }

    /// Bring the bar to a finger.
    fn come(&mut self, x: Option<f64>, look: &Look, open: bool) {
        self.recenter = None;
        if let Some(x) = x {
            self.shift.to = map::shift_to(look, x, open);
        }
    }

    fn set_room(&mut self, room: i32) {
        if !self.bar.capabilities().strip_physics {
            return;
        }
        if self.room != room {
            self.room = room;
            self.bar.set_room(room);
        }
    }

    // ---- Fingers and the mouse ----

    pub fn down(
        &mut self,
        part: Part,
        id: i32,
        pos: (f64, f64),
        at: f64,
        now: Duration,
        config: &Config,
    ) {
        self.ticked = self.ticked.max(now);
        if part == Part::Bar {
            self.held.get_or_insert(self.height);
        }
        match part {
            Part::Bar => {
                if let Some(corner) = self.corner_at(pos, config) {
                    if self.is_desktop(config) {
                        self.on_corner = Some((id, corner, now));
                        self.hover = None;
                        self.needs_draw = true;
                        return;
                    }
                    // In tablet mode, a slide can begin there as well.
                    if !self.touch.is_down() {
                        self.on_corner = Some((id, corner, now));
                        self.needs_draw = true;
                    }
                }
                self.touched(config, |touch, scene| touch.down(id, pos, at, now, scene));
            }
            Part::Cover => {
                let acts = self.drag.down(id, pos, at);
                self.dragged(acts, config);
            }
            Part::Menu => {
                let act = self
                    .popup
                    .as_mut()
                    .and_then(|popup| popup.sheet.down(id, pos.1));
                self.sheet_act(act);
            }
            Part::MenuCover => self.close_popup(),
            _ => {}
        }
    }

    pub fn motion(
        &mut self,
        part: Part,
        id: i32,
        pos: (f64, f64),
        at: f64,
        now: Duration,
        config: &Config,
    ) {
        match part {
            Part::Bar => {
                let is_on_corner = self.on_corner.is_some_and(|(on, ..)| on == id);
                if is_on_corner && self.is_desktop(config) {
                    return;
                }
                let pos = self.as_it_is_now(pos);
                self.touched(config, |touch, scene| touch.motion(id, pos, at, now, scene));
            }
            Part::Cover => {
                let acts = self.drag.motion(id, pos, at);
                self.dragged(acts, config);
            }
            Part::Menu => {
                let act = self
                    .popup
                    .as_mut()
                    .and_then(|popup| popup.sheet.motion(id, pos.1));
                self.sheet_act(act);
            }
            _ => {}
        }
    }

    pub fn up(&mut self, part: Part, id: i32, at: f64, now: Duration, config: &Config) {
        self.ticked = self.ticked.max(now);
        match part {
            Part::Bar => {
                let on_corner = self.on_corner.take_if(|(on, ..)| *on == id);
                self.needs_draw |= on_corner.is_some();
                match on_corner.filter(|_| self.is_tap(id, config)) {
                    Some((_, Corner::Clock, _)) => self.asks.push(Ask::Panel),
                    Some((_, Corner::Keys, _)) => self.bar.run(Request::OnScreenKeyboard),
                    Some((_, Corner::Tray(index), _)) => match self.tray.get(index) {
                        Some(item) if item.is_only_menu() => {
                            self.ask_for_tray_menu(index, id == MOUSE, config);
                        }
                        Some(item) => {
                            let anchor = self.tray_anchor(index, id == MOUSE, config);
                            let ask = anchor.map(|it| Ask::Activate(item.key.clone(), it));
                            self.asks.extend(ask);
                        }
                        None => {}
                    },
                    Some((_, Corner::Pill(index), _)) if self.bar.capabilities().shortcuts => {
                        if let Some(pill) = self.pills.get(index) {
                            self.bar.send_shortcut(pill.shortcut.clone());
                        }
                    }
                    Some((_, Corner::Pill(_), _)) | None => {}
                }
                self.touched(config, |touch, scene| touch.up(id, at, scene));
            }
            Part::Cover => {
                let acts = self.drag.up(id, at);
                self.dragged(acts, config);
            }
            Part::Menu => {
                let act = self.popup.as_mut().and_then(|popup| popup.sheet.up(id));
                self.sheet_act(act);
            }
            _ => {}
        }
        if part == Part::Bar && !self.touch.is_down() {
            self.held = None;
        }
    }

    /// A position on the bar, where that is since the surface may have changed its height.
    fn as_it_is_now(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (x, y + self.height - self.held.unwrap_or(self.height))
    }

    /// Fingers hold still on the windows, with their middle here.
    pub fn hold(&mut self, x: f64, now: Duration, config: &Config) {
        if !self.bar.capabilities().live_previews {
            return;
        }
        self.ticked = self.ticked.max(now);
        self.close_popup();
        self.touched(config, |touch, scene| touch.hold(x, scene));
    }

    pub fn hold_to(&mut self, distance: f64, config: &Config) {
        if self.bar.capabilities().live_previews {
            self.touched(config, |touch, scene| touch.hold_to(distance, scene));
        }
    }

    pub fn hold_end(&mut self, now: Duration, config: &Config) {
        if !self.bar.capabilities().live_previews {
            return;
        }
        self.ticked = self.ticked.max(now);
        self.touched(config, |touch, scene| touch.hold_end(scene));
    }

    pub fn hold_cancel(&mut self, now: Duration, config: &Config) {
        if !self.bar.capabilities().live_previews {
            return;
        }
        self.ticked = self.ticked.max(now);
        self.touched(config, |touch, scene| touch.hold_cancel(scene));
    }

    pub fn cancel(&mut self, config: &Config) {
        self.held = None;
        self.on_corner = None;
        self.touched(config, |touch, scene| touch.cancel(scene));
        let acts = self.drag.cancel();
        self.dragged(acts, config);
        let act = self.popup.as_mut().and_then(|popup| popup.sheet.cancel());
        self.sheet_act(act);
    }

    /// Whether a finger in a corner has not begun something else, such as a slide.
    fn is_tap(&self, id: i32, config: &Config) -> bool {
        self.is_desktop(config) || (self.touch.is_tap(id) && !self.open)
    }

    fn corner_at(&self, pos: (f64, f64), config: &Config) -> Option<Corner> {
        if self.open {
            return None;
        }
        // Down to the edge of the screen, which is easier to hit.
        let is_on = |place: Rect| {
            let h = self.height - place.y;
            Rect { h, ..place }.contains(pos)
        };
        let mut corners = map::corners(&self.look(config), &self.pills).into_iter();
        corners.find_map(|(corner, place)| is_on(place).then_some(corner))
    }

    /// A finger moved the windows themselves.
    fn dragged(&mut self, acts: Vec<DragAct>, config: &Config) {
        let strip_physics = self.bar.capabilities().strip_physics;
        for act in acts {
            match act {
                DragAct::Grab if strip_physics => self.bar.grab(),
                DragAct::Move(distance) if strip_physics => self.bar.drag(distance),
                DragAct::Fling(speed) if strip_physics => self.bar.fling(speed),
                DragAct::Tap(x, y) => {
                    let look = self.look(config);
                    self.tap_window((x, y), &look);
                    self.close();
                }
                _ => {}
            }
        }
    }

    /// Go to the small window at this place.
    fn tap_window(&mut self, (x, y): (f64, f64), look: &Look) {
        let strip = &self.strip;
        let zoom = 1.0 - f64::from(map::ROOM_OPEN) / strip.height.max(1.0);
        let pitch = (strip.page_width * zoom.max(0.1)).max(1.0);
        let at = strip.position + (x - look.width / 2.0) / pitch;
        let page = at.round().clamp(0.0, strip.pages as f64);
        let windows: Vec<_> = strip.on_page(page as usize).collect();
        match windows[..] {
            [first, second] => {
                let part = |a: i32, b: i32| f64::from(a) / f64::from(a + b).max(1.0);
                // Side by side, both have the whole height.
                let is_first = if f64::from(first.height) < strip.height {
                    y / (strip.height * zoom).max(1.0) < part(first.height, second.height)
                } else {
                    at - page + 0.5 < part(first.width, second.width)
                };
                let window = if is_first { first } else { second };
                self.bar.go_to_window(window.id);
            }
            _ if self.bar.capabilities().strip_physics => self.bar.go_to_page(page as u32),
            _ => {}
        }
    }

    pub fn mouse_moved(&mut self, pos: Option<(f64, f64)>, now: Duration, config: &Config) {
        let pos = pos.map(|pos| self.as_it_is_now(pos));
        self.mouse = pos;
        let look = self.look(config);
        let pointed = pos.and_then(|pos| {
            let pieces = self.pieces(&look);
            let piece = map::piece_at(&pieces, pos)?;
            Some(self.strip.windows[pieces[piece].window?].id)
        });
        if pointed != self.pointed {
            self.pointed = pointed;
            self.pointed_since = now;
        }
        self.needs_draw = true;
    }

    fn is_on_hover(&self, look: &Look) -> bool {
        self.mouse.is_some_and(|pos| {
            let card = draw::hover_places(look, self.hover_x.now).card;
            // On the way there from the bar, too.
            let way = Rect {
                h: look.height - card.y,
                ..card
            };
            self.hover.is_some() && way.contains(pos)
        })
    }

    pub fn mouse_button(&mut self, pressed: bool, at: f64, now: Duration, config: &Config) {
        let Some(pos) = self.mouse else {
            return self.up(Part::Bar, MOUSE, at, now, config);
        };
        if pressed {
            self.held = Some(self.height);
        }
        let look = self.look(config);
        let places = draw::hover_places(&look, self.hover_x.now);
        if let (true, Some(window)) = (pressed, self.hover) {
            self.hover = None;
            self.pointed_since = now;
            self.needs_draw = true;
            if places.close.contains(pos) {
                return self.bar.close_window(window);
            }
            if places.card.contains(pos) {
                return self.bar.go_to_window(window);
            }
        }
        if pressed {
            self.down(Part::Bar, MOUSE, pos, at, now, config);
        } else {
            self.up(Part::Bar, MOUSE, at, now, config);
        }
    }

    /// The other button of the mouse opens the menu of a window, or of a tray icon.
    pub fn second_button(&mut self, config: &Config) {
        let Some(pos) = self.mouse else { return };
        if let Some(Corner::Tray(index)) = self.corner_at(pos, config) {
            return self.ask_for_tray_menu(index, true, config);
        }
        let look = self.look(config);
        let on_hover = draw::hover_places(&look, self.hover_x.now)
            .card
            .contains(pos);
        let pieces = self.pieces(&look);
        let on_piece = || {
            let piece = &pieces[map::piece_at(&pieces, pos)?];
            Some(self.strip.windows[piece.window?].id)
        };
        let window = self.hover.filter(|_| on_hover).or_else(on_piece);
        if let Some(window) = window {
            self.ask_for_menu(window, true, config);
        }
    }

    /// The mouse is on the menu, at this height, or has left it.
    pub fn mouse_on_menu(&mut self, y: Option<f64>) {
        let act = self.popup.as_mut().and_then(|popup| popup.sheet.point(y));
        self.sheet_act(act);
    }

    pub fn wheel_on_menu(&mut self, way: f64) {
        let act = self.popup.as_mut().and_then(|popup| popup.sheet.wheel(way));
        self.sheet_act(act);
    }

    pub fn wheel(&mut self, steps: f64, now: Duration) {
        if !self.bar.capabilities().strip_physics {
            return;
        }
        if steps != 0.0 && now >= self.wheel {
            self.wheel = now + WHEEL;
            let page = self.strip.focus as f64 + steps.signum();
            let page = page.clamp(0.0, self.strip.pages as f64);
            self.bar.go_to_page(page as u32);
        }
    }

    // ---- Time ----

    /// When to call `wait` if nothing else happens.
    pub fn deadline(&self, config: &Config) -> Option<Duration> {
        [
            self.touch.deadline(self.open, self.touch_options(config)),
            self.recenter,
            self.hover_change(config).map(|(time, _)| time),
            self.held_tray(config).map(|(time, _)| time),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// The preview that the mouse asks for, and when it is time for that.
    fn hover_change(&self, config: &Config) -> Option<(Duration, Option<u32>)> {
        let look = self.look(config);
        let may = self.bar.capabilities().live_previews
            && look.desktop
            && !self.open
            && !self.touch.is_down()
            && self.opened.now == 0.0;
        let may = may && self.popup.is_none();
        let wanted = self.pointed.filter(|_| may);
        if wanted == self.hover || (wanted.is_none() && may && self.is_on_hover(&look)) {
            return None;
        }
        let delay = match (self.hover, wanted) {
            (None, _) => HOVER_DELAY,
            (_, Some(_)) => HOVER_SWITCH,
            _ if !may => Duration::ZERO,
            _ => HOVER_REST,
        };
        Some((self.pointed_since + delay, wanted))
    }

    /// The tray icon with a finger on it, and when that opens its menu.
    fn held_tray(&self, config: &Config) -> Option<(Duration, usize)> {
        match self.on_corner? {
            (id, Corner::Tray(index), since) if id != MOUSE && self.is_tap(id, config) => {
                Some((since + TRAY_HOLD, index))
            }
            _ => None,
        }
    }

    pub fn wait(&mut self, now: Duration, config: &Config) {
        if let Some((_, index)) = self.held_tray(config).filter(|(time, _)| now >= *time) {
            // Nothing else comes of this finger.
            self.on_corner = None;
            self.touched(config, |touch, scene| touch.cancel(scene));
            self.ask_for_tray_menu(index, false, config);
        }
        self.touched(config, |touch, scene| touch.wait(now, scene));
        if self.recenter.is_some_and(|time| now >= time) && !self.touch.is_down() {
            self.recenter = None;
            self.shift.to = 0.0;
            self.needs_draw = true;
        }
        if let Some((time, wanted)) = self.hover_change(config) {
            if now >= time {
                let is_new = self.hover.is_none();
                self.hover = wanted;
                self.needs_draw = true;
                if let Some(x) = self.hover_target(config) {
                    self.hover_x.to = x;
                    if is_new {
                        self.hover_x.jump(x);
                    }
                }
            }
        }
    }

    /// The middle of the piece that has a preview.
    fn hover_target(&self, config: &Config) -> Option<f64> {
        let pieces = self.pieces(&self.look(config));
        let is_it = |piece: &&Piece| {
            piece
                .window
                .is_some_and(|w| Some(self.strip.windows[w].id) == self.hover)
        };
        let place = pieces.iter().find(is_it)?.place;
        Some(place.x + place.w / 2.0)
    }

    pub fn is_moving(&self) -> bool {
        let springs = [
            &self.grown,
            &self.opened,
            &self.shift,
            &self.hover_x,
            &self.units,
        ];
        springs.iter().any(|spring| spring.is_moving())
    }

    /// Whether the labels have nothing more to do for this bar for now.
    pub fn is_quiet(&self) -> bool {
        let has_card = self.hover.is_some() || self.popup.is_some();
        !self.is_moving() && !self.open && !self.needs_draw && !has_card
    }

    fn tick(&mut self, now: Duration) {
        let passed = now.saturating_sub(self.ticked);
        self.ticked = now;
        self.grown.tick(passed, 1.0, 0.002);
        self.opened.tick(passed, 1.0, 0.002);
        self.hover_x.tick(passed, 1.0, 0.4);
        self.units.tick(passed, 1.0, 0.004);
        let pace = if self.shift.to == 0.0 && !self.open {
            RECENTER_PACE
        } else {
            1.0
        };
        self.shift.tick(passed, pace, 0.4);
    }

    // ---- Drawing ----

    /// The height that the surface needs.
    fn wanted_height(&self) -> f64 {
        let is_open = self.opened.now > 0.0 || self.opened.to > 0.0;
        if is_open || self.hover.is_some() {
            TALL
        } else if self.grown.now > 0.0 || self.grown.to > 0.0 {
            GROWN
        } else {
            RESERVED
        }
    }

    /// Draw if something changed and the compositor is ready for it.
    pub fn draw(
        &mut self,
        now: Duration,
        config: &Config,
        labels: &mut Labels,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        if let Some(popup) = &mut self.popup {
            popup.draw(labels, self.scale, globals, qh)?;
        }
        if let Some(cover) = &mut self.cover {
            cover.draw(globals, qh)?;
        }
        let Some(width) = self.width else {
            return Ok(());
        };
        if self.frame_pending || !(self.needs_draw || self.is_moving()) {
            return Ok(());
        }
        let _span = tap_profile::span("bar");
        let was_moving = self.is_moving();
        if !was_moving {
            // Time that passed while nothing moved does not count.
            self.ticked = now;
        }
        self.tick(now);
        if self.needs.is_none() {
            self.needs = Some(labels.needs(&self.strip, self.scale));
            let width = |now| labels.clock_width(now, self.scale);
            self.clock_width = self.now.as_ref().map_or(0.0, width);
            let look = Look {
                units: self.units.to,
                ..self.look(config)
            };
            let width = |text: &str| labels.pill_width(text, self.scale);
            self.pills = if self.bar.capabilities().shortcuts {
                pills::pills(config, &self.shortcuts, &look, width)
            } else {
                Vec::new()
            };
        }
        let height = self.wanted_height();
        if self.height != height || self.canvas.is_none() {
            // It is at the bottom of the screen, so the mouse is elsewhere on it now.
            let by = height - self.height;
            if let Some(pos) = &mut self.mouse {
                pos.1 += by;
            }
            self.touch.moved_down(by);
            self.height = height;
            self.canvas = Some(Canvas::new(width, height, self.scale));
        }
        let Some(size) = self.canvas.as_ref().map(|canvas| canvas.size()) else {
            return Ok(());
        };
        let Some(index) = self.buffers.free(size, self.id, &globals.shm, qh)? else {
            // Try again when the compositor returns one.
            self.needs_draw = true;
            return Ok(());
        };
        self.needs_draw = false;

        let look = self.look(config);
        let pieces = self.pieces(&look);
        let places = draw::hover_places(&look, self.hover_x.now);
        let hover = self.hover.map(|window| Hover {
            window,
            x: self.hover_x.now,
            on_close: self.mouse.is_some_and(|pos| places.close.contains(pos)),
        });
        let pointed = self.mouse.and_then(|pos| map::piece_at(&pieces, pos));
        let pointed = pointed.filter(|_| look.desktop && !self.open);
        let pressed = self.on_corner.filter(|(id, ..)| self.is_tap(*id, config));
        let scene = draw::Scene {
            strip: &self.strip,
            needs: self.needs.as_deref().unwrap_or_default(),
            pieces: &pieces,
            look,
            pointed,
            hover,
            now: self.now.as_ref(),
            pills: &self.pills,
            tray: &self.tray,
            pressed: pressed.map(|(_, corner, _)| corner),
        };
        let Some(canvas) = &mut self.canvas else {
            return Ok(());
        };
        canvas.describe(|canvas| canvas.bar(labels, &scene));
        let changed = canvas.paint();
        let buffer = self.buffers.write(index, canvas, &changed)?;
        let glass = canvas.glass();
        self.background.show(&self.surface, glass, globals, qh);

        self.send_previews(
            &pieces,
            &look,
            hover.map(|hover| (hover.window, places.picture)),
        );
        self.send_region(&look, hover.map(|_| places.card), globals, qh);
        self.layer.set_size(0, height as u32);
        self.surface.set_buffer_scale(self.scale as i32);
        self.surface.attach(Some(&buffer), 0, 0);
        damage(&self.surface, size.0, &changed);
        self.surface.frame(qh, (self.id, Part::Bar));
        self.surface.commit();
        self.frame_pending = true;
        if self.open && self.cover.is_none() {
            self.cover = Some(self.new_cover(globals, qh));
        }
        Ok(())
    }

    /// Have the compositor put the pictures of windows in the holes.
    fn send_previews(&mut self, pieces: &[Piece], look: &Look, hover: Option<(u32, Rect)>) {
        if !self.bar.capabilities().live_previews {
            return;
        }
        let on_pieces = pieces.iter().filter_map(|piece| {
            let picture = draw::picture(piece, look)?;
            Some((self.strip.windows[piece.window?].id, picture))
        });
        let previews: Vec<_> = on_pieces.chain(hover).collect();
        if previews == self.previews {
            return;
        }
        self.bar.set_previews(&previews);
        self.previews = previews;
    }

    /// Only take touches and clicks where the bar is.
    fn send_region(
        &mut self,
        look: &Look,
        hover: Option<Rect>,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) {
        let edge = Rect {
            x: 0.0,
            y: look.height - RESERVED,
            w: look.width,
            h: RESERVED,
        };
        let map = map::frame(look);
        let all = Rect {
            y: 0.0,
            h: look.height,
            ..edge
        };
        let region: Vec<Rect> = if self.open {
            vec![all]
        } else {
            // Down to the bar, so that the mouse finds the way.
            let hover = hover.map(|card| Rect {
                h: look.height - card.y,
                ..card
            });
            [edge, map].into_iter().chain(hover).collect()
        };
        if region == self.region {
            return;
        }
        let new = globals.compositor.create_region(qh, ());
        for Rect { x, y, w, h } in &region {
            new.add(*x as i32, *y as i32, w.ceil() as i32, h.ceil() as i32);
        }
        self.surface.set_input_region(Some(&new));
        new.destroy();
        self.region = region;
    }

    fn new_cover(&self, globals: &Globals, qh: &QueueHandle<State>) -> Cover {
        // Above the bar, which has the rest of that height.
        let below = (TALL - RESERVED) as i32;
        let about = (Layer::Top, "tap-shell-cover", Part::Cover);
        Cover::new(about, (&self.output, self.id), (0, below), globals, qh)
    }

    fn uncover(&mut self) {
        if let Some(cover) = self.cover.take() {
            cover.destroy();
        }
    }
}
