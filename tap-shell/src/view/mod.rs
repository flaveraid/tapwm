//! The bar of one screen: puts together the map, the fingers and the drawing.

use std::{collections::HashMap, time::Duration};

use tapdraw::{tiny_skia::Pixmap, WindowIcon};
use wayland_client::{
    protocol::{wl_buffer::WlBuffer, wl_output::WlOutput, wl_surface::WlSurface},
    Proxy, QueueHandle,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor as Edge, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use crate::{
    backend::{Command as Request, ShowKeys, SurfaceRole},
    buffers::Buffers,
    card::{Cover, SurfaceGpu},
    clock::Now,
    config::{Config, Mode},
    draw::Canvas,
    finder,
    map::{self, Corner, Look, Piece, Rect, Strip, Window, RESERVED},
    motion::Spring,
    pills::{Pill, Shortcut},
    popup::{Anchor, Popup},
    preview::{self, Preview},
    sheet,
    touch::{Act, Drag, Options, Scene, Touch},
    wayland::{Globals, State, TapwmBar},
};

mod input;
mod paint;

/// The bar goes back to the middle after this, and slower than other movements.
const RECENTER: Duration = Duration::from_millis(1200);
const RECENTER_PACE: f64 = 0.5;
/// Space between a piece and its menu.
const MENU_GAP: f64 = 8.0;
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
}

/// What the bar needs from the rest.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// The menu of a window, to show at this place.
    Menu(u32, Anchor),
    /// Open the control panel.
    Panel,
    /// Search among windows and apps.
    Search,
}

pub struct View {
    /// What the registry calls the screen.
    pub id: u32,
    pub output: WlOutput,
    pub scale: u32,
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    bar: TapwmBar,
    cover: Option<Cover>,

    /// Not known until the compositor says so.
    width: Option<f64>,
    height: f64,
    sent_size: Option<u32>,
    sent_scale: Option<u32>,
    pub strip: Strip,
    /// Windows that belong to the next list.
    incoming: Vec<Window>,
    /// What apps sent for their windows, by the number of the window.
    icons: HashMap<u32, WindowIcon>,
    /// What `Labels::needs` said about the strip.
    needs: Option<Vec<f64>>,
    /// Those with a name, and those that belong to the next list.
    shortcuts: Vec<Shortcut>,
    incoming_shortcuts: Vec<Shortcut>,
    pills: Vec<Pill>,

    touch: Touch,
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
    preview: Preview,
    /// How many pieces there is room for.
    units: Spring,
    wheel: Duration,

    now: Option<Now>,
    clock_width: f64,
    /// A finger on what is in a corner.
    on_corner: Option<(i32, Corner)>,

    popup: Option<Popup>,
    pub asks: Vec<Ask>,

    canvas: Option<Canvas>,
    buffers: Buffers,
    gpu: SurfaceGpu,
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
        make_bar: impl FnOnce(&WlSurface) -> TapwmBar,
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
            width: None,
            height: RESERVED,
            sent_size: Some(RESERVED as u32),
            sent_scale: None,
            strip: Strip::default(),
            incoming: Vec::new(),
            icons: HashMap::new(),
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
            preview: Preview::default(),
            units: Spring::default(),
            wheel: Duration::ZERO,
            now: None,
            clock_width: 0.0,
            on_corner: None,
            popup: None,
            asks: Vec::new(),
            canvas: None,
            buffers: Buffers::default(),
            gpu: SurfaceGpu::default(),
            previews: Vec::new(),
            region: Vec::new(),
            needs_draw: true,
            frame_pending: false,
            ticked: Duration::ZERO,
        }
    }

    pub fn destroy(mut self) {
        self.uncover();
        self.bar.destroy();
        self.layer.destroy();
        self.surface.destroy();
        self.close_popup();
        self.buffers.destroy();
        self.gpu.destroy();
        if self.output.version() >= 3 {
            self.output.release();
        }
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
        self.bar.set_surface_role(surface, SurfaceRole::EmptyPage);
    }

    pub fn mark_self_animated(&self, surface: &WlSurface) {
        self.bar
            .set_surface_role(surface, SurfaceRole::SelfAnimated);
    }

    /// Names or icons may be different now.
    pub fn restyle(&mut self) {
        self.needs = None;
        self.needs_draw = true;
    }

    pub fn redraw(&mut self) {
        self.needs_draw = true;
    }

    pub fn set_scale(&mut self, scale: u32) {
        self.scale = scale;
        self.canvas = None;
        self.restyle();
    }

    // ---- What tapwm says ----

    pub fn configured(&mut self, part: Part, serial: u32, width: u32, height: u32) {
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

    /// A window has another icon, or none if the name is empty and no picture follows.
    pub fn icon_named(&mut self, window: u32, name: &str) {
        self.icons.remove(&window);
        self.icons
            .extend(WindowIcon::new(name, None).map(|icon| (window, icon)));
    }

    /// The picture for it.
    pub fn icon_pictured(&mut self, window: u32, picture: Pixmap) {
        let known = self.icons.remove(&window);
        let name = known.as_ref().map_or("", WindowIcon::name);
        self.icons
            .extend(WindowIcon::new(name, Some(picture)).map(|icon| (window, icon)));
    }

    /// All windows are listed, so this is the strip now.
    pub fn strip_changed(&mut self, strip: Strip) {
        let mut windows = std::mem::take(&mut self.incoming);
        self.icons
            .retain(|id, _| windows.iter().any(|window| window.id == *id));
        for window in &mut windows {
            window.icon = self.icons.get(&window.id).cloned();
        }
        self.strip = Strip {
            windows,
            position: self.strip.position,
            ..strip
        };
        self.units.to = map::units(&self.strip);
        if self.units.now == 0.0 {
            self.units.jump(self.units.to);
        }
        let is_there = |id: &u32| self.strip.windows.iter().any(|w| w.id == *id);
        self.preview.keep(is_there);
        let is_gone = |popup: &Popup| !is_there(&popup.window);
        if self.popup.as_ref().is_some_and(is_gone) {
            self.close_popup();
        }
        self.restyle();
    }

    pub fn shortcut_listed(&mut self, shortcut: Shortcut) {
        self.incoming_shortcuts.push(shortcut);
    }

    /// The same for shortcuts.
    pub fn shortcuts_changed(&mut self) {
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
        self.gpu.released(buffer);
        if let Some(cover) = &mut self.cover {
            cover.buffers.released(buffer);
        }
        if let Some(popup) = &mut self.popup {
            popup.buffer_released(buffer);
        }
    }

    /// Say which windows want to be looked at.
    pub fn mark_windows(&mut self, marks: impl Fn(&Window) -> bool) {
        for window in &mut self.strip.windows {
            let attention = marks(window);
            if window.attention != attention {
                window.attention = attention;
                self.needs_draw = true;
            }
        }
    }

    // ---- The menu of a window ----

    /// Where the menu of a window goes: above its piece, or above the name on its preview.
    fn anchor(&self, window: u32, config: &Config) -> Option<Anchor> {
        let look = self.look(config);
        let place = self.place_of(window, &look)?;
        let bottom = if self.open {
            place.y + place.h - map::FOOT
        } else {
            place.y - MENU_GAP
        };
        Some(Anchor {
            x: self.mouse.map_or(place.right(), |(x, _)| x),
            bottom: look.height - RESERVED - bottom,
        })
    }

    fn ask_for_menu(&mut self, window: u32, config: &Config) {
        self.close_popup();
        self.preview.hide();
        self.needs_draw = true;
        let anchor = self.anchor(window, config);
        let ask = anchor.map(|anchor| Ask::Menu(window, anchor));
        self.asks.extend(ask);
    }

    pub fn open_popup(
        &mut self,
        window: u32,
        anchor: Anchor,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) {
        self.close_popup();
        if self.strip.windows.iter().any(|it| it.id == window) {
            let screen = ((&self.output, self.id), self.screen().0);
            self.popup = Some(Popup::new(window, anchor, screen, globals, qh));
        }
    }

    pub fn close_popup(&mut self) {
        if let Some(popup) = self.popup.take() {
            popup.destroy();
        }
    }

    fn sheet_act(&mut self, act: Option<sheet::Act>) {
        let (Some(act), Some(popup)) = (act, &mut self.popup) else {
            return;
        };
        match act {
            sheet::Act::Redraw => popup.card.needs_draw = true,
            sheet::Act::CloseWindow => {
                self.bar.close_window(popup.window);
                // The previews are not needed any more either.
                self.close_popup();
                if self.open {
                    self.close();
                }
            }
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
        let place = self.place_of(window, &self.look(config))?;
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

    /// Show the on-screen keyboard, or hide it.
    pub fn show_keys(&self, show: bool) {
        self.bar.run(if show {
            Request::Type
        } else {
            Request::StopTyping
        });
    }

    /// The windows follow a finger that is not on them.
    pub fn drag_strip(&self, act: &finder::Act) {
        match act {
            finder::Act::Grab => self.bar.grab(),
            finder::Act::Drag(distance) => self.bar.drag(*distance),
            finder::Act::Fling(speed) => self.bar.fling(*speed),
            _ => {}
        }
    }

    /// The empty page after the last one is where the strip goes, or is.
    pub fn is_on_new(&self) -> bool {
        self.strip.focus >= self.strip.pages
    }

    /// Whether something of the empty page shows, or `None` if it is so far away that it does not
    /// have to be ready.
    pub fn empty_page(&self) -> Option<bool> {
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
        self.bar.set_show_keys(when);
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
    pub fn set_now(&mut self, now: Option<&Now>) {
        if self.now.as_ref() != now {
            self.now = now.cloned();
            self.restyle();
        }
    }

    fn look(&self, config: &Config) -> Look {
        let is_desktop = self.is_desktop(config);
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
            keys: config.keyboard_button && self.strip.show_keys.is_some(),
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

    /// Where the piece of a window is.
    fn place_of(&self, window: u32, look: &Look) -> Option<Rect> {
        let id = |piece: &Piece| Some(self.strip.windows[piece.window?].id);
        let mut pieces = self.pieces(look).into_iter();
        let piece = pieces.find(|piece| id(piece) == Some(window))?;
        Some(piece.place)
    }

    /// Have fingers do something, with all that they need to know.
    fn touched(&mut self, config: &Config, what: impl FnOnce(&mut Touch, &Scene) -> Vec<Act>) {
        let look = self.look(config);
        let pieces = self.pieces(&look);
        let options = Options {
            start_anywhere: config.start_anywhere,
            short_slides: config.short_slides,
        };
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
        match act {
            Act::Slide(position) => self.bar.slide(position),
            Act::Page(page) => self.bar.go_to_page(page as u32),
            Act::Window(window) => self.bar.go_to_window(window),
            Act::Grow(come) => {
                self.grown.to = 1.0;
                self.come(come, look, false);
                if !look.desktop {
                    self.set_room(map::ROOM_GROWN);
                }
            }
            Act::Shrink => {
                self.grown.to = 0.0;
                self.set_room(0);
                self.recenter = Some(self.ticked + RECENTER);
            }
            Act::Open(come) => {
                self.open = true;
                self.opened.to = 1.0;
                self.preview.hide();
                self.come(come, look, true);
                self.set_room(map::ROOM_OPEN);
            }
            Act::Close => self.close(),
            Act::New(page) => {
                self.bar.go_to_page(page as u32);
                if !config.search {
                    self.bar.run(Request::Launcher);
                }
            }
            Act::Search if config.search => self.asks.push(Ask::Search),
            Act::Search => self.bar.run(Request::Launcher),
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
        if self.room != room {
            self.room = room;
            self.bar.set_room(room);
        }
    }

    // ---- Time ----

    /// When to call `wait` if nothing else happens.
    pub fn deadline(&self, config: &Config) -> Option<Duration> {
        let look = self.look(config);
        [
            self.touch.deadline(self.open),
            self.recenter,
            self.preview.deadline(&self.preview_scene(&look)),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn preview_scene<'a>(&self, look: &'a Look) -> preview::Scene<'a> {
        preview::Scene {
            look,
            mouse: self.mouse,
            may_show: look.desktop
                && !self.open
                && !self.touch.is_down()
                && self.opened.now == 0.0
                && self.popup.is_none(),
        }
    }

    pub fn wait(&mut self, now: Duration, config: &Config) {
        self.touched(config, |touch, scene| touch.wait(now, scene));
        if self.recenter.is_some_and(|time| now >= time) && !self.touch.is_down() {
            self.recenter = None;
            self.shift.to = 0.0;
            self.needs_draw = true;
        }
        let look = self.look(config);
        if let Some(window) = self.preview.due(now, &self.preview_scene(&look)) {
            let place = window.and_then(|window| self.place_of(window, &look));
            let middle = place.map(|place| place.x + place.w / 2.0);
            self.preview.show(window, middle);
            self.needs_draw = true;
        }
    }

    pub fn is_moving(&self) -> bool {
        let springs = [&self.grown, &self.opened, &self.shift, &self.units];
        self.preview.is_moving() || springs.iter().any(|spring| spring.is_moving())
    }

    /// Whether the labels have nothing more to do for this bar for now.
    pub fn is_quiet(&self) -> bool {
        let has_card = self.preview.window().is_some() || self.popup.is_some();
        !self.is_moving() && !self.open && !self.needs_draw && !has_card
    }

    /// Free the memory that only a taller bar needs.
    pub fn rest(&mut self) {
        if let Some(canvas) = &mut self.canvas {
            canvas.trim();
        }
        self.buffers.keep_last();
        self.gpu.keep_last();
    }

    fn tick(&mut self, now: Duration) {
        let passed = now.saturating_sub(self.ticked);
        self.ticked = now;
        self.grown.tick(passed, 1.0, 0.002);
        self.opened.tick(passed, 1.0, 0.002);
        self.preview.tick(passed);
        self.units.tick(passed, 1.0, 0.004);
        let pace = if self.shift.to == 0.0 && !self.open {
            RECENTER_PACE
        } else {
            1.0
        };
        self.shift.tick(passed, pace, 0.4);
    }
}
