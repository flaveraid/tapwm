//! The connection to the compositor: a bar for each screen, fingers and the mouse, and waiting
//! for whatever comes next.

use std::{
    collections::HashMap,
    error::Error,
    io::ErrorKind,
    os::fd::OwnedFd,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use rustix::{
    event::{poll, PollFd, PollFlags, Timespec},
    fs::inotify::{self, WatchFlags},
    io::Errno,
};
use tapdraw::App;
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
        wl_shm::WlShm,
        wl_shm_pool::WlShmPool,
        wl_subcompositor::WlSubcompositor,
        wl_subsurface::WlSubsurface,
        wl_surface::WlSurface,
        wl_touch::{self, WlTouch},
    },
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::{self, Capability, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
};
use wayland_protocols::wp::{
    text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::ZwlrLayerShellV1,
    zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};

use crate::{
    airplane,
    backend::{BarBackend, Capabilities},
    bubble::Bubble,
    clock::Clock,
    config::Config,
    draw::Labels,
    home::{HomeStore, Pins},
    keys::Keys,
    launch::Recent,
    map::{Strip, Window},
    memory,
    notices::{Board, Notices},
    page::Page,
    panel::{Panel, Pick, Plan, WasOn},
    popup::Anchor,
    progress::{Reports, Tasks},
    radios::{Around, Radios},
    system::{Levels, Sources, System},
    tray::{self, Entry, Item, Tray, Update},
    view::{Ask, Part, View, MOUSE},
    weather,
};

/// The fonts are forgotten after nothing happened for this long.
const LABELS_REST: Duration = Duration::from_secs(5);
/// How long a menu waits for what the app puts in it.
const MENU_WAIT: Duration = Duration::from_millis(700);

/// What the compositor offers.
pub struct Globals {
    pub compositor: WlCompositor,
    pub subcompositor: WlSubcompositor,
    pub shm: WlShm,
    pub layer_shell: ZwlrLayerShellV1,
    pub viewporter: WpViewporter,
    /// Blurs what is behind something.
    pub effects: Option<ExtBackgroundEffectManagerV1>,
}

pub struct State {
    globals: Globals,
    bar_backend: Backend,
    seat: WlSeat,
    /// A keyboard, real or not.
    has_keys: bool,
    text_manager: Option<ZwpTextInputManagerV3>,
    touch: Option<WlTouch>,
    pointer: Option<WlPointer>,
    views: Vec<View>,
    /// Which bar each finger is on.
    fingers: HashMap<i32, (u32, Part)>,
    /// The bar that the mouse is on, or was on when a button was pressed.
    mouse_on: Option<(u32, Part)>,
    mouse_at: (f64, f64),
    clock: Option<Clock>,
    tray: Option<Tray>,
    /// The display of X11 apps, once there are some.
    x11: Option<String>,
    items: Vec<Item>,
    /// Those on the bar.
    tray_pins: tray::Pins,
    waiting: Option<Waiting>,
    /// The tray icon that was clicked last.
    clicked: Option<Clicked>,
    panel: Option<Panel>,
    /// Active compositor-driven continuous gesture, if any.
    active_gesture: Option<(u32, tapwm::GestureKind)>,
    notices: Option<Notices>,
    board: Board,
    bubble: Option<Bubble>,
    reports: Option<Reports>,
    tasks: Tasks,
    pages: Vec<Page>,
    apps: Option<Installed>,
    recent: Recent,
    /// Pinned apps/pairs/groups, Home widget layout, All apps groups, and weather state.
    pins: Pins,
    home_store: HomeStore,
    weather: weather::Fetcher,
    /// Two apps that are to share a page as soon as both have a window.
    pairing: Option<Pairing>,
    keys: Keys,
    typing: Typing,
    /// Only there along with the panel.
    system: Option<System>,
    /// As they were when the panel was last open.
    levels: Option<Levels>,
    /// The monitor that the slider was for.
    pick: Pick,
    /// What airplane mode turned off, while it is on.
    airplane: Option<WasOn>,
    /// The same for networks and devices.
    radios: Option<Radios>,
    around: Around,
    known_radios: bool,
    sources: Sources,
    config: Config,
    /// tapwm can blur what is behind something.
    has_blur: bool,
    labels: Labels,
    /// When the labels were last needed.
    busy: Duration,
    /// There is memory to free after a while.
    is_untidy: bool,
    started: Instant,
}

/// The installed apps, and what tells whether these are still all.
type Installed = (Vec<Option<SystemTime>>, Rc<Vec<App>>);

/// A menu that opens as soon as its app has told what is in it.
struct Waiting {
    view: u32,
    window: Option<u32>,
    anchor: Anchor,
    key: String,
    /// Then it opens without that.
    until: Duration,
}

/// The last click on a tray icon.
struct Clicked {
    view: u32,
    key: String,
    anchor: Anchor,
    /// The windows that there were, as in `panel::windows`.
    windows: Vec<(u32, Vec<u32>)>,
}

/// The settings files, and what tells that they changed.
struct Files {
    path: PathBuf,
    changes: Option<OwnedFd>,
}

impl Files {
    fn new(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            changes: Self::watch(path)
                .inspect_err(|err| {
                    eprintln!("tap-shell: cannot follow changes to the settings: {err}");
                })
                .ok(),
        }
    }

    /// Watch the directory, because programs often replace a file and not only its contents.
    fn watch(path: &Path) -> std::io::Result<OwnedFd> {
        let dir = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir)?;
        let flags = inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC;
        let changes = inotify::init(flags)?;
        let what = WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::DELETE;
        inotify::add_watch(&changes, dir, what)?;
        Ok(changes)
    }

    /// Whether anything changed since the last call.
    fn changed(&self) -> bool {
        let mut any = false;
        let mut bytes = [0; 4096];
        while let Some(changes) = &self.changes {
            match rustix::io::read(changes, &mut bytes) {
                Ok(length) if length > 0 => any = true,
                Err(Errno::INTR) => {}
                _ => break,
            }
        }
        any
    }
}

fn load(path: Option<&Path>) -> Config {
    let (config, problems) = Config::load(path);
    for problem in problems {
        eprintln!("tap-shell: {problem}");
    }
    config
}

/// Show the bar until tapwm goes away. The settings are in the file at `path`.
pub fn run(
    connection: &Connection,
    path: Option<&Path>,
    sources: Sources,
) -> Result<(), Box<dyn Error>> {
    let files = path.map(Files::new);
    let config = load(path);
    let (list, mut queue) = registry_queue_init::<State>(connection)?;
    let qh = queue.handle();
    let missing =
        |what: &'static str| move |err| format!("this compositor does not offer {what} ({err})");
    let globals = Globals {
        compositor: list.bind(&qh, 4..=4, ()).map_err(missing("surfaces"))?,
        subcompositor: list
            .bind(&qh, 1..=1, ())
            .map_err(missing("surfaces on others"))?,
        shm: list
            .bind(&qh, 1..=1, ())
            .map_err(missing("shared memory"))?,
        layer_shell: list
            .bind(&qh, 4..=4, ())
            .map_err(missing("the layer-shell protocol"))?,
        viewporter: list
            .bind(&qh, 1..=1, ())
            .map_err(missing("the viewporter protocol"))?,
        effects: list.bind(&qh, 1..=1, ()).ok(),
    };
    let seat: WlSeat = list.bind(&qh, 5..=5, ()).map_err(missing("a seat"))?;
    let bar_backend = match TapwmBackend::bind(&list, &qh) {
        Ok(tapwm) => Backend::Tapwm(tapwm),
        Err(_) => Backend::Standard(Box::new(StandardBackend::bind(&list, seat.clone(), &qh))),
    };
    let mut state = State {
        globals,
        bar_backend,
        seat,
        has_keys: false,
        // With version 2, tapwm leaves it to the bar to say when to show the on-screen keyboard.
        text_manager: list.bind(&qh, 1..=2, ()).ok(),
        touch: None,
        pointer: None,
        views: Vec::new(),
        fingers: HashMap::new(),
        mouse_on: None,
        mouse_at: (0.0, 0.0),
        clock: None,
        tray: None,
        x11: None,
        items: Vec::new(),
        tray_pins: tray::Pins::load(sources.tray.clone()),
        waiting: None,
        clicked: None,
        panel: None,
        active_gesture: None,
        notices: None,
        board: Board::default(),
        bubble: None,
        reports: None,
        tasks: Tasks::default(),
        pages: Vec::new(),
        apps: None,
        recent: Recent::load(sources.recent.clone()),
        pins: Pins::load(sources.pinned.clone()),
        home_store: HomeStore::load(sources.home.clone()),
        weather: weather::Fetcher::default(),
        pairing: None,
        keys: Keys::default(),
        typing: Typing::default(),
        system: None,
        levels: None,
        radios: None,
        around: Around::default(),
        pick: Pick::default(),
        airplane: airplane::load(sources.airplane.as_deref()),
        known_radios: false,
        labels: Labels::new(&config, &sources.apps),
        sources,
        config,
        has_blur: false,
        busy: Duration::ZERO,
        is_untidy: false,
        started: Instant::now(),
    };
    if state.config.tray {
        state.tray = Tray::start(state.sources.session_bus.as_deref())
            .inspect_err(|err| eprintln!("tap-shell: there are no tray icons: {err}"))
            .ok();
        if !state.bar_backend.capabilities().lazy_x11 {
            let display = std::env::var("DISPLAY").ok().filter(|d| !d.is_empty());
            if let Some(display) = display {
                state.x11 = Some(display.clone());
                if let Some(tray) = &mut state.tray {
                    tray.set_x11(Some(display), state.config.colors.text);
                }
            }
        }
    }
    if state.config.notifications {
        let sources = &state.sources;
        state.notices = Notices::start(sources.session_bus.as_deref(), sources.others)
            .inspect_err(|err| eprintln!("tap-shell: there are no notifications: {err}"))
            .ok();
    }
    state.start_progress();
    let outputs = list.contents().clone_list();
    for global in outputs {
        if global.interface == WlOutput::interface().name {
            state.add_output(list.registry(), global.name, global.version, &qh);
        }
    }

    loop {
        let pass = tap_profile::pass();
        let events = tap_profile::span("events");
        queue.dispatch_pending(&mut state)?;
        drop(events);
        if files.as_ref().is_some_and(Files::changed) {
            state.reload(files.as_ref().map(|files| files.path.as_path()), &qh);
        }
        let now = state.now();
        state.update_clock();
        state.update_weather(now);
        state.update_tray(now, &qh)?;
        state.update_notes(now, &qh)?;
        state.update_progress();
        state.update_panel(now, &qh)?;
        state.repeat_keys(now, &qh);
        state.update_pages(now, &qh)?;
        for view in &mut state.views {
            view.wait(now, &state.config);
            view.draw(now, &state.config, &mut state.labels, &state.globals, &qh)?;
            view.update_wallpaper(&state.globals, &qh)?;
        }
        let timeout = state.rest(now);
        let is_sent = is_done(queue.flush())?;
        let Some(reading) = queue.prepare_read() else {
            continue;
        };
        let connection = reading.connection_fd();
        let mut news = PollFlags::IN;
        news.set(PollFlags::OUT, !is_sent);
        let mut waiting = vec![PollFd::new(&connection, news)];
        if let Some(changes) = files.as_ref().and_then(|files| files.changes.as_ref()) {
            waiting.push(PollFd::new(changes, PollFlags::IN));
        }
        if let Some(clock) = &state.clock {
            let news = |fd| PollFd::from_borrowed_fd(fd, PollFlags::IN);
            waiting.extend(clock.fds().map(news));
        }
        if let Some(tray) = &state.tray {
            let news = |fd| PollFd::from_borrowed_fd(fd, PollFlags::IN);
            waiting.extend(tray.fds().map(news));
        }
        if let Some(notices) = &state.notices {
            waiting.push(PollFd::new(notices, PollFlags::IN));
        }
        if let Some(reports) = &state.reports {
            waiting.push(PollFd::new(reports, PollFlags::IN));
        }
        if let Some(system) = &state.system {
            waiting.push(PollFd::new(system, PollFlags::IN));
        }
        if let Some(radios) = &state.radios {
            waiting.push(PollFd::new(radios, PollFlags::IN));
        }
        if let Some(fd) = state.weather.fd() {
            waiting.push(PollFd::from_borrowed_fd(fd, PollFlags::IN));
        }
        let news = |fd| PollFd::from_borrowed_fd(fd, PollFlags::IN);
        let pictures = state.views.iter().filter_map(View::wallpaper_fd);
        waiting.extend(pictures.map(news));
        let timeout = timeout.map(|time| Timespec {
            tv_sec: time.as_secs() as i64,
            tv_nsec: i64::from(time.subsec_nanos()),
        });
        drop(pass);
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
    }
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

/// The tray icons of the app that a window is from.
fn items_of<'a>(items: &'a [Item], window: &'a Window) -> impl Iterator<Item = &'a Item> {
    let is_own = |item: &&Item| item.owner.has_window(&window.app_id, window.process);
    items.iter().filter(is_own)
}

mod notes;
mod pages;
mod panel;
mod progress;
mod standard;
mod tapwm;

use pages::{is_page, Pairing, Typing};
use standard::StandardBackend;
use tapwm::TapwmBackend;

enum Backend {
    Tapwm(TapwmBackend),
    Standard(Box<StandardBackend>),
}

impl Backend {
    fn capabilities(&self) -> Capabilities {
        match self {
            Self::Tapwm(_) => TapwmBackend::capabilities(),
            Self::Standard(standard) => standard.capabilities(),
        }
    }

    fn create_bar(
        &self,
        surface: &WlSurface,
        id: u32,
        qh: &QueueHandle<State>,
    ) -> Box<dyn BarBackend> {
        match self {
            Self::Tapwm(tapwm) => tapwm.create_bar(surface, id, qh),
            Self::Standard(standard) => standard.create_bar(surface),
        }
    }
}

/// `~/` is the home folder.
fn expand_home(path: &str) -> String {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest).to_string_lossy().into_owned(),
        _ => path.to_string(),
    }
}

fn is_panel(part: Part) -> bool {
    matches!(part, Part::Panel | Part::PanelCover)
}

impl State {
    fn now(&self) -> Duration {
        self.started.elapsed()
    }

    fn standard(&self) -> Option<&StandardBackend> {
        match &self.bar_backend {
            Backend::Standard(standard) => Some(standard),
            Backend::Tapwm(_) => None,
        }
    }

    fn standard_mut(&mut self) -> Option<&mut StandardBackend> {
        match &mut self.bar_backend {
            Backend::Standard(standard) => Some(standard),
            Backend::Tapwm(_) => None,
        }
    }

    fn sync_standard_views(&mut self) {
        let Some(standard) = self.standard() else {
            return;
        };
        let keyboard = self.has_keys;
        let updates: Vec<(u32, Strip, Vec<Window>)> = self
            .views
            .iter()
            .filter_map(|view| {
                let strip = standard.build_strip(view.id, &view.output, view.screen().0, keyboard);
                let unchanged = strip.windows.len() == view.strip.windows.len()
                    && strip.windows.iter().zip(&view.strip.windows).all(|(a, b)| {
                        (a.id, a.page, &a.app_id, &a.title) == (b.id, b.page, &b.app_id, &b.title)
                    })
                    && strip.focus == view.strip.focus
                    && strip.active == view.strip.active
                    && strip.page_width == view.strip.page_width
                    && strip.height == view.strip.height
                    && strip.below == view.strip.below
                    && strip.keyboard == view.strip.keyboard;
                if unchanged {
                    return None;
                }
                Some((view.id, strip, view.strip.windows.clone()))
            })
            .collect();
        if !updates.is_empty() {
            let mut all_before = Vec::new();
            for (id, mut strip, before) in updates {
                all_before.extend(before);
                if let Some(view) = self.view(id) {
                    let position = strip.position;
                    let windows = std::mem::take(&mut strip.windows);
                    for window in windows {
                        view.window_listed(window);
                    }
                    view.strip_changed(strip);
                    view.moved(position);
                }
            }
            self.windows_changed(&all_before);
            if self.pages.is_empty() {
                let strips = self.views.iter().map(|view| &view.strip);
                self.labels.keep(strips);
            }
        }
        self.mark_windows();
    }

    fn apply_wallpaper(&mut self, qh: &QueueHandle<Self>) {
        if self.bar_backend.capabilities().wallpaper_handoff {
            return;
        }
        let path = expand_home(&self.config.wallpaper);
        for view in &mut self.views {
            view.set_wallpaper(&path, &self.globals, qh);
        }
    }

    fn add_output(&mut self, registry: &WlRegistry, id: u32, version: u32, qh: &QueueHandle<Self>) {
        let output: WlOutput = registry.bind(id, version.min(4), qh, id);
        let output_for_backend = output.clone();
        let backend = &self.bar_backend;
        let mut view = View::new(id, output, &self.globals, qh, |surface| {
            backend.create_bar(surface, id, qh)
        });
        if !self.bar_backend.capabilities().wallpaper_handoff && !self.config.wallpaper.is_empty() {
            view.set_wallpaper(&expand_home(&self.config.wallpaper), &self.globals, qh);
        }
        self.views.push(view);
        if let Some(standard) = self.standard_mut() {
            standard.add_output(id, &output_for_backend, qh);
        }
        self.sync_standard_views();
    }

    fn view(&mut self, id: u32) -> Option<&mut View> {
        self.views.iter_mut().find(|view| view.id == id)
    }

    fn remove_view(&mut self, id: u32) {
        if let Some(standard) = self.standard_mut() {
            standard.remove_output(id);
        }
        self.fingers.retain(|_, (view, _)| *view != id);
        self.mouse_on = self.mouse_on.filter(|(view, _)| *view != id);
        if self.active_gesture.is_some_and(|(view, _)| view == id) {
            self.active_gesture = None;
        }
        if self.panel.as_ref().is_some_and(|panel| panel.view == id) {
            self.drop_panel();
        }
        if self.bubble.as_ref().is_some_and(|bubble| bubble.view == id) {
            self.drop_bubble();
        }
        self.drop_pages(|page| page.view == id);
        if let Some(index) = self.views.iter().position(|view| view.id == id) {
            self.views.remove(index).destroy();
        }
    }

    fn reload(&mut self, path: Option<&Path>, qh: &QueueHandle<Self>) {
        let config = load(path);
        if config == self.config {
            return;
        }
        let previous = std::mem::replace(&mut self.config, config);
        if self.config.progress != previous.progress {
            self.start_progress();
            self.mark_windows();
        }
        if self.config.wallpaper != previous.wallpaper {
            self.apply_wallpaper(qh);
        }
        self.clock = None;
        self.restyle();
    }

    /// Paint everything anew.
    fn restyle(&mut self) {
        self.labels = Labels::new(&self.config, &self.sources.apps);
        self.labels.is_blurred = self.has_blur && self.config.blur;
        for view in &mut self.views {
            view.restyle();
        }
        if let Some(panel) = &mut self.panel {
            panel.redraw();
        }
        for page in &mut self.pages {
            page.restyle();
        }
    }

    /// Keep the time while it shows somewhere.
    fn update_clock(&mut self) {
        let config = &self.config;
        let is_shown = |view: &View| config.has_clock(view.is_desktop(config));
        let is_on_page = self.pages.iter().any(|page| {
            !page.finder.is_over && page.home.as_ref().is_some_and(|h| h.layout.has_clock())
        });
        if self.panel.is_none() && !is_on_page && !self.views.iter().any(is_shown) {
            self.clock = None;
        } else if self.clock.is_none() {
            self.clock = Clock::start(config.hours, &self.sources.batteries)
                .inspect_err(|err| eprintln!("tap-shell: there is no clock: {err}"))
                .ok();
        } else if let Some(clock) = &mut self.clock {
            clock.update();
        }
        for view in &mut self.views {
            let now = self.clock.as_ref().filter(|_| is_shown(view));
            view.set_now(now.map(|clock| clock.now.clone()));
        }
    }

    fn has_weather_widget(&self) -> bool {
        self.home_store.layout.has_weather()
            && self
                .pages
                .iter()
                .any(|page| !page.finder.is_over && page.home.is_some())
    }

    /// Fetch and update weather while a Weather widget is active on Home.
    fn update_weather(&mut self, now: Duration) {
        if !self.has_weather_widget() {
            self.weather.stop();
            return;
        }
        self.weather.update(
            now,
            self.sources.weather.as_deref(),
            &self.config.weather_location,
            self.config.weather_unit,
        );
    }

    /// Take what is new in the tray, and do what the bars want from it.
    fn update_tray(&mut self, now: Duration, qh: &QueueHandle<Self>) -> Result<(), Box<dyn Error>> {
        for update in self.tray.as_mut().map(Tray::updates).unwrap_or_default() {
            match update {
                Update::Items(items) => {
                    self.items = items;
                    self.mark_windows();
                }
                Update::Menu(key, entries) => self.menu_changed(&key, entries, qh)?,
                Update::WantsMenu(key) => {
                    if let Some(clicked) = self.clicked.take_if(|clicked| clicked.key == key) {
                        let to = (None, clicked.anchor);
                        self.menu_wanted(clicked.view, to, Some(key), now, qh)?;
                    }
                }
            }
        }
        let mut asks = Vec::new();
        for view in &mut self.views {
            asks.extend(view.asks.drain(..).map(|ask| (view.id, ask)));
        }
        for (view, ask) in asks {
            match ask {
                Ask::Menu(window, anchor) => {
                    let key = self.tray_icon_of(view, window);
                    self.menu_wanted(view, (Some(window), anchor), key, now, qh)?;
                    continue;
                }
                Ask::Panel => {
                    self.toggle_panel(view, panel::Opener::Clock, now, qh);
                    continue;
                }
                Ask::PinPair(window) => {
                    self.pin_pair(view, window);
                    continue;
                }
                Ask::TrayMenu(key, anchor) => {
                    self.menu_wanted(view, (None, anchor), Some(key), now, qh)?;
                    continue;
                }
                Ask::Activate(key, anchor) => {
                    self.click(view, key, anchor);
                    continue;
                }
                Ask::PinTray(key) => {
                    if let Some(item) = self.items.iter().find(|item| item.key == key) {
                        self.tray_pins.flip(item);
                        self.mark_windows();
                    }
                    continue;
                }
                Ask::Search => {
                    self.toggle_search(view, true, qh);
                    continue;
                }
                _ => {}
            }
            let is_open = self.waiting.is_some() || self.views.iter().any(|v| v.popup.is_some());
            let Some(tray) = &self.tray else { continue };
            match ask {
                Ask::Choose(key, entry) => {
                    tray.choose(&key, entry);
                    if let Some(panel) = &mut self.panel {
                        panel.close();
                    }
                }
                Ask::Prepare(key, entry) => tray.prepare(&key, entry),
                Ask::Closed if !is_open => tray.close_menu(),
                _ => {}
            }
        }
        if let Some(late) = self.waiting.take_if(|waiting| now >= waiting.until) {
            let to = (late.window, late.anchor);
            self.open_popup(late.view, to, Some(late.key), Vec::new(), qh)?;
        }
        Ok(())
    }

    /// Click on a tray icon. `anchor` is for its menu, in case that it has nothing else.
    fn click(&mut self, view: u32, key: String, anchor: Anchor) {
        if let Some(tray) = &self.tray {
            tray.activate(&key);
            self.clicked = Some(Clicked {
                view,
                key,
                anchor,
                windows: panel::windows(&self.views),
            });
        }
    }

    /// Open the menu of a window or of a tray icon, or ask its app for what is in it first.
    fn menu_wanted(
        &mut self,
        id: u32,
        to: (Option<u32>, Anchor),
        key: Option<String>,
        now: Duration,
        qh: &QueueHandle<Self>,
    ) -> Result<(), Box<dyn Error>> {
        self.waiting = None;
        for view in &mut self.views {
            view.close_popup();
        }
        let (Some(key), Some(tray)) = (key, &self.tray) else {
            return self.open_popup(id, to, None, Vec::new(), qh);
        };
        tray.open_menu(&key);
        self.waiting = Some(Waiting {
            view: id,
            window: to.0,
            anchor: to.1,
            key,
            until: now + MENU_WAIT,
        });
        Ok(())
    }

    fn open_popup(
        &mut self,
        view: u32,
        to: (Option<u32>, Anchor),
        key: Option<String>,
        entries: Vec<Entry>,
        qh: &QueueHandle<Self>,
    ) -> Result<(), Box<dyn Error>> {
        let view = self.views.iter_mut().find(|known| known.id == view);
        let item = self
            .items
            .iter()
            .find(|item| Some(&item.key) == key.as_ref());
        let is_pinned = item.map(|item| self.tray_pins.has(item));
        let offers = (self.config.search, is_pinned);
        view.map_or(Ok(()), |view| {
            view.open_popup(to, key, entries, offers, &self.globals, qh)
        })
    }

    /// An app has told what is in its menu, or that there is nothing any more.
    fn menu_changed(
        &mut self,
        key: &str,
        entries: Option<Vec<Entry>>,
        qh: &QueueHandle<Self>,
    ) -> Result<(), Box<dyn Error>> {
        let entries = entries.unwrap_or_default();
        if let Some(waiting) = self.waiting.take_if(|waiting| waiting.key == key) {
            let to = (waiting.window, waiting.anchor);
            return self.open_popup(waiting.view, to, Some(waiting.key), entries, qh);
        }
        let mut popups = self.views.iter_mut().filter_map(|view| view.popup.as_mut());
        if let Some(popup) = popups.find(|popup| popup.key.as_deref() == Some(key)) {
            popup.sheet.set_entries(entries);
            popup.resized();
        }
        Ok(())
    }

    /// The tray icon that belongs to a window, with a menu if there is such a one.
    fn tray_icon_of(&self, view: u32, window: u32) -> Option<String> {
        let view = self.views.iter().find(|known| known.id == view)?;
        let window = view.strip.windows.iter().find(|w| w.id == window)?;
        let own = items_of(&self.items, window);
        own.max_by_key(|item| item.has_menu)
            .map(|item| item.key.clone())
    }

    /// Show on the bars what is new about the apps of the windows.
    fn mark_windows(&mut self) {
        let windows: Vec<_> = self.views.iter().flat_map(|v| v.strip.in_use()).collect();
        self.tasks.settle(&windows);
        for view in &mut self.views {
            view.set_tray(self.tray_pins.shown(&self.items));
            view.mark_windows(|window| {
                let own = || items_of(&self.items, window);
                let wants = |item: &Item| item.status == tray::Status::NeedsAttention;
                let urgent = match &self.bar_backend {
                    Backend::Standard(standard) => standard.is_urgent(window.id),
                    Backend::Tapwm(_) => false,
                };
                let is_wanted = urgent
                    || own().any(wants)
                    || self.board.has_new(window)
                    || self.tasks.has_ended(window.id);
                (own().next().is_some(), is_wanted, self.tasks.of(window.id))
            });
        }
    }

    /// How long nothing will happen by itself, or `None` for as long as it takes.
    fn rest(&mut self, now: Duration) -> Option<Duration> {
        let mut deadlines: Vec<_> = self
            .views
            .iter()
            .filter_map(|view| view.deadline(&self.config))
            .collect();
        deadlines.extend(self.panel.as_ref().and_then(Panel::deadline));
        deadlines.extend(self.bubble.as_ref().and_then(Bubble::deadline));
        deadlines.extend(self.keys.deadline());
        deadlines.extend(self.pages.iter().filter_map(Page::deadline));
        if self.has_weather_widget() {
            deadlines.extend(self.weather.deadline());
        }
        let is_page_new = |page: &Page| page.card.needs_draw || page.is_moving();
        let is_over =
            self.panel.is_some() || self.bubble.is_some() || self.pages.iter().any(is_page_new);
        if is_over || self.views.iter().any(|view| !view.is_quiet()) {
            self.busy = now;
        }
        deadlines.extend(self.waiting.as_ref().map(|waiting| waiting.until));
        self.is_untidy |= self.labels.is_awake() || self.pages.iter().any(Page::has_canvas);
        if self.is_untidy {
            let rest = self.busy + LABELS_REST;
            if now >= rest {
                self.is_untidy = false;
                self.labels.rest(&self.tray_pins.shown(&self.items));
                self.pages.iter_mut().for_each(|page| page.rest());
                memory::give_back();
            } else {
                deadlines.push(rest);
            }
        }
        let next = deadlines.into_iter().min()?;
        // Rounded up, so that the time has really come then.
        Some(next.saturating_sub(now) + Duration::from_millis(1))
    }

    /// The bar and its part that a surface belongs to.
    fn find(&self, surface: &WlSurface) -> Option<(u32, Part)> {
        if let Some(panel) = &self.panel {
            if let Some(part) = panel.part(surface) {
                return Some((panel.view, part));
            }
        }
        if let Some(bubble) = self.bubble.as_ref().filter(|bubble| bubble.is_on(surface)) {
            return Some((bubble.view, Part::Bubble));
        }
        if let Some(page) = self.pages.iter().find(|page| page.card.surface == *surface) {
            return Some((page.view, page.part()));
        }
        self.views
            .iter()
            .find_map(|view| Some((view.id, view.part(surface)?)))
    }

    /// The mouse is here on the surface that it is on, or leaves that.
    fn mouse_moved(&mut self, pos: Option<(f64, f64)>, now: Duration, config: &Config) {
        self.mouse_at = pos.unwrap_or(self.mouse_at);
        let Some((view, part)) = self.mouse_on else {
            return;
        };
        match (part, self.view(view)) {
            (Part::Bar, Some(view)) => view.mouse_moved(pos, now, config),
            (Part::Menu, Some(view)) => view.mouse_on_menu(pos.map(|pos| pos.1)),
            _ => {}
        }
        match (part, &mut self.panel, &mut self.bubble) {
            (Part::Panel, Some(panel), _) => {
                let acts = panel.plan.point(pos);
                panel.follow(acts);
            }
            (Part::Bubble, _, Some(bubble)) => bubble.is_pointed = pos.is_some(),
            _ => {}
        }
        if let Some(page) = self.page(view, part) {
            let acts = page.point(pos);
            page.card.needs_draw |= !acts.is_empty();
        }
    }

    fn cancel_touches(&mut self) {
        self.fingers.clear();
        if let Some(panel) = &mut self.panel {
            let acts = panel.plan.cancel();
            panel.follow(acts);
        }
        if let Some(bubble) = &mut self.bubble {
            bubble.cancel();
        }
        for page in &mut self.pages {
            let view = self.views.iter().find(|view| view.id == page.view);
            for act in page.cancel() {
                view.iter().for_each(|view| view.drag_strip(&act));
            }
            page.card.needs_draw = true;
        }
        for view in &mut self.views {
            view.cancel(&self.config);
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
        qh: &QueueHandle<Self>,
    ) {
        let now = state.now();
        let config = state.config.clone();
        match event {
            wl_touch::Event::Down {
                time,
                surface,
                id,
                x,
                y,
                ..
            } => {
                let Some((view, part)) = state.find(&surface) else {
                    return;
                };
                state.fingers.insert(id, (view, part));
                if let (Part::Bubble, Some(bubble)) = (part, &mut state.bubble) {
                    return bubble.down(id, (x, y));
                }
                if is_panel(part) {
                    let down = |plan: &mut Plan| plan.down(id, (x, y), time.into(), now);
                    return state.on_panel(part, now, qh, down);
                }
                if is_page(part) {
                    let down = |page: &mut Page| page.down(id, (x, y), time.into(), now);
                    return state.on_page(view, part, qh, down);
                }
                if let Some(view) = state.view(view) {
                    view.down(part, id, (x, y), time.into(), now, &config);
                }
            }
            wl_touch::Event::Motion { time, id, x, y } => {
                if let Some((view, part)) = state.fingers.get(&id).copied() {
                    if let (Part::Bubble, Some(bubble)) = (part, &mut state.bubble) {
                        return bubble.motion(id, (x, y));
                    }
                    if part == Part::Panel {
                        let motion = |plan: &mut Plan| plan.motion(id, (x, y), time.into());
                        return state.on_panel(part, now, qh, motion);
                    }
                    if is_page(part) {
                        let motion = |page: &mut Page| page.motion(id, (x, y), time.into());
                        return state.on_page(view, part, qh, motion);
                    }
                    if let Some(view) = state.view(view) {
                        view.motion(part, id, (x, y), time.into(), now, &config);
                    }
                }
            }
            wl_touch::Event::Up { time, id, .. } => {
                if let Some((view, part)) = state.fingers.remove(&id) {
                    if part == Part::Bubble {
                        let act = state.bubble.as_mut().and_then(|bubble| bubble.up(id));
                        return state.bubble_used(act);
                    }
                    if part == Part::Panel {
                        return state.on_panel(part, now, qh, |plan| plan.up(id, time.into()));
                    }
                    if is_page(part) {
                        return state.on_page(view, part, qh, |page| page.up(id, time.into()));
                    }
                    if let Some(view) = state.view(view) {
                        view.up(part, id, time.into(), now, &config);
                    }
                }
            }
            wl_touch::Event::Cancel => state.cancel_touches(),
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
        qh: &QueueHandle<Self>,
    ) {
        /// From linux/input-event-codes.h.
        const LEFT_BUTTON: u32 = 0x110;
        const RIGHT_BUTTON: u32 = 0x111;
        const MIDDLE_BUTTON: u32 = 0x112;
        let now = state.now();
        let config = state.config.clone();
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                state.mouse_on = state.find(&surface);
                state.mouse_moved(Some((surface_x, surface_y)), now, &config);
            }
            wl_pointer::Event::Leave { .. } => {
                state.mouse_moved(None, now, &config);
                state.mouse_on = None;
            }
            wl_pointer::Event::Motion {
                time,
                surface_x,
                surface_y,
            } => {
                let pos = (surface_x, surface_y);
                state.mouse_moved(Some(pos), now, &config);
                if let (Some((_, Part::Bubble)), Some(bubble)) = (state.mouse_on, &mut state.bubble)
                {
                    return bubble.motion(MOUSE, pos);
                }
                if let Some((_, part @ Part::Panel)) = state.mouse_on {
                    let motion = |plan: &mut Plan| plan.motion(MOUSE, pos, time.into());
                    return state.on_panel(part, now, qh, motion);
                }
                if let Some((view, part)) = state.mouse_on.filter(|(_, part)| is_page(*part)) {
                    let motion = |page: &mut Page| page.motion(MOUSE, pos, time.into());
                    return state.on_page(view, part, qh, motion);
                }
                // On the covers, the mouse does not move anything.
                let Some((view, part @ (Part::Bar | Part::Menu))) = state.mouse_on else {
                    return;
                };
                if let Some(view) = state.view(view) {
                    view.motion(part, MOUSE, pos, time.into(), now, &config);
                }
            }
            wl_pointer::Event::Button {
                time,
                button,
                state: is_down,
                ..
            } => {
                let pressed = is_down == WEnum::Value(wl_pointer::ButtonState::Pressed);
                let (pos, at) = (state.mouse_at, time.into());
                let Some((view, part)) = state.mouse_on else {
                    return;
                };
                if let (Part::Bubble, Some(bubble)) = (part, &mut state.bubble) {
                    match (button, pressed) {
                        (LEFT_BUTTON, true) => bubble.down(MOUSE, pos),
                        (LEFT_BUTTON, false) => {
                            let act = bubble.up(MOUSE);
                            state.bubble_used(act);
                        }
                        (_, true) => bubble.close(),
                        _ => {}
                    }
                    return;
                }
                if is_panel(part) {
                    let what = |plan: &mut Plan| match (button, pressed) {
                        (LEFT_BUTTON, true) => plan.down(MOUSE, pos, at, now),
                        (LEFT_BUTTON, false) => plan.up(MOUSE, at),
                        (RIGHT_BUTTON, true) => plan.second_button(),
                        (MIDDLE_BUTTON, true) => plan.middle_button(),
                        _ => Vec::new(),
                    };
                    if part == Part::Panel || pressed {
                        state.on_panel(part, now, qh, what);
                    }
                    return;
                }
                if is_page(part) {
                    let what = |page: &mut Page| match (button, pressed) {
                        (LEFT_BUTTON, true) => page.down(MOUSE, pos, at, now),
                        (LEFT_BUTTON, false) => page.up(MOUSE, at),
                        (RIGHT_BUTTON, true) => page.second_button(pos),
                        _ => Vec::new(),
                    };
                    return state.on_page(view, part, qh, what);
                }
                let Some(view) = state.view(view) else { return };
                match (part, button) {
                    (Part::Bar, LEFT_BUTTON) => view.mouse_button(pressed, at, now, &config),
                    (Part::Bar, RIGHT_BUTTON) if pressed => view.second_button(&config),
                    (Part::Menu, LEFT_BUTTON) if pressed => {
                        view.down(part, MOUSE, pos, at, now, &config);
                    }
                    (Part::Menu, LEFT_BUTTON) => view.up(part, MOUSE, at, now, &config),
                    (Part::MenuCover, _) if pressed => view.close_popup(),
                    _ => {}
                }
            }
            wl_pointer::Event::Axis { value, axis, .. } => {
                let Some((view, part)) = state.mouse_on else {
                    return;
                };
                if is_page(part) {
                    let pos = state.mouse_at;
                    return state.on_page(view, part, qh, |page| page.wheel(value, pos));
                }
                match (part, state.view(view)) {
                    (Part::Bar, Some(view)) => view.wheel(value, now),
                    (Part::Menu, Some(view)) => view.wheel_on_menu(value),
                    (Part::Panel, _) => {
                        let is_sideways = axis == WEnum::Value(wl_pointer::Axis::HorizontalScroll);
                        state.on_panel(part, now, qh, |plan| plan.wheel(value, is_sideways));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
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
                state.cancel_touches();
            }
        } else if state.touch.is_none() {
            state.touch = Some(seat.get_touch(qh, ()));
        }
        if !has.contains(wl_seat::Capability::Pointer) {
            if let Some(pointer) = state.pointer.take() {
                pointer.release();
            }
        } else if state.pointer.is_none() {
            state.pointer = Some(seat.get_pointer(qh, ()));
        }
        state.has_keys = has.contains(wl_seat::Capability::Keyboard);
        if state.has_keys {
            state.listen(qh);
        } else {
            state.stop_listening();
        }
        state.sync_standard_views();
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, (u32, Part)> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        (id, part): &(u32, Part),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                if is_panel(*part) {
                    if let Some(panel) = &mut state.panel {
                        panel.configured(*part, serial, width, height);
                    }
                } else if let (Part::Bubble, Some(bubble)) = (part, &mut state.bubble) {
                    bubble.configured(serial);
                } else if is_page(*part) {
                    if let Some(page) = state.page(*id, *part) {
                        page.card.configured(serial);
                    }
                } else if let Some(view) = state.view(*id) {
                    view.configured(*part, serial, width, height);
                }
            }
            zwlr_layer_surface_v1::Event::Closed => match (part, state.view(*id)) {
                (Part::Bar, _) => state.remove_view(*id),
                (Part::Wallpaper, Some(view)) => view.drop_wallpaper(),
                (Part::Panel | Part::PanelCover, _) => state.drop_panel(),
                (Part::Bubble, _) => state.drop_bubble(),
                (Part::Finder, _) => state.drop_search(),
                (Part::New, _) => state.drop_pages(|page| !page.finder.is_over && page.view == *id),
                (Part::Menu | Part::MenuCover, Some(view)) => view.close_popup(),
                _ => {}
            },
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_output::Event::Scale { factor } => {
                let scale = factor.max(1) as u32;
                if let Some(view) = state.view(*id) {
                    view.set_scale(scale);
                }
                if let Some(standard) = state.standard_mut() {
                    standard.set_scale(*id, scale);
                }
                state.sync_standard_views();
            }
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => {
                if let Some(standard) = state.standard_mut() {
                    standard.set_mode(*id, width, height);
                }
                state.sync_standard_views();
            }
            wl_output::Event::Geometry {
                transform: WEnum::Value(transform),
                ..
            } => {
                if let Some(standard) = state.standard_mut() {
                    standard.set_transform(*id, transform);
                }
                state.sync_standard_views();
            }
            wl_output::Event::Done => state.sync_standard_views(),
            _ => {}
        }
    }
}

impl Dispatch<WlBuffer, u32> for State {
    fn event(
        state: &mut Self,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            if let Some(panel) = &mut state.panel {
                panel.buffer_released(buffer);
            }
            if let Some(bubble) = &mut state.bubble {
                bubble.buffer_released(buffer);
            }
            for page in &mut state.pages {
                page.buffer_released(buffer);
            }
            if let Some(view) = state.view(*id) {
                view.buffer_released(buffer);
            }
        }
    }
}

/// The screen is ready for the next frame.
impl Dispatch<WlCallback, (u32, Part)> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        (id, part): &(u32, Part),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (Part::Panel, Some(panel)) = (part, &mut state.panel) {
            panel.frame_done();
        } else if let (Part::Bubble, Some(bubble)) = (part, &mut state.bubble) {
            bubble.frame_done();
        } else if is_page(*part) {
            if let Some(page) = state.page(*id, *part) {
                page.card.frame_done();
            }
        } else if let (wl_callback::Event::Done { .. }, Some(view)) = (event, state.view(*id)) {
            view.frame_done(*part);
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
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == WlOutput::interface().name => {
                state.add_output(registry, name, version, qh);
            }
            wl_registry::Event::GlobalRemove { name } => state.remove_view(name),
            _ => {}
        }
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtBackgroundEffectManagerV1,
        event: ext_background_effect_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_background_effect_manager_v1::Event::Capabilities { flags } = event {
            state.has_blur = matches!(flags, WEnum::Value(can) if can.contains(Capability::Blur));
            state.restyle();
        }
    }
}

delegate_noop!(State: ExtBackgroundEffectSurfaceV1);
delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlRegion);
delegate_noop!(State: WlSubcompositor);
delegate_noop!(State: WlSubsurface);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ZwlrLayerShellV1);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
