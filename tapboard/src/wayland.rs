//! The connection to the compositor: showing the keyboard, receiving touches
//! and sending keys.

use std::{
    error::Error,
    fs::File,
    io,
    os::{fd::AsFd, unix::fs::FileExt},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use rustix::{
    event::{poll, PollFd, PollFlags},
    fs::{memfd_create, MemfdFlags},
    io::Errno,
};
use tapdraw::{
    portal::watch_color_scheme,
    wayland::{poll_queue, ShmBuffers},
};
use wayland_client::{
    delegate_noop,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_callback::{self, WlCallback},
        wl_compositor::WlCompositor,
        wl_output::{self, WlOutput},
        wl_pointer::{self, WlPointer},
        wl_region::WlRegion,
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_subcompositor::WlSubcompositor,
        wl_subsurface::WlSubsurface,
        wl_surface::{self, WlSurface},
        wl_touch::{self, WlTouch},
    },
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use crate::{
    board::{Board, Output},
    config::{Colors, Config, Theme, Watch},
    draw::{scale_pixels, Canvas, MenuPainter},
    layout::{Layouts, Part},
    menu::Menu,
};

/// How long to wait before the first drawing to hear whether the desktop is light. After
/// that the keyboard shows in dark colors until the answer comes.
const THEME_WAIT: Duration = Duration::from_millis(100);
/// Programs often write a file in several steps.
const SETTLE: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Touch {
    Finger(i32),
    Mouse,
}

#[derive(Clone, Copy)]
enum BufferOwner {
    Main,
    Menu,
}

/// The menu of a held key. It is a surface of its own, because it can reach above the keyboard.
struct MenuSurface {
    surface: WlSurface,
    subsurface: WlSubsurface,
    viewport: Option<WpViewport>,
    painter: MenuPainter,
    /// As it is on the screen.
    shown: Option<Menu>,
    /// Reusable SHM buffers for the menu surface.
    buffers: ShmBuffers,
}

impl MenuSurface {
    fn destroy(self) {
        if let Some(viewport) = self.viewport {
            viewport.destroy();
        }
        self.subsurface.destroy();
        self.surface.destroy();
        self.buffers.destroy();
    }
}

#[derive(PartialEq, Eq)]
struct Regions {
    cards: Vec<(i32, i32, i32)>,
    corner: i32,
}

struct State {
    compositor: WlCompositor,
    subcompositor: WlSubcompositor,
    viewporter: Option<WpViewporter>,
    viewport: Option<WpViewport>,
    fractional_scale: Option<WpFractionalScaleV1>,
    shm: WlShm,
    seat: WlSeat,
    surface: WlSurface,
    keyboard: ZwpVirtualKeyboardV1,
    touch: Option<WlTouch>,
    pointer: Option<WlPointer>,
    /// Where the mouse is, while it is over the keyboard.
    pointer_at: (f64, f64),
    outputs: Vec<(WlOutput, u32)>,
    /// The screen the keyboard is on.
    shown_on: Option<WlOutput>,
    /// Preferred fractional scale in 1/120ths from `wp_fractional_scale_v1`.
    scale_120: Option<u32>,
    last_dest: Option<(u32, u32)>,
    last_buffer_scale: Option<u32>,
    last_regions: Option<Regions>,

    board: Board<Touch>,
    /// Fingers on keys that offer more, and when they were there for long enough.
    holds: Vec<(Touch, Instant)>,
    hold_delay: Duration,
    menu: Option<MenuSurface>,
    canvas: Canvas,
    height: u32,
    split_over_windows: bool,
    /// Where to remember whether it is split.
    settings_file: Option<PathBuf>,
    layer: ZwlrLayerSurfaceV1,
    connection: Connection,
    theme: Theme,
    dark: Colors,
    light: Colors,
    is_light: bool,
    /// What the desktop says, once it was asked.
    desktop_is_light: Option<bool>,
    buffers: ShmBuffers,
    /// Logical size. Not known until the compositor says so.
    size: Option<(u32, u32)>,
    needs_draw: bool,
    frame_pending: bool,
    started: Instant,
    done: bool,
}

/// Show the keyboard until it is hidden or the compositor goes away. Changes in the
/// files of `watch` apply at once.
pub fn run(
    connection: &Connection,
    config: Config,
    watch: Option<Watch>,
) -> Result<(), Box<dyn Error>> {
    let (globals, mut queue) = registry_queue_init::<State>(connection)?;
    let qh = queue.handle();
    let missing =
        |what: &'static str| move |err| format!("this compositor does not offer {what} ({err})");
    let compositor: WlCompositor = globals.bind(&qh, 4..=4, ()).map_err(missing("surfaces"))?;
    let subcompositor: WlSubcompositor = globals
        .bind(&qh, 1..=1, ())
        .map_err(missing("surfaces on others"))?;
    let viewporter: Option<WpViewporter> = globals.bind(&qh, 1..=1, ()).ok();
    let fractional_scale_manager: Option<WpFractionalScaleManagerV1> =
        globals.bind(&qh, 1..=1, ()).ok();
    let shm: WlShm = globals
        .bind(&qh, 1..=1, ())
        .map_err(missing("shared memory"))?;
    let seat: WlSeat = globals.bind(&qh, 5..=5, ()).map_err(missing("a seat"))?;
    let layer_shell: ZwlrLayerShellV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(missing("the layer-shell protocol"))?;
    let keyboards: ZwpVirtualKeyboardManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(missing("the virtual-keyboard protocol"))?;
    let outputs = globals.contents().with_list(|list| {
        list.iter()
            .filter(|global| global.interface == WlOutput::interface().name)
            .map(|global| {
                let version = global.version.min(4);
                (globals.registry().bind(global.name, version, &qh, ()), 1)
            })
            .collect()
    });

    let keyboard = keyboards.create_virtual_keyboard(&seat, &qh, ());
    use_keymap(&keyboard, &config.layouts[config.layout_in_use])?;

    let surface = compositor.create_surface(&qh, ());
    let viewport = viewporter
        .as_ref()
        .map(|viewporter| viewporter.get_viewport(&surface, &qh, ()));
    // Only request fractional scales when a viewport is available to scale buffers cleanly.
    let fractional_scale = fractional_scale_manager
        .as_ref()
        .filter(|_| viewport.is_some())
        .map(|manager| manager.get_fractional_scale(&surface, &qh, ()));
    let layer = layer_shell.get_layer_surface(
        &surface,
        None,
        Layer::Overlay,
        "on-screen-keyboard".into(),
        &qh,
        (),
    );
    layer.set_anchor(Anchor::Bottom | Anchor::Left | Anchor::Right);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);

    let light = match config.theme {
        Theme::Auto => follow_desktop(connection, &qh),
        theme => theme == Theme::Light,
    };
    let colors = if light {
        &config.light_colors
    } else {
        &config.colors
    };

    let settings_file = watch.as_ref().map(|watch| watch.settings_file().to_owned());
    if let Some(watch) = watch {
        follow_files(watch, connection, &qh);
    }

    let mut board = Board::new(config.layouts, config.layout_in_use, config.split);
    board.set_extras(config.hold_keys, config.slide_on_space);
    let mut state = State {
        compositor,
        subcompositor,
        viewporter,
        viewport,
        fractional_scale,
        shm,
        seat,
        surface,
        keyboard,
        touch: None,
        pointer: None,
        pointer_at: (0.0, 0.0),
        outputs,
        shown_on: None,
        scale_120: None,
        last_dest: None,
        last_buffer_scale: None,
        last_regions: None,
        board,
        holds: Vec::new(),
        hold_delay: config.hold_delay,
        menu: None,
        canvas: Canvas::new(colors.clone(), config.width, config.split_width),
        height: config.height,
        split_over_windows: config.split_over_windows,
        settings_file,
        layer: layer.clone(),
        connection: connection.clone(),
        theme: config.theme,
        dark: config.colors,
        light: config.light_colors,
        is_light: light,
        desktop_is_light: (config.theme == Theme::Auto).then_some(light),
        buffers: ShmBuffers::default(),
        size: None,
        needs_draw: true,
        frame_pending: false,
        started: Instant::now(),
        done: false,
    };
    state.update_size();
    while !state.done {
        let next = state.holds.iter().map(|(_, until)| *until).min();
        dispatch(&mut queue, &mut state, next)?;
        state.open_menus();
        state.draw(&qh)?;
        state.draw_menu(&qh)?;
        if state.board.wants_to_hide() {
            state.done = true;
        }
    }
    // Leave no key pressed.
    let released = state.board.cancel();
    state.send(&released);
    state.draw_menu(&qh)?;
    if let Some(menu) = state.menu.take() {
        menu.destroy();
    }
    state.buffers.destroy();
    if let Some(fractional_scale) = state.fractional_scale.take() {
        fractional_scale.destroy();
    }
    if let Some(viewport) = state.viewport.take() {
        viewport.destroy();
    }
    if let Some(manager) = fractional_scale_manager {
        manager.destroy();
    }
    if let Some(viewporter) = state.viewporter.take() {
        viewporter.destroy();
    }
    // Only the compositor knows when windows have filled the space, so covering it until then is
    // up to that. Waiting here would be a guess, and would hold up the next start.
    layer.destroy();
    state.surface.destroy();
    state.keyboard.destroy();
    queue.roundtrip(&mut state)?;
    Ok(())
}

/// Wait for something to happen, but not longer than `until`.
fn dispatch(
    queue: &mut EventQueue<State>,
    state: &mut State,
    until: Option<Instant>,
) -> Result<(), Box<dyn Error>> {
    if queue.dispatch_pending(state)? > 0 {
        return Ok(());
    }
    let timeout = until.map(|until| until.saturating_duration_since(Instant::now()));
    if poll_queue(queue, [], timeout, || {})? {
        queue.dispatch_pending(state)?;
    }
    Ok(())
}

/// How much of the screen windows have to leave free.
fn reserved(height: u32, over_windows: bool) -> i32 {
    if over_windows {
        0
    } else {
        height as i32
    }
}

/// Says that the desktop became light, or dark if it is false.
struct Light(bool);

/// Whether the desktop is light. Later changes arrive as events.
fn follow_desktop(connection: &Connection, qh: &QueueHandle<State>) -> bool {
    let (sender, first) = mpsc::channel();
    let (connection, qh) = (connection.clone(), qh.clone());
    thread::spawn(move || {
        // An error means that there is no portal, and so nothing to follow.
        let _ = watch_color_scheme(|light| {
            // Nobody listens to this any more once the keyboard shows.
            let _ = sender.send(light);
            // The reply to this wakes up the main thread.
            connection.display().sync(&qh, Light(light));
            connection.flush().is_ok()
        });
    });
    first.recv_timeout(THEME_WAIT).unwrap_or(false)
}

/// Tell the compositor what the keys mean in this language.
fn use_keymap(keyboard: &ZwpVirtualKeyboardV1, language: &Layouts) -> io::Result<()> {
    let file = File::from(memfd_create("tapboard-keymap", MemfdFlags::CLOEXEC)?);
    let text = [language.characters.keymap().as_bytes(), &[0]].concat();
    file.write_all_at(&text, 0)?;
    let format = wayland_client::protocol::wl_keyboard::KeymapFormat::XkbV1;
    keyboard.keymap(format.into(), file.as_fd(), text.len() as u32);
    Ok(())
}

/// The settings after a change. The layouts in them, and what held keys offer, wait for the next
/// start.
struct NewSettings {
    /// Only if this is what changed, as the command line can have another one.
    height: Option<u32>,
    /// The same, as the file may not have what the key did.
    split: Option<bool>,
    /// The same, with the one to show.
    layouts: Option<(Vec<Layouts>, usize)>,
    split_width: u32,
    split_over_windows: bool,
    width: u32,
    hold_keys: bool,
    hold_delay: Duration,
    slide_on_space: bool,
    theme: Theme,
    colors: [Colors; 2],
}

/// Have changes to the settings arrive as events.
fn follow_files(mut watch: Watch, connection: &Connection, qh: &QueueHandle<State>) {
    let files = match tapdraw::Watch::new(watch.paths().to_vec()) {
        Ok(files) => files,
        Err(err) => {
            eprintln!("tapboard: cannot follow changes to the settings: {err}");
            return;
        }
    };
    let (connection, qh) = (connection.clone(), qh.clone());
    let mut last = watch.now();
    thread::spawn(move || loop {
        // Before waiting, for what changed since the start.
        let Some((config, problems)) = watch.poll() else {
            if let Err(err) = wait_for(&files) {
                eprintln!("tapboard: cannot follow changes to the settings: {err}");
                break;
            }
            continue;
        };
        for problem in problems {
            eprintln!("tapboard: {problem}");
        }
        let before = std::mem::replace(&mut last, config.clone());
        let settings = NewSettings {
            height: (config.height != before.height).then_some(config.height),
            split: (config.split != before.split).then_some(config.split),
            layouts: (config.layouts != before.layouts)
                .then_some((config.layouts, config.layout_in_use)),
            split_width: config.split_width,
            split_over_windows: config.split_over_windows,
            width: config.width,
            hold_keys: config.hold_keys,
            hold_delay: config.hold_delay,
            slide_on_space: config.slide_on_space,
            theme: config.theme,
            colors: [config.colors, config.light_colors],
        };
        connection.display().sync(&qh, settings);
        if connection.flush().is_err() {
            break;
        }
    });
}

/// Wait until something happens to the files.
fn wait_for(files: &tapdraw::Watch) -> io::Result<()> {
    let mut waiting = [PollFd::new(files, PollFlags::IN)];
    match poll(&mut waiting, None) {
        Ok(_) => {}
        Err(Errno::INTR) => return Ok(()),
        Err(err) => return Err(err.into()),
    }
    thread::sleep(SETTLE);
    files.read()
}

impl State {
    fn set_theme(&mut self, theme: Theme, qh: &QueueHandle<Self>) {
        self.theme = theme;
        self.is_light = match theme {
            Theme::Auto => {
                let ask = || follow_desktop(&self.connection, qh);
                *self.desktop_is_light.get_or_insert_with(ask)
            }
            theme => theme == Theme::Light,
        };
    }

    /// Have the size on the screen follow the settings and whether it is split.
    fn update_size(&mut self) {
        let height = self.height;
        // The compositor answers if this makes it another size.
        self.layer.set_size(0, height);
        let over_windows = self.board.page().split && self.split_over_windows;
        self.layer
            .set_exclusive_zone(reserved(height, over_windows));
        self.surface.commit();
        self.needs_draw = true;
    }

    /// Write down what a key changed.
    fn remember<T>(&self, name: &str, value: T)
    where
        tapdraw::settings::Value: From<T>,
    {
        if let Some(path) = &self.settings_file {
            if let Err(err) = tapdraw::settings::set(path, name, value) {
                eprintln!("tapboard: {}: {err}", path.display());
            }
        }
    }

    fn use_colors(&mut self) {
        let colors = if self.is_light {
            &self.light
        } else {
            &self.dark
        };
        self.canvas.set_colors(colors.clone());
        self.needs_draw = true;
    }

    /// Pixels per logical pixel on the screen the keyboard is on. Until that is
    /// known, assume the sharpest one.
    fn integer_scale(&self) -> u32 {
        let shown = self.shown_on.as_ref();
        self.outputs
            .iter()
            .filter(|(output, _)| shown.is_none_or(|shown| shown == output))
            .map(|(_, scale)| *scale)
            .max()
            .unwrap_or(1)
    }

    fn scale_120(&self) -> u32 {
        if self.viewport.is_some() {
            if let Some(scale) = self.scale_120 {
                return scale;
            }
        }
        self.integer_scale() * 120
    }

    fn send(&mut self, keys: &[Output]) {
        for key in keys {
            match *key {
                Output::Keymap(_) => {
                    let language = self.board.language();
                    if let Err(err) = use_keymap(&self.keyboard, language) {
                        eprintln!("tapboard: could not change the language: {err}");
                    }
                }
                Output::Modifiers(mask) => self.keyboard.modifiers(mask, 0, 0, 0),
                Output::Key { code, pressed } => {
                    // Wayland timestamps are 32-bit milliseconds and may wrap.
                    let time = self.started.elapsed().as_millis() as u32;
                    self.keyboard.key(time, code, pressed.into());
                }
            }
        }
    }

    fn press(&mut self, by: Touch, at: (f64, f64)) {
        let Some((width, height)) = self.size else {
            return;
        };
        let size = self.canvas.key_space((width, height));
        if let Some(key) = self.board.layout().at(at, size) {
            let before = self.board.page();
            let keys = self.board.press(by, key, at.0);
            self.send(&keys);
            self.holds.retain(|(finger, _)| *finger != by);
            if self.board.can_hold(by) {
                self.holds.push((by, Instant::now() + self.hold_delay));
            }
            let now = self.board.page();
            if now.split != before.split {
                self.update_size();
                self.remember("split", now.split);
            }
            if now.language != before.language {
                self.remember("layout-in-use", self.board.language().id.as_str());
            }
            self.needs_draw = true;
        }
    }

    fn slide(&mut self, by: Touch, at: (f64, f64)) {
        let keys = self.board.slide(by, at);
        self.send(&keys);
        self.needs_draw |= !keys.is_empty();
    }

    /// See which fingers have been on their key for long enough.
    fn open_menus(&mut self) {
        let now = Instant::now();
        let is_due = |(_, until): &mut (Touch, Instant)| *until <= now;
        let due: Vec<_> = self.holds.extract_if(.., is_due).collect();
        if let Some(size) = self.size {
            let size = self.canvas.key_space(size);
            for (finger, _) in due {
                self.board.hold(finger, size);
            }
        }
    }

    fn release(&mut self, by: Touch) {
        self.holds.retain(|(finger, _)| *finger != by);
        let keys = self.board.release(by);
        self.send(&keys);
        self.needs_draw = true;
    }

    fn cancel(&mut self) {
        self.holds.clear();
        let keys = self.board.cancel();
        self.send(&keys);
        self.needs_draw = true;
    }

    /// Draw if something changed and the compositor is ready for it.
    fn draw(&mut self, qh: &QueueHandle<Self>) -> Result<(), Box<dyn Error>> {
        let Some(size) = self.size else { return Ok(()) };
        if !self.needs_draw || self.frame_pending {
            return Ok(());
        }
        let scale_120 = self.scale_120();
        let wanted = (
            scale_pixels(size.0, scale_120),
            scale_pixels(size.1, scale_120),
        );
        // Buffers of an old size are no use once they are free.
        let Some(index) = self.buffers.free(
            &self.shm,
            "tapboard",
            wl_shm::Format::Argb8888,
            wanted,
            qh,
            BufferOwner::Main,
        )?
        else {
            // Try again when the compositor returns one.
            return Ok(());
        };
        self.needs_draw = false;
        let damage = self
            .canvas
            .draw(&self.board, size, scale_120, self.started.elapsed());
        let mut rects = Vec::with_capacity(damage.len());
        for part in &damage {
            let x0 = part.x.clamp(0, wanted.0 as i32);
            let y0 = part.y.clamp(0, wanted.1 as i32);
            let x1 = part.x.saturating_add(part.width).clamp(0, wanted.0 as i32);
            let y1 = part.y.saturating_add(part.height).clamp(0, wanted.1 as i32);
            let (w, h) = (x1 - x0, y1 - y0);
            if w > 0 && h > 0 {
                rects.push((x0 as u32, y0 as u32, w as u32, h as u32));
                self.surface.damage_buffer(x0, y0, w, h);
            }
        }
        if !rects.is_empty() {
            let buffer = self
                .buffers
                .write_rects(index, self.canvas.pixels(), &rects)?;
            if let Some(viewport) = &self.viewport {
                if self.last_dest != Some(size) {
                    viewport.set_destination(size.0 as i32, size.1 as i32);
                    self.last_dest = Some(size);
                }
            } else {
                let integer_scale = self.integer_scale();
                if self.last_buffer_scale != Some(integer_scale) {
                    self.surface.set_buffer_scale(integer_scale as i32);
                    self.last_buffer_scale = Some(integer_scale);
                }
            }
            self.surface.attach(Some(&buffer), 0, 0);
            self.say_what_is_solid(size, qh);
        } else if !self.canvas.is_fading() {
            return Ok(());
        }
        self.surface.frame(qh, ());
        self.surface.commit();
        self.frame_pending = true;
        Ok(())
    }

    /// Have the menu of a held key on the screen, or not, as the board says.
    fn draw_menu(&mut self, qh: &QueueHandle<Self>) -> Result<(), Box<dyn Error>> {
        let Some(menu) = self.board.menu() else {
            if let Some(gone) = self.menu.take() {
                gone.destroy();
            }
            return Ok(());
        };
        if self
            .menu
            .as_ref()
            .is_some_and(|on| on.shown.as_ref() == Some(menu))
        {
            return Ok(());
        }
        let scale_120 = self.scale_120();
        let integer_scale = self.integer_scale();
        if self.menu.is_none() {
            let surface = self.compositor.create_surface(qh, ());
            let subsurface = self
                .subcompositor
                .get_subsurface(&surface, &self.surface, qh, ());
            let (x, y) = (menu.area.x.round() as i32, menu.area.y.round() as i32);
            subsurface.set_position(x, y);
            subsurface.set_desync();
            // The finger stays on its key, and others may type.
            let nothing = self.compositor.create_region(qh, ());
            surface.set_input_region(Some(&nothing));
            nothing.destroy();
            let viewport = self
                .viewporter
                .as_ref()
                .map(|viewporter| viewporter.get_viewport(&surface, qh, ()));
            if let Some(viewport) = &viewport {
                let logical_w = menu.area.width.round().max(1.0) as i32;
                let logical_h = menu.area.height.round().max(1.0) as i32;
                viewport.set_destination(logical_w, logical_h);
            } else {
                surface.set_buffer_scale(integer_scale as i32);
            }
            // This is what puts it in its place.
            self.surface.commit();
            self.menu = Some(MenuSurface {
                surface,
                subsurface,
                viewport,
                painter: self.canvas.menu_painter(menu, scale_120),
                shown: None,
                buffers: ShmBuffers::default(),
            });
        }
        let Some(on) = &mut self.menu else {
            return Ok(());
        };
        let picture = on.painter.draw(menu, self.canvas.colors());
        let (width, height) = picture.size();
        let Some(index) = on.buffers.free(
            &self.shm,
            "tapboard-menu",
            wl_shm::Format::Argb8888,
            (width, height),
            qh,
            BufferOwner::Menu,
        )?
        else {
            return Ok(());
        };
        let buffer = on
            .buffers
            .write_rects(index, picture.pixels(), &[(0, 0, width, height)])?;
        on.surface.attach(Some(&buffer), 0, 0);
        on.surface.damage_buffer(0, 0, width as i32, height as i32);
        on.surface.commit();
        on.shown = Some(menu.clone());
        Ok(())
    }

    /// Spare the compositor from drawing what is behind the keyboard, except at the inner top
    /// corners of split halves, and keep side margins inside the input region so hands resting
    /// beside keys do not touch windows behind.
    fn say_what_is_solid(&mut self, size: (u32, u32), qh: &QueueHandle<Self>) {
        let corner = self.canvas.corner().ceil().max(0.0) as i32;
        let parts = self.board.layout().parts();
        let key_space = self.canvas.key_space(size);
        let cards: Vec<_> = parts
            .iter()
            .map(|part| {
                let card = key_space.card(*part);
                (card.x as i32, card.width as i32, card.height as i32)
            })
            .collect();
        let regions = Regions { cards, corner };
        if self.last_regions.as_ref() == Some(&regions) {
            return;
        }
        let solid = self.compositor.create_region(qh, ());
        let touched = self.compositor.create_region(qh, ());
        for (part, &(x, width, height)) in parts.iter().zip(&regions.cards) {
            match part {
                Part::Whole => solid.add(x, 0, width, height),
                Part::Left => {
                    let c = corner.min(width).min(height);
                    if width > c {
                        solid.add(x, 0, width - c, height);
                    }
                    if height > c {
                        solid.add(x, c, width, height - c);
                    }
                }
                Part::Right => {
                    let c = corner.min(width).min(height);
                    if width > c {
                        solid.add(x + c, 0, width - c, height);
                    }
                    if height > c {
                        solid.add(x, c, width, height - c);
                    }
                }
            }
            touched.add(x, 0, width, height);
        }
        self.surface.set_opaque_region(Some(&solid));
        self.surface.set_input_region(Some(&touched));
        solid.destroy();
        touched.destroy();
        self.last_regions = Some(regions);
    }
}

impl Dispatch<WlTouch, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlTouch,
        event: wl_touch::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_touch::Event::Down { id, x, y, .. } => state.press(Touch::Finger(id), (x, y)),
            wl_touch::Event::Up { id, .. } => state.release(Touch::Finger(id)),
            wl_touch::Event::Cancel => state.cancel(),
            wl_touch::Event::Motion { id, x, y, .. } => state.slide(Touch::Finger(id), (x, y)),
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        /// From linux/input-event-codes.h.
        const LEFT_BUTTON: u32 = 0x110;
        match event {
            wl_pointer::Event::Enter {
                surface_x,
                surface_y,
                ..
            }
            | wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_at = (surface_x, surface_y);
                state.slide(Touch::Mouse, state.pointer_at);
            }
            wl_pointer::Event::Leave { .. } => state.release(Touch::Mouse),
            wl_pointer::Event::Button {
                button: LEFT_BUTTON,
                state: button,
                ..
            } => match button {
                WEnum::Value(wl_pointer::ButtonState::Pressed) => {
                    state.press(Touch::Mouse, state.pointer_at);
                }
                _ => state.release(Touch::Mouse),
            },
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(has),
        } = event
        else {
            return;
        };
        if !has.contains(wl_seat::Capability::Touch) {
            if let Some(touch) = state.touch.take() {
                touch.release();
                state.cancel();
            }
        } else if state.touch.is_none() {
            state.touch = Some(state.seat.get_touch(qh, ()));
        }
        if !has.contains(wl_seat::Capability::Pointer) {
            if let Some(pointer) = state.pointer.take() {
                pointer.release();
                state.release(Touch::Mouse);
            }
        } else if state.pointer.is_none() {
            state.pointer = Some(state.seat.get_pointer(qh, ()));
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for State {
    fn event(
        state: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer.ack_configure(serial);
                if state.size != Some((width, height)) {
                    state.size = Some((width.max(1), height.max(1)));
                    state.needs_draw = true;
                }
            }
            zwlr_layer_surface_v1::Event::Closed => state.done = true,
            _ => {}
        }
    }
}

impl Dispatch<WlSurface, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlSurface,
        event: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_surface::Event::Enter { output } = event {
            state.shown_on = Some(output);
            state.needs_draw = true;
        }
    }
}

impl Dispatch<WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Scale { factor } = event {
            for (known, scale) in &mut state.outputs {
                if known == output {
                    *scale = factor.max(1) as u32;
                    state.needs_draw = true;
                }
            }
        }
    }
}

impl Dispatch<WlBuffer, BufferOwner> for State {
    fn event(
        state: &mut Self,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        owner: &BufferOwner,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            match owner {
                BufferOwner::Main => state.buffers.released(buffer),
                BufferOwner::Menu => {
                    if let Some(menu) = &mut state.menu {
                        menu.buffers.released(buffer);
                    }
                }
            }
        }
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let scale = scale.max(1);
            if state.scale_120 != Some(scale) {
                state.scale_120 = Some(scale);
                state.needs_draw = true;
            }
        }
    }
}

impl Dispatch<WlCallback, Light> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        Light(light): &Light,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.desktop_is_light = Some(*light);
        if state.theme == Theme::Auto {
            state.is_light = *light;
            state.use_colors();
        }
    }
}

impl Dispatch<WlCallback, NewSettings> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        settings: &NewSettings,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        [state.dark, state.light] = settings.colors.clone();
        state.set_theme(settings.theme, qh);
        if let Some(height) = settings.height {
            state.height = height;
        }
        if let Some(split) = settings.split {
            state.board.set_split(split);
        }
        if let Some((layouts, language)) = settings.layouts.clone() {
            let keys = state.board.set_layouts(layouts, language);
            state.send(&keys);
            state.canvas.forget_keys();
        }
        let (holds, slides) = (settings.hold_keys, settings.slide_on_space);
        state.board.set_extras(holds, slides);
        state.hold_delay = settings.hold_delay;
        state.split_over_windows = settings.split_over_windows;
        state.update_size();
        state
            .canvas
            .set_widths(settings.width, settings.split_width);
        state.use_colors();
    }
}

impl Dispatch<WlCallback, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.frame_pending = false;
            state.needs_draw |= state.canvas.is_fading();
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlRegion);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: WlSubcompositor);
delegate_noop!(State: WlSubsurface);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: WpFractionalScaleManagerV1);
delegate_noop!(State: ZwlrLayerShellV1);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);
