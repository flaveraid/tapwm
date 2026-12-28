//! The connection to the compositor: showing the keyboard, receiving touches
//! and sending keys.

use std::{
    error::Error,
    fs::File,
    io::{self, ErrorKind},
    os::{fd::AsFd, unix::fs::FileExt},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use rustix::{
    event::{poll, PollFd, PollFlags, Timespec},
    fs::{memfd_create, MemfdFlags},
    io::Errno,
};
use wayland_client::{
    backend::WaylandError,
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
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
    ContentHint, ContentPurpose,
};
use wayland_protocols_misc::{
    zwp_input_method_v2::client::{
        zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
        zwp_input_method_v2::{self, ZwpInputMethodV2},
    },
    zwp_virtual_keyboard_v1::client::{
        zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
        zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use crate::{
    board::{Board, Output},
    config::{Colors, Config, Theme, Watch},
    draw::{Canvas, MenuPainter, Strip},
    field::{Edit, Field, Suggestions, Text},
    layout::Layouts,
    menu::Menu,
    theme,
};

/// One on screen, one on its way there and one to draw in.
const BUFFERS: usize = 3;
const HIDE_DELAY: Duration = Duration::from_millis(150);
/// How long to wait before the first drawing to hear whether the desktop is light. After
/// that the keyboard shows in dark colors until the answer comes.
const THEME_WAIT: Duration = Duration::from_millis(100);
/// Between two text fields there can be a moment without any, in which the keys should not move.
const FIELD_DELAY: Duration = Duration::from_millis(300);
/// Programs often write a file in several steps.
const SETTLE: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Touch {
    Finger(i32),
    Mouse,
}

struct Buffer {
    file: File,
    buffer: WlBuffer,
    size: (u32, u32),
    /// The rows of pixels that changed since it was last written, first and end.
    stale: (u32, u32),
    /// The compositor may still be reading it.
    busy: bool,
}

/// The menu of a held key. It is a surface of its own, because it can reach above the keyboard.
struct MenuSurface {
    surface: WlSurface,
    subsurface: WlSubsurface,
    painter: MenuPainter,
    /// As it is on the screen.
    shown: Menu,
    /// Those that the compositor may still be reading.
    buffers: Vec<WlBuffer>,
}

impl MenuSurface {
    fn destroy(self) {
        self.subsurface.destroy();
        self.surface.destroy();
        for buffer in self.buffers {
            buffer.destroy();
        }
    }
}

/// The text field that has the focus, and what goes with its text. An input method would be told
/// the same. This one leaves the keys alone, so it does not get in the way of any.
#[derive(Default)]
struct Writing {
    /// Not there if the compositor lacks this, or has another input method.
    method: Option<ZwpInputMethodV2>,
    /// How often the compositor told something. It wants to hear that with each change.
    serial: u32,
    field: Field,
    /// What the compositor said since then.
    next: Field,
    suggestions: Suggestions,
    is_on: bool,
    /// The finger on a suggestion.
    press: Option<(Touch, usize)>,
    /// When the suggestions make way for want of a text field.
    until: Option<Instant>,
}

impl Writing {
    /// Whether there is room for suggestions above the keys.
    fn is_shown(&self) -> bool {
        self.is_on && (self.field.takes_words() || self.until.is_some())
    }

    fn change(&self, edit: Edit) {
        let Some(method) = &self.method else { return };
        if edit.delete > 0 {
            method.delete_surrounding_text(edit.delete as u32, 0);
        }
        method.commit_string(edit.insert);
        method.commit(self.serial);
    }
}

struct State {
    compositor: WlCompositor,
    subcompositor: WlSubcompositor,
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

    board: Board<Touch>,
    /// Fingers on keys that offer more, and when they were there for long enough.
    holds: Vec<(Touch, Instant)>,
    hold_delay: Duration,
    menu: Option<MenuSurface>,
    writing: Writing,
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
    buffers: Vec<Buffer>,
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
    let methods = globals.bind::<ZwpInputMethodManagerV2, _, _>(&qh, 1..=1, ());
    let method = methods.map(|manager| manager.get_input_method(&seat, &qh, ()));

    let surface = compositor.create_surface(&qh, ());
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
        shm,
        seat,
        surface,
        keyboard,
        touch: None,
        pointer: None,
        pointer_at: (0.0, 0.0),
        outputs,
        shown_on: None,
        board,
        holds: Vec::new(),
        hold_delay: config.hold_delay,
        menu: None,
        writing: Writing {
            method: method.ok(),
            is_on: config.suggestions,
            ..Writing::default()
        },
        canvas: Canvas::new(colors.clone(), config.side_margin, config.split_width),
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
        buffers: Vec::new(),
        size: None,
        needs_draw: true,
        frame_pending: false,
        started: Instant::now(),
        done: false,
    };
    // With what is known about the text field by then, it starts out with the right size.
    queue.roundtrip(&mut state)?;
    state.update_size();
    while !state.done {
        let holds = state.holds.iter().map(|(_, until)| *until);
        let next = holds.chain(state.writing.until).min();
        dispatch(&mut queue, &mut state, next)?;
        let _pass = tap_profile::pass();
        state.open_menus();
        state.forget_field();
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
    if state.board.wants_to_hide() {
        // Let windows grow behind the keyboard first, so that there is no hole
        // where it was.
        layer.set_exclusive_zone(0);
        state.surface.commit();
        queue.roundtrip(&mut state)?;
        std::thread::sleep(HIDE_DELAY);
    }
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
    let is_sent = is_done(queue.flush())?;
    let Some(reading) = queue.prepare_read() else {
        return Ok(());
    };
    let connection = reading.connection_fd();
    let mut news = PollFlags::IN;
    news.set(PollFlags::OUT, !is_sent);
    let mut waiting = [PollFd::new(&connection, news)];
    let timeout = until.map(|until| {
        let time = until.saturating_duration_since(Instant::now());
        Timespec {
            tv_sec: time.as_secs() as i64,
            tv_nsec: i64::from(time.subsec_nanos()),
        }
    });
    match poll(&mut waiting, timeout.as_ref()) {
        Ok(_) | Err(Errno::INTR) => {}
        Err(err) => return Err(err.into()),
    }
    let is_there = !(waiting[0].revents() - PollFlags::OUT).is_empty();
    if is_there {
        is_done(reading.read().map(drop))?;
        let _span = tap_profile::span("events");
        queue.dispatch_pending(state)?;
    }
    Ok(())
}

/// Whether something was sent or received. `false` means that this has to wait.
fn is_done(result: Result<(), WaylandError>) -> Result<bool, WaylandError> {
    match result {
        Ok(()) => Ok(true),
        Err(WaylandError::Io(err)) if err.kind() == ErrorKind::WouldBlock => Ok(false),
        Err(err) => Err(err),
    }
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
        let _ = theme::watch(|light| {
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
    side_margin: u32,
    hold_keys: bool,
    hold_delay: Duration,
    slide_on_space: bool,
    suggestions: bool,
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
            side_margin: config.side_margin,
            hold_keys: config.hold_keys,
            hold_delay: config.hold_delay,
            slide_on_space: config.slide_on_space,
            suggestions: config.suggestions,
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

    /// Have the size on the screen follow the settings, whether it is split and whether there is
    /// room for suggestions.
    fn update_size(&mut self) {
        self.show_suggestions();
        let height = self.height + self.canvas.strip_height();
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

    /// The text field, or the language, is another one, or has other text.
    fn field_changed(&mut self) {
        let was_shown = self.canvas.strip_height() > 0;
        let language = self.board.language();
        let count = self
            .canvas
            .key_space((0, 0))
            .suggestions(self.board.layout().parts())
            .len();
        let edit = self.writing.suggestions.update(
            &self.writing.field,
            language.words.as_ref().filter(|_| self.writing.is_on),
            &language.space_before,
            count,
        );
        if let Some(edit) = edit {
            self.writing.change(edit);
        }
        if was_shown == self.writing.is_shown() {
            self.show_suggestions();
        } else {
            self.update_size();
        }
    }

    fn show_suggestions(&mut self) {
        let writing = &self.writing;
        let strip = writing.is_shown().then(|| Strip {
            words: writing.suggestions.words.clone(),
            pressed: writing.press.map(|(_, index)| index),
        });
        self.canvas.set_strip(strip);
        self.needs_draw = true;
    }

    /// There was no text field for a while.
    fn forget_field(&mut self) {
        if self
            .writing
            .until
            .is_some_and(|until| until <= Instant::now())
        {
            self.writing.until = None;
            self.field_changed();
        }
    }

    /// Which suggestion is here.
    fn suggestion_at(&self, (x, y): (f64, f64)) -> Option<usize> {
        let size = self.canvas.key_space(self.size?);
        let places = size.suggestions(self.board.layout().parts());
        let index = places.iter().position(|area| area.contains(x, y))?;
        (y < size.strip && index < self.writing.suggestions.words.len()).then_some(index)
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
    fn scale(&self) -> u32 {
        let shown = self.shown_on.as_ref();
        self.outputs
            .iter()
            .filter(|(output, _)| shown.is_none_or(|shown| shown == output))
            .map(|(_, scale)| *scale)
            .max()
            .unwrap_or(1)
    }

    fn send(&mut self, keys: &[Output]) {
        for key in keys {
            match *key {
                Output::Keymap(_) => {
                    let language = self.board.language();
                    if let Err(err) = use_keymap(&self.keyboard, language) {
                        eprintln!("tapboard: could not change the language: {err}");
                    }
                    self.field_changed();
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
        if let Some(index) = self.suggestion_at(at) {
            self.writing.press = Some((by, index));
            self.show_suggestions();
            return;
        }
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
        if let Some((_, index)) = self.writing.press.filter(|(finger, _)| *finger == by) {
            if self.suggestion_at(at) != Some(index) {
                // Sliding away is the way out.
                self.writing.press = None;
                self.show_suggestions();
            }
            return;
        }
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
        if let Some((_, index)) = self.writing.press.take_if(|(finger, _)| *finger == by) {
            let writing = &mut self.writing;
            if let Some(edit) = writing.suggestions.take(index, &writing.field) {
                writing.change(edit);
            }
            self.show_suggestions();
            return;
        }
        self.holds.retain(|(finger, _)| *finger != by);
        let keys = self.board.release(by);
        self.send(&keys);
        self.needs_draw = true;
    }

    fn cancel(&mut self) {
        self.holds.clear();
        if self.writing.press.take().is_some() {
            self.show_suggestions();
        }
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
        let scale = self.scale();
        let wanted = (size.0 * scale, size.1 * scale);
        // Buffers of an old size are no use once they are free.
        self.buffers.retain(|buffer| {
            let keep = buffer.busy || buffer.size == wanted;
            if !keep {
                buffer.buffer.destroy();
            }
            keep
        });
        let free = self
            .buffers
            .iter()
            .position(|b| !b.busy && b.size == wanted);
        let index = match free {
            Some(index) => index,
            None if self.buffers.len() < BUFFERS => {
                self.buffers.push(new_buffer(&self.shm, wanted, qh)?);
                self.buffers.len() - 1
            }
            // Try again when the compositor returns one.
            None => return Ok(()),
        };
        self.needs_draw = false;
        let _span = tap_profile::span("keyboard");
        let damage = self
            .canvas
            .draw(&self.board, size, scale, self.started.elapsed());
        if !damage.is_empty() {
            for part in &damage {
                let rows = (part.y as u32, (part.y + part.height) as u32);
                for buffer in &mut self.buffers {
                    let (start, end) = buffer.stale;
                    buffer.stale = (start.min(rows.0), end.max(rows.1));
                }
                self.surface
                    .damage_buffer(part.x, part.y, part.width, part.height);
            }
            let buffer = &mut self.buffers[index];
            let row = wanted.0 as usize * 4;
            // A buffer of another size is about to go, and its rows mean nothing here.
            let start = buffer.stale.0.min(wanted.1) as usize * row;
            let end = buffer.stale.1.min(wanted.1) as usize * row;
            let rows = &self.canvas.pixels()[start..end];
            buffer.file.write_all_at(rows, start as u64)?;
            buffer.stale = FRESH;
            buffer.busy = true;
            self.surface.set_buffer_scale(scale as i32);
            self.surface.attach(Some(&buffer.buffer), 0, 0);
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
        if self.menu.as_ref().is_some_and(|on| on.shown == *menu) {
            return Ok(());
        }
        let scale = self.scale();
        if let Some(on) = &mut self.menu {
            on.shown = menu.clone();
        } else {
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
            surface.set_buffer_scale(scale as i32);
            // This is what puts it in its place.
            self.surface.commit();
            self.menu = Some(MenuSurface {
                surface,
                subsurface,
                painter: self.canvas.menu_painter(menu, scale),
                shown: menu.clone(),
                buffers: Vec::new(),
            });
        }
        let Some(on) = &mut self.menu else {
            return Ok(());
        };
        let picture = on.painter.draw(&on.shown, self.canvas.colors());
        let (width, height) = picture.size();
        let buffer = new_buffer(&self.shm, (width, height), qh)?;
        buffer.file.write_all_at(picture.pixels(), 0)?;
        on.surface.attach(Some(&buffer.buffer), 0, 0);
        on.surface.damage_buffer(0, 0, width as i32, height as i32);
        on.surface.commit();
        on.buffers.push(buffer.buffer);
        Ok(())
    }

    /// Spare the compositor from drawing what is behind the keyboard, except at its round corners,
    /// and let touches between the halves go to the window there.
    fn say_what_is_solid(&self, size: (u32, u32), qh: &QueueHandle<Self>) {
        let corner = self.canvas.corner().ceil() as i32;
        let solid = self.compositor.create_region(qh, ());
        let touched = self.compositor.create_region(qh, ());
        for part in self.board.layout().parts() {
            let card = self.canvas.key_space(size).card(*part);
            let (x, width) = (card.x as i32, card.width as i32);
            let height = card.height as i32;
            solid.add(x, corner, width, height - 2 * corner);
            solid.add(x + corner, 0, width - 2 * corner, height);
            touched.add(x, 0, width, height);
        }
        self.surface.set_opaque_region(Some(&solid));
        self.surface.set_input_region(Some(&touched));
        solid.destroy();
        touched.destroy();
    }
}

/// A buffer that has everything.
const FRESH: (u32, u32) = (u32::MAX, 0);

fn new_buffer(
    shm: &WlShm,
    (width, height): (u32, u32),
    qh: &QueueHandle<State>,
) -> Result<Buffer, Box<dyn Error>> {
    let bytes = u64::from(width) * u64::from(height) * 4;
    let file = File::from(memfd_create("tapboard", MemfdFlags::CLOEXEC)?);
    file.set_len(bytes)?;
    let pool = shm.create_pool(file.as_fd(), i32::try_from(bytes)?, qh, ());
    let (w, h) = (width as i32, height as i32);
    let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, ());
    pool.destroy();
    Ok(Buffer {
        file,
        buffer,
        size: (width, height),
        stale: (0, height),
        busy: false,
    })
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

impl Dispatch<ZwpInputMethodV2, ()> for State {
    fn event(
        state: &mut Self,
        method: &ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let writing = &mut state.writing;
        match event {
            zwp_input_method_v2::Event::Activate => {
                writing.next = Field {
                    is_active: true,
                    ..Field::default()
                };
            }
            zwp_input_method_v2::Event::Deactivate => writing.next = Field::default(),
            zwp_input_method_v2::Event::SurroundingText {
                text,
                cursor,
                anchor,
            } => {
                writing.next.text = Some(Text {
                    text,
                    cursor: cursor as usize,
                    anchor: anchor as usize,
                });
            }
            zwp_input_method_v2::Event::ContentType { hint, purpose } => {
                writing.next.is_private = !is_for_words(hint, purpose);
            }
            zwp_input_method_v2::Event::Done => {
                writing.serial = writing.serial.wrapping_add(1);
                if writing.next == writing.field {
                    return;
                }
                let had_words = writing.field.takes_words();
                writing.field = writing.next.clone();
                if writing.field.takes_words() {
                    writing.until = None;
                } else if had_words {
                    writing.until = Some(Instant::now() + FIELD_DELAY);
                }
                let pressed = |state: &Self| {
                    let writing = &state.writing;
                    let index = writing.press.map(|(_, index)| index)?;
                    writing.suggestions.words.get(index).cloned()
                };
                let before = pressed(state);
                state.field_changed();
                // The finger was going for the word that was there.
                if pressed(state) != before {
                    state.writing.press = None;
                    state.show_suggestions();
                }
            }
            zwp_input_method_v2::Event::Unavailable => {
                method.destroy();
                *writing = Writing {
                    is_on: writing.is_on,
                    ..Writing::default()
                };
                state.field_changed();
            }
            _ => {}
        }
    }
}

/// Whether people write words in such a text field, that anyone who looks may see.
fn is_for_words(hint: WEnum<ContentHint>, purpose: WEnum<ContentPurpose>) -> bool {
    let secret = ContentHint::HiddenText | ContentHint::SensitiveData;
    let is_open = matches!(hint, WEnum::Value(hint) if !hint.intersects(secret));
    let words = [
        ContentPurpose::Normal,
        ContentPurpose::Alpha,
        ContentPurpose::Name,
    ];
    is_open && matches!(purpose, WEnum::Value(purpose) if words.contains(&purpose))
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

impl Dispatch<WlBuffer, ()> for State {
    fn event(
        state: &mut Self,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            for known in &mut state.buffers {
                if known.buffer == *buffer {
                    known.busy = false;
                }
            }
            if let Some(menu) = &mut state.menu {
                if let Some(index) = menu.buffers.iter().position(|known| known == buffer) {
                    menu.buffers.swap_remove(index).destroy();
                }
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
        state.writing.is_on = settings.suggestions;
        state.field_changed();
        state.split_over_windows = settings.split_over_windows;
        state.update_size();
        state
            .canvas
            .set_widths(settings.side_margin, settings.split_width);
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
delegate_noop!(State: ZwlrLayerShellV1);
delegate_noop!(State: ZwpInputMethodManagerV2);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);
