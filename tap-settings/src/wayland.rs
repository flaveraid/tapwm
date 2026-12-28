//! The connection to the compositor: the window, what is touched and typed, and the settings
//! that change.

use std::{
    error::Error,
    fs::File,
    io::ErrorKind,
    os::{
        fd::{AsFd, OwnedFd},
        unix::fs::FileExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use rustix::{
    event::{poll, PollFd, PollFlags, Timespec},
    fs::{
        inotify::{self, WatchFlags},
        memfd_create, MemfdFlags,
    },
    io::Errno,
};
use tapdraw::{App, Library};
use tapui::{
    config::Config,
    keys::{Key, Keys},
    profiles::{self, Profile, Profiles},
    rect::Rect,
};
use wayland_client::{
    backend::WaylandError,
    delegate_noop, event_created_child,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_callback::{self, WlCallback},
        wl_compositor::WlCompositor,
        wl_keyboard::{self, WlKeyboard},
        wl_output::{self, WlOutput},
        wl_pointer::{self, WlPointer},
        wl_region::WlRegion,
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::{self, WlSurface},
        wl_touch::{self, WlTouch},
    },
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::{
    ext::foreign_toplevel_list::v1::client::{
        ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
        ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
    },
    wp::cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    },
    wp::text_input::zv3::client::{
        zwp_text_input_manager_v3::ZwpTextInputManagerV3,
        zwp_text_input_v3::{self, ZwpTextInputV3},
    },
    xdg::shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::{self, XdgToplevel},
        xdg_wm_base::{self, XdgWmBase},
    },
};

use crate::{
    draw::{is_light, Canvas, Scene, Texts},
    files::{Files, Val, Which},
    pages::{self, About, Control, Item, Page, Part},
    pictures::{self, Pictures},
    theme,
    view::{self, Act, View},
};

/// One on screen, one on its way there and one to draw in.
const BUFFERS: usize = 3;
/// For compositors that leave it to the window.
const USUAL_SIZE: (u32, u32) = (1000, 700);
/// How to install the programs that settings are for.
const GUIDE: &str = "https://github.com/flaveraid/tapwm/blob/main/docs/install.md";
/// The mouse is not one of the fingers.
const MOUSE: i32 = -1;
/// How long a switch takes to move.
const FLIP: Duration = Duration::from_millis(140);
/// Memory goes back to the system after this long without anything to do.
const REST: Duration = Duration::from_secs(3);

struct Buffer {
    file: File,
    buffer: WlBuffer,
    size: (u32, u32),
    /// The compositor may still be reading it.
    busy: bool,
}

/// What another thread is done with.
enum News {
    /// There is a small picture.
    Picture,
    Colors(Result<(), String>),
    Folders(Vec<pictures::Folder>),
    FolderPicked(Result<Option<PathBuf>, String>),
    Apps(Vec<App>),
    Profiles(Option<Profiles>),
    Problem(String),
}

/// A screen.
struct Output {
    output: WlOutput,
    scale: u32,
    /// In pixels, before it is turned.
    size: (i32, i32),
    /// By a quarter, to either side.
    is_turned: bool,
}

impl Output {
    fn new(output: WlOutput) -> Self {
        Self {
            output,
            scale: 1,
            size: (0, 0),
            is_turned: false,
        }
    }

    /// How high it is for its width, once that is known.
    fn shape(&self) -> Option<f64> {
        let (mut width, mut height) = self.size;
        if self.is_turned {
            (width, height) = (height, width);
        }
        (width > 0 && height > 0).then(|| f64::from(height) / f64::from(width))
    }
}

struct State {
    qh: QueueHandle<State>,
    compositor: WlCompositor,
    shm: WlShm,
    seat: WlSeat,
    surface: WlSurface,
    touch: Option<WlTouch>,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    shapes: Option<WpCursorShapeManagerV1>,
    shape: Option<WpCursorShapeDeviceV1>,
    /// Where the mouse is.
    pointer_at: (f64, f64),
    keys: Keys,
    writing: Writing,
    outputs: Vec<Output>,
    /// Windows of all apps, and the app IDs of those.
    windows: Vec<(ExtForeignToplevelHandleV1, String)>,
    /// The screens that the window is on.
    shown_on: Vec<WlOutput>,

    files: Files,
    about: About,
    wallpaper_folder: Option<PathBuf>,
    colors: Config,
    view: View,
    texts: Texts,
    pictures: Pictures,
    canvas: Option<Canvas>,
    buffers: Vec<Buffer>,
    news: Receiver<News>,
    teller: Teller,
    /// matugen runs, and has to run again after that because of a later change.
    is_coloring: bool,
    color_again: bool,

    /// What the compositor wants, until the window knows.
    wanted: (u32, u32),
    size: Option<(u32, u32)>,
    needs_update: bool,
    needs_draw: bool,
    frame_pending: bool,
    /// A switch that moves, and since when.
    flip: Option<(usize, Duration)>,
    last_tick: Duration,
    /// Something was drawn since memory was given back, at this time.
    busy: Option<Duration>,
    started: Instant,
    done: bool,
}

/// What an on-screen keyboard and an input method have to know about the fields.
#[derive(Default)]
struct Writing {
    input: Option<ZwpTextInputV3>,
    /// The window has the keys.
    is_here: bool,
    /// The field that they were told about.
    field: Option<Rect>,
    /// What an input method has for the field, until it is done.
    ready: String,
}

impl Writing {
    /// Tell about the field that gets what is typed, if there is one.
    fn tell(&mut self, field: Option<Rect>) {
        let field = field.filter(|_| self.is_here);
        let Some(input) = self.input.as_ref().filter(|_| self.field != field) else {
            return;
        };
        match field {
            Some(place) => {
                input.enable();
                let [x, y, w, h] = [place.x, place.y, place.w, place.h].map(|at| at as i32);
                input.set_cursor_rectangle(x, y, w, h);
                if self.field.is_none() && input.version() >= 2 {
                    input.show_input_panel();
                }
            }
            None => input.disable(),
        }
        input.commit();
        self.field = field;
    }
}

/// Sends news to the main thread and wakes it up.
#[derive(Clone)]
struct Teller {
    sender: Sender<News>,
    connection: Connection,
    qh: QueueHandle<State>,
}

/// The answer to this wakes up the main thread.
struct Wake;

impl Teller {
    fn tell(&self, news: News) {
        // Nobody listens any more when the window is gone.
        let _ = self.sender.send(news);
        self.connection.display().sync(&self.qh, Wake);
        let _ = self.connection.flush();
    }
}

/// Watch the directories, because programs often replace a file and not only its contents.
fn watch(files: &Files) -> std::io::Result<OwnedFd> {
    let flags = inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC;
    let changes = inotify::init(flags)?;
    for which in Which::ALL {
        let dir = files.dir(which);
        std::fs::create_dir_all(&dir)?;
        let what = WatchFlags::CLOSE_WRITE
            | WatchFlags::MOVED_TO
            | WatchFlags::MOVED_FROM
            | WatchFlags::DELETE;
        inotify::add_watch(&changes, dir, what)?;
    }
    Ok(changes)
}

/// Whether anything changed since the last call.
fn has_changed(changes: &OwnedFd) -> bool {
    let mut any = false;
    let mut bytes = [0; 4096];
    loop {
        match rustix::io::read(changes, &mut bytes) {
            Ok(length) if length > 0 => any = true,
            Err(Errno::INTR) => {}
            _ => return any,
        }
    }
}

/// Show the window until it is closed. `base` is the directory with the settings of all
/// programs, such as `~/.config`.
pub fn run(connection: &Connection, base: &Path, page: Option<Page>) -> Result<(), Box<dyn Error>> {
    let (globals, mut queue) = registry_queue_init::<State>(connection)?;
    let qh = queue.handle();
    let missing =
        |what: &'static str| move |err| format!("this compositor does not offer {what} ({err})");
    let compositor: WlCompositor = globals.bind(&qh, 4..=4, ()).map_err(missing("surfaces"))?;
    let shm: WlShm = globals
        .bind(&qh, 1..=1, ())
        .map_err(missing("shared memory"))?;
    let seat: WlSeat = globals.bind(&qh, 5..=5, ()).map_err(missing("a seat"))?;
    let shell: XdgWmBase = globals.bind(&qh, 1..=1, ()).map_err(missing("windows"))?;
    let outputs = globals.contents().with_list(|list| {
        list.iter()
            .filter(|global| global.interface == WlOutput::interface().name)
            .map(|global| {
                let version = global.version.min(4);
                Output::new(globals.registry().bind(global.name, version, &qh, ()))
            })
            .collect()
    });

    let surface = compositor.create_surface(&qh, ());
    let xdg_surface = shell.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg_surface.get_toplevel(&qh, ());
    toplevel.set_title("Settings".into());
    toplevel.set_app_id("tap-settings".into());
    toplevel.set_min_size(320, 240);
    surface.commit();

    let files = Files::new(base);
    let layouts = files.dir(Which::Keyboard).join(tapui::keyboard::LAYOUTS);
    let changes = watch(&files)
        .inspect_err(|err| eprintln!("tap-settings: cannot follow changes of the files: {err}"))
        .ok();
    let (sender, news) = mpsc::channel();
    let teller = Teller {
        sender,
        connection: connection.clone(),
        qh: qh.clone(),
    };
    let for_pictures = teller.clone();

    let library = Library::system();
    let (for_apps, all) = (teller.clone(), library.clone());
    thread::spawn(move || for_apps.tell(News::Apps(all.apps())));

    // It tells about the windows from here on. Without it, only installed apps are offered.
    let _windows: Option<ExtForeignToplevelListV1> = globals.bind(&qh, 1..=1, ()).ok();

    let for_profiles = teller.clone();
    thread::spawn(move || {
        profiles::watch(None, |profiles| for_profiles.tell(News::Profiles(profiles)));
    });

    let texts: Option<ZwpTextInputManagerV3> = globals.bind(&qh, 1..=2, ()).ok();
    let writing = Writing {
        input: texts.map(|texts| texts.get_text_input(&seat, &qh, ())),
        ..Writing::default()
    };

    let mut state = State {
        qh: qh.clone(),
        compositor,
        shm,
        seat,
        surface,
        touch: None,
        pointer: None,
        keyboard: None,
        shapes: globals.bind(&qh, 1..=1, ()).ok(),
        shape: None,
        pointer_at: (0.0, 0.0),
        keys: Keys::default(),
        writing,
        outputs,
        windows: Vec::new(),
        shown_on: Vec::new(),
        about: About {
            languages: tapui::keyboard::languages::all(Some(&layouts)),
            missing: Part::missing(&files),
            profiles: Some(Profiles::unknown()),
            ..About::default()
        },
        wallpaper_folder: None,
        files,
        colors: Config::default(),
        view: View::new(page),
        texts: Texts::new(library),
        pictures: Pictures::start(move || for_pictures.tell(News::Picture)),
        canvas: None,
        buffers: Vec::new(),
        news,
        teller,
        is_coloring: false,
        color_again: false,
        wanted: (0, 0),
        size: None,
        needs_update: true,
        needs_draw: true,
        frame_pending: false,
        flip: None,
        last_tick: Duration::ZERO,
        busy: None,
        started: Instant::now(),
        done: false,
    };
    state.load_colors();
    state.load_folders();
    while !state.done {
        let pass = tap_profile::pass();
        let events = tap_profile::span("events");
        queue.dispatch_pending(&mut state)?;
        drop(events);
        if changes.as_ref().is_some_and(has_changed) {
            state.files.reload();
            state.load_colors();
            state.look_for_parts();
            if pages::wallpaper_folder(&state.files) != state.wallpaper_folder {
                state.load_folders();
            }
            state.needs_update = true;
        }
        state.hear();
        let now = state.started.elapsed();
        while let Some(key) = state.keys.again(now) {
            let act = state.view.key(&key, &state.files);
            state.act(act);
        }
        if state.done {
            break;
        }
        state.draw()?;
        drop(pass);
        state.wait(&mut queue, changes.as_ref())?;
    }
    toplevel.destroy();
    xdg_surface.destroy();
    state.surface.destroy();
    // The connection may be gone already, which is fine.
    let _ = connection.flush();
    Ok(())
}

/// Whether something was sent or received. `false` means that this has to wait, which is no
/// reason to give up.
fn is_done(result: Result<(), WaylandError>) -> Result<bool, WaylandError> {
    match result {
        Ok(()) => Ok(true),
        Err(WaylandError::Io(err)) if err.kind() == ErrorKind::WouldBlock => Ok(false),
        Err(err) => Err(err),
    }
}

impl State {
    /// Sleep until there is something to do.
    fn wait(
        &mut self,
        queue: &mut EventQueue<Self>,
        changes: Option<&OwnedFd>,
    ) -> Result<(), Box<dyn Error>> {
        let is_sent = is_done(queue.flush())?;
        let Some(reading) = queue.prepare_read() else {
            return Ok(());
        };
        let connection = reading.connection_fd();
        let mut news = PollFlags::IN;
        news.set(PollFlags::OUT, !is_sent);
        let mut waiting = vec![PollFd::new(&connection, news)];
        if let Some(changes) = changes {
            waiting.push(PollFd::new(changes, PollFlags::IN));
        }
        let rest = self.busy.map(|busy| busy + REST);
        let deadline = [self.keys.deadline(), rest].into_iter().flatten().min();
        let now = self.started.elapsed();
        let timeout = deadline.map(|deadline| {
            let time = deadline.saturating_sub(now);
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
        drop(waiting);
        if is_there {
            // Part of a message may be all that is there. The rest comes later.
            is_done(reading.read().map(drop))?;
        }
        if rest.is_some_and(|rest| self.started.elapsed() >= rest) {
            self.busy = None;
            self.canvas = None;
            self.texts.rest();
            // Only those that the compositor has are still needed.
            self.buffers.retain(|buffer| {
                if !buffer.busy {
                    buffer.buffer.destroy();
                }
                buffer.busy
            });
            tapui::memory::give_back();
        }
        Ok(())
    }

    /// Use the colors of tap-shell, which can come from the wallpaper.
    fn load_colors(&mut self) {
        let path = self.files.dir(Which::Shell).join("config.toml");
        // tap-shell itself tells what is wrong with them.
        self.colors = Config::load(Some(&path)).0;
        self.about.is_light = is_light(&self.colors.colors);
    }

    /// Look for wallpapers in the configured folder (or default) on a background thread.
    fn load_folders(&mut self) {
        let custom = pages::wallpaper_folder(&self.files);
        self.wallpaper_folder.clone_from(&custom);
        let teller = self.teller.clone();
        thread::spawn(move || teller.tell(News::Folders(pictures::folders(custom.as_deref()))));
    }

    /// Something can be installed or removed at any time.
    fn look_for_parts(&mut self) {
        let missing = Part::missing(&self.files);
        if self.about.missing != missing {
            self.about.missing = missing;
            self.needs_update = true;
        }
    }

    fn hear(&mut self) {
        while let Ok(news) = self.news.try_recv() {
            match news {
                News::Picture => self.needs_draw = true,
                News::Folders(folders) => {
                    self.about.folders = folders;
                    self.needs_update = true;
                }
                News::FolderPicked(result) => match result {
                    Ok(Some(folder)) => self.act(Some(Act::WallpaperFolder(Some(folder)))),
                    Ok(None) => {}
                    Err(problem) => {
                        self.view.problem = Some(problem);
                        self.needs_update = true;
                    }
                },
                News::Apps(apps) => {
                    self.about.apps = apps;
                    self.needs_update = true;
                }
                News::Profiles(profiles) => {
                    self.about.profiles = profiles;
                    self.needs_update = true;
                }
                News::Problem(problem) => {
                    self.view.problem = Some(problem);
                    self.needs_update = true;
                }
                News::Colors(result) => {
                    self.is_coloring = false;
                    if let Err(problem) = result {
                        self.view.problem = Some(problem);
                    }
                    if std::mem::take(&mut self.color_again) {
                        self.color(self.about.is_light);
                    }
                    self.files.reload();
                    self.load_colors();
                    self.needs_update = true;
                }
            }
        }
    }

    /// Have the colors made from the wallpaper.
    fn color(&mut self, light: bool) {
        if self.is_coloring {
            self.color_again = true;
            return;
        }
        let Some(picture) = pages::wallpaper(&self.files) else {
            self.view.problem = Some("Choose a wallpaper first.".into());
            return;
        };
        self.is_coloring = true;
        let (teller, base) = (self.teller.clone(), self.files.base.clone());
        thread::spawn(move || {
            let result = theme::make(&picture, light, &base);
            teller.tell(News::Colors(result));
        });
    }

    fn use_profile(&mut self, profile: Profile) {
        let before = self.about.profiles.clone();
        if let Some(profiles) = &mut self.about.profiles {
            profiles.active = Some(profile);
        }
        let teller = self.teller.clone();
        thread::spawn(move || {
            if let Err(err) = profiles::set(None, profile) {
                teller.tell(News::Profiles(before));
                teller.tell(News::Problem(format!(
                    "The power profile did not change: {err}"
                )));
            }
        });
    }

    fn act(&mut self, act: Option<Act>) {
        self.needs_update = true;
        let Some(act) = act else { return };
        // This moves to where it is going to be.
        if let Act::Set(_, _, Some(Val::Bool(_))) | Act::Colors(_) = act {
            self.flip = self.find_flip(&act).map(|at| (at, self.started.elapsed()));
        }
        if let Err(problem) = self.try_to(act) {
            eprintln!("tap-settings: {problem}");
            self.view.problem = Some(problem);
            self.flip = None;
        }
    }

    /// The row with the switch that this is about.
    fn find_flip(&self, act: &Act) -> Option<usize> {
        let is_it = |cell: &view::Cell| match &cell.item {
            Item::Row {
                control: Control::Switch(_),
                target,
                ..
            } => match (target, act) {
                (pages::Target::Setting(setting), Act::Set(which, key, _)) => {
                    (setting.which, setting.key) == (*which, *key)
                }
                (pages::Target::Colors, Act::Colors(_)) => true,
                _ => false,
            },
            _ => false,
        };
        self.view.cells.iter().position(is_it)
    }

    fn try_to(&mut self, act: Act) -> Result<(), String> {
        let files = &mut self.files;
        match act {
            Act::Set(which, key, value) => files.set(which, key, value.as_ref()),
            Act::Terminal(command, before_apps) => {
                files.set(Which::Tapwm, "terminal", Some(&Val::Text(command)))?;
                let before = Val::Text(before_apps.into());
                files.set(Which::Shell, "terminal", Some(&before))
            }
            Act::Gesture(slot, doing) => files.set_gesture(&slot, &doing),
            Act::SetKeyBinding(binding) => files.set_key_binding(&binding),
            Act::RebindKey(old, new) => files.rebind_key(&old, &new),
            Act::ResetKeyBinding(keys) => files.reset_key_binding(&keys),
            Act::AddStartup(command) => files.add_to_list(Which::Tapwm, "startup", &command),
            Act::RemoveStartup(index, command) => {
                files.remove_at(Which::Tapwm, "startup", index, &command)
            }
            Act::AddTo(list, text) => {
                files.remove_from_list(list.which, list.key, |known| known == text)?;
                files.add_to_list(list.which, list.key, &text)
            }
            Act::RemoveFrom(list, text) => {
                files.remove_from_list(list.which, list.key, |known| known == text)
            }
            Act::AddShortcut(text) => files.add_to_list(Which::Shell, pages::ON_BAR, &text),
            Act::MoveShortcut(from, to) => {
                files.move_in_list(Which::Shell, pages::ON_BAR, (from, to))
            }
            Act::ReplaceShortcut(index, old, new) => {
                files.replace_at(Which::Shell, pages::ON_BAR, index, (&old, &new))
            }
            Act::RemoveShortcut(index, text) => {
                files.remove_at(Which::Shell, pages::ON_BAR, index, &text)
            }
            Act::SetKeys(name, apps, choice) => files.set_keys(&name, &apps, choice),
            Act::ResetShortcut(name) => files.reset_shortcut(&name),
            Act::AddRegion => files.add_region(),
            Act::MoveRegion(name, area) => files.set_region(&name, area),
            Act::RenameRegion(old, new) => files.rename_region(&old, &new),
            Act::RemoveRegion(name) => files.remove_region(&name),
            Act::Wallpaper(path) => {
                let text = path
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned());
                let text = Val::Text(text.unwrap_or_default());
                files.set(Which::Tapwm, "wallpaper", Some(&text))?;
                // tapwm shows it now, so nothing else has to.
                files.remove_from_list(Which::Tapwm, "startup", pages::is_wallpaper)?;
                if path.is_some()
                    && !self.about.missing.contains(&Part::Matugen)
                    && pages::colors_follow(&self.files)
                {
                    self.color(self.about.is_light);
                }
                Ok(())
            }
            Act::OpenFolder(wanted) => {
                let start = wanted.filter(|dir| dir.is_dir()).or_else(|| {
                    tapdraw::user_folder("PICTURES", "Pictures").filter(|dir| dir.is_dir())
                });
                let teller = self.teller.clone();
                thread::spawn(move || {
                    let result = tapui::portal::pick_folder("Pictures folder", start.as_deref());
                    teller.tell(News::FolderPicked(result));
                });
                Ok(())
            }
            Act::WallpaperFolder(folder) => {
                let value = folder
                    .as_deref()
                    .map(|path| Val::Text(pages::shorten_home(path)));
                files.set(Which::Tapwm, "wallpaper-folder", value.as_ref())?;
                self.load_folders();
                Ok(())
            }
            Act::Colors(true) => {
                self.color(self.about.is_light);
                Ok(())
            }
            Act::Colors(false) => {
                theme::put_away(files)?;
                self.load_colors();
                Ok(())
            }
            Act::Light(light) => {
                self.about.is_light = light;
                self.color(light);
                thread::spawn(move || theme::tell_apps(light));
                Ok(())
            }
            Act::Profile(profile) => {
                self.use_profile(profile);
                Ok(())
            }
            Act::Reset(page) => {
                for setting in view::settings_of(page) {
                    self.try_to(setting.go_back(&self.files))?;
                }
                if page == Page::Gestures {
                    self.files.reset_gestures()?;
                }
                if page == Page::Keys {
                    self.files.reset_key_bindings()?;
                }
                if page == Page::Shortcuts {
                    self.files.reset_list(Which::Shell, pages::ON_BAR)?;
                    for shortcut in self.files.default_shortcuts() {
                        self.files.reset_shortcut(&shortcut.name)?;
                    }
                }
                if page == Page::Power && self.about.profiles.is_some() {
                    self.use_profile(Profile::Balanced);
                }
                Ok(())
            }
            Act::OpenGuide => {
                let mut browser = Command::new("xdg-open")
                    .arg(GUIDE)
                    .stdin(Stdio::null())
                    .spawn()
                    .map_err(|err| format!("Could not open {GUIDE} with xdg-open: {err}"))?;
                thread::spawn(move || browser.wait());
                Ok(())
            }
            Act::Close => {
                self.done = true;
                Ok(())
            }
        }
    }

    /// Pixels per logical pixel. Until the screen is known, assume the sharpest one.
    fn scale(&self) -> u32 {
        self.shown().map(|output| output.scale).max().unwrap_or(1)
    }

    /// The screens that the window is on, or all while that is not known.
    fn shown(&self) -> impl Iterator<Item = &Output> {
        let is_on = |output| self.shown_on.is_empty() || self.shown_on.contains(output);
        let all = self.outputs.iter();
        all.filter(move |output| is_on(&output.output))
    }

    /// Draw if something changed and the compositor is ready for it.
    fn draw(&mut self) -> Result<(), Box<dyn Error>> {
        let Some(size) = self.size else { return Ok(()) };
        if self.frame_pending || !(self.needs_draw || self.needs_update) {
            return Ok(());
        }
        let scale = self.scale();
        let pixels = (size.0 * scale, size.1 * scale);
        // Buffers of an old size are no use once they are free.
        self.buffers.retain(|buffer| {
            let keep = buffer.busy || buffer.size == pixels;
            if !keep {
                buffer.buffer.destroy();
            }
            keep
        });
        let is_free = |buffer: &Buffer| !buffer.busy && buffer.size == pixels;
        let index = match self.buffers.iter().position(is_free) {
            Some(index) => index,
            None if self.buffers.iter().filter(|b| b.size == pixels).count() < BUFFERS => {
                let buffer = self.new_buffer(pixels)?;
                self.buffers.push(buffer);
                self.buffers.len() - 1
            }
            // Try again when the compositor returns one.
            None => return Ok(()),
        };
        if self
            .canvas
            .as_ref()
            .is_none_or(|canvas| canvas.size() != pixels)
        {
            self.canvas = Canvas::new(size, scale);
        }

        let _span = tap_profile::span("window");
        let now = self.started.elapsed();
        let moves = self.view.tick(now - self.last_tick);
        self.last_tick = now;
        if std::mem::take(&mut self.needs_update) {
            let shape = self.shown().find_map(Output::shape);
            self.about.shape = shape.unwrap_or(self.about.shape);
            let texts = &mut self.texts;
            let mut measure = |text: &str, style| texts.width(text, style);
            let size = (f64::from(size.0), f64::from(size.1));
            self.view
                .update(size, &self.files, &self.about, &mut measure);
        }
        self.writing.tell(self.view.writes());
        self.want_pictures(scale);
        self.flip = self.flip.filter(|(_, since)| now - *since < FLIP);
        let flip = self.flip.map(|(at, since)| {
            let part = (now - since).as_secs_f64() / FLIP.as_secs_f64();
            // It slows down at the end.
            (at, 1.0 - (1.0 - part).powi(3))
        });
        let scene = Scene {
            view: &self.view,
            colors: self.colors.colors,
            pictures: &self.pictures,
            flip,
        };
        let canvas = self.canvas.as_mut().ok_or("the window is too large")?;
        canvas.draw(&mut self.texts, &scene);
        let buffer = &mut self.buffers[index];
        buffer.file.write_all_at(canvas.pixels(), 0)?;
        buffer.busy = true;
        self.surface.set_buffer_scale(scale as i32);
        self.surface.attach(Some(&buffer.buffer), 0, 0);
        self.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        let region = self.compositor.create_region(&self.qh, ());
        region.add(0, 0, size.0 as i32, size.1 as i32);
        self.surface.set_opaque_region(Some(&region));
        region.destroy();
        self.surface.frame(&self.qh, ());
        self.surface.commit();
        self.frame_pending = true;
        self.needs_draw = moves || flip.is_some();
        self.busy = Some(now);
        Ok(())
    }

    /// Ask for the pictures that show, and for some below them.
    fn want_pictures(&mut self, scale: u32) {
        let height = self.size.map_or(0.0, |(_, height)| f64::from(height));
        let (top, bottom) = (self.view.scroll.at, self.view.scroll.at + 1.5 * height);
        let mut size = (0, 0);
        let mut wanted = Vec::new();
        for cell in &self.view.cells {
            if let Item::Picture {
                path: Some(path), ..
            } = &cell.item
            {
                let place = cell.place;
                let pixels = |length: f64| (length * f64::from(scale)).ceil() as u32;
                size = (pixels(place.w), pixels(place.h));
                if place.y + place.h > top - height / 2.0 && place.y < bottom {
                    wanted.push(path.clone());
                }
            }
        }
        if size != (0, 0) {
            self.pictures.want(&wanted, size);
        }
    }

    fn new_buffer(&self, (width, height): (u32, u32)) -> Result<Buffer, Box<dyn Error>> {
        let bytes = u64::from(width) * u64::from(height) * 4;
        let file = File::from(memfd_create("tap-settings", MemfdFlags::CLOEXEC)?);
        file.set_len(bytes)?;
        let size = i32::try_from(bytes)?;
        let pool = self.shm.create_pool(file.as_fd(), size, &self.qh, ());
        let (w, h) = (width as i32, height as i32);
        let format = wl_shm::Format::Xrgb8888;
        let buffer = pool.create_buffer(0, w, h, w * 4, format, &self.qh, ());
        pool.destroy();
        Ok(Buffer {
            file,
            buffer,
            size: (width, height),
            busy: false,
        })
    }

    fn down(&mut self, id: i32, at: (f64, f64)) {
        self.view.down(id, at, self.started.elapsed());
        self.needs_draw = true;
    }

    fn motion(&mut self, id: i32, at: (f64, f64)) {
        self.view.motion(id, at, self.started.elapsed());
        self.needs_draw = true;
    }

    fn up(&mut self, id: i32) {
        let act = self.view.up(id, self.started.elapsed(), &self.files);
        self.act(act);
    }
}

impl Dispatch<XdgWmBase, ()> for State {
    fn event(
        _: &mut Self,
        shell: &XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            shell.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for State {
    fn event(
        state: &mut Self,
        surface: &XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            let or = |wanted: u32, usual: u32| if wanted == 0 { usual } else { wanted };
            let size = state.size.unwrap_or(USUAL_SIZE);
            let size = (or(state.wanted.0, size.0), or(state.wanted.1, size.1));
            if state.size != Some(size) {
                state.size = Some(size);
                state.needs_update = true;
            }
        }
    }
}

impl Dispatch<XdgToplevel, ()> for State {
    fn event(
        state: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                state.wanted = (width.max(0) as u32, height.max(0) as u32);
                // This also comes when somebody returns to the window, maybe from a terminal.
                state.look_for_parts();
            }
            xdg_toplevel::Event::Close => state.done = true,
            _ => {}
        }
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
            wl_touch::Event::Down { id, x, y, .. } => state.down(id, (x, y)),
            wl_touch::Event::Motion { id, x, y, .. } => state.motion(id, (x, y)),
            wl_touch::Event::Up { id, .. } => state.up(id),
            wl_touch::Event::Cancel => {
                state.view.cancel();
                state.needs_draw = true;
            }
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
                serial,
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_at = (surface_x, surface_y);
                if let Some(shape) = &state.shape {
                    shape.set_shape(serial, Shape::Default);
                }
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_at = (surface_x, surface_y);
                // Only a button that is held makes a difference.
                if state.view.is_held(MOUSE) {
                    state.motion(MOUSE, state.pointer_at);
                }
            }
            wl_pointer::Event::Button {
                button: LEFT_BUTTON,
                state: button,
                ..
            } => match button {
                WEnum::Value(wl_pointer::ButtonState::Pressed) => {
                    state.down(MOUSE, state.pointer_at);
                }
                _ => state.up(MOUSE),
            },
            wl_pointer::Event::Axis {
                axis: WEnum::Value(wl_pointer::Axis::VerticalScroll),
                value,
                ..
            } => {
                state.view.wheel(state.pointer_at, value);
                state.needs_draw = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap {
                format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
                fd,
                size,
            } => state.keys.set_keymap(fd, size),
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => {
                if let Some(key) = state.keys.press(key, state.started.elapsed()) {
                    let act = state.view.key(&key, &state.files);
                    state.act(act);
                }
            }
            wl_keyboard::Event::Key { key, .. } => state.keys.release(key),
            wl_keyboard::Event::Leave { .. } => state.keys.release_all(),
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => state
                .keys
                .set_modifiers(mods_depressed, mods_latched, mods_locked, group),
            wl_keyboard::Event::RepeatInfo { rate, delay } => state.keys.set_repeat(rate, delay),
            _ => {}
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_text_input_v3::Event::Enter { .. } => {
                state.writing.is_here = true;
                state.writing.tell(state.view.writes());
            }
            zwp_text_input_v3::Event::Leave { .. } => {
                state.writing.is_here = false;
                state.writing.tell(None);
            }
            zwp_text_input_v3::Event::CommitString { text } => {
                state.writing.ready = text.unwrap_or_default();
            }
            zwp_text_input_v3::Event::Done { .. } => {
                let ready = std::mem::take(&mut state.writing.ready);
                if !ready.is_empty() {
                    let act = state.view.key(&Key::Text(ready), &state.files);
                    state.act(act);
                }
            }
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
                state.view.cancel();
            }
        } else if state.touch.is_none() {
            state.touch = Some(state.seat.get_touch(qh, ()));
        }
        if !has.contains(wl_seat::Capability::Pointer) {
            if let Some(shape) = state.shape.take() {
                shape.destroy();
            }
            if let Some(pointer) = state.pointer.take() {
                pointer.release();
                state.view.cancel();
            }
        } else if state.pointer.is_none() {
            let pointer = state.seat.get_pointer(qh, ());
            let shapes = state.shapes.as_ref();
            state.shape = shapes.map(|shapes| shapes.get_pointer(&pointer, qh, ()));
            state.pointer = Some(pointer);
        }
        if !has.contains(wl_seat::Capability::Keyboard) {
            if let Some(keyboard) = state.keyboard.take() {
                keyboard.release();
                state.keys.release_all();
            }
        } else if state.keyboard.is_none() {
            state.keyboard = Some(state.seat.get_keyboard(qh, ()));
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
        match event {
            wl_surface::Event::Enter { output } => state.shown_on.push(output),
            wl_surface::Event::Leave { output } => state.shown_on.retain(|on| *on != output),
            _ => return,
        }
        state.needs_draw = true;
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
        let mut outputs = state.outputs.iter_mut();
        let Some(known) = outputs.find(|known| known.output == *output) else {
            return;
        };
        match event {
            wl_output::Event::Scale { factor } => known.scale = factor.max(1) as u32,
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => known.size = (width, height),
            wl_output::Event::Geometry {
                transform: WEnum::Value(transform),
                ..
            } => {
                use wl_output::Transform::{Flipped270, Flipped90, _270, _90};
                known.is_turned = [_90, _270, Flipped90, Flipped270].contains(&transform);
            }
            _ => return,
        }
        state.needs_update = true;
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
        }
    }
}

impl Dispatch<WlCallback, Wake> for State {
    fn event(
        _: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        _: &Wake,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // The main loop looks for news whenever it is awake.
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
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            if interface == WlOutput::interface().name {
                let output = registry.bind(name, version.min(4), qh, ());
                state.outputs.push(Output::new(output));
            }
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            state.windows.push((toplevel, String::new()));
        }
    }

    event_created_child!(State, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        window: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_foreign_toplevel_handle_v1::Event::AppId { app_id } => {
                let mut windows = state.windows.iter_mut();
                if let Some((_, known)) = windows.find(|(known, _)| known == window) {
                    *known = app_id;
                }
            }
            ext_foreign_toplevel_handle_v1::Event::Closed => {
                state.windows.retain(|(known, _)| known != window);
                window.destroy();
            }
            // Titles can change all the time, and do not matter here.
            _ => return,
        }
        let mut open: Vec<String> = Vec::new();
        for (_, app_id) in &state.windows {
            if !app_id.is_empty() && !open.contains(app_id) {
                open.push(app_id.clone());
            }
        }
        if state.about.open != open {
            state.about.open = open;
            state.needs_update = true;
        }
    }
}

delegate_noop!(State: WlCompositor);
delegate_noop!(State: ZwpTextInputManagerV3);
delegate_noop!(State: WlRegion);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: WpCursorShapeManagerV1);
delegate_noop!(State: WpCursorShapeDeviceV1);
