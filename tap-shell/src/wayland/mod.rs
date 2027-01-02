//! The connection to tapwm: a bar for each screen, fingers and the mouse, and waiting
//! for whatever comes next.

#[cfg(feature = "gpu")]
use std::cell::RefCell;
use std::{
    collections::HashMap,
    error::Error,
    os::fd::{AsFd, BorrowedFd},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use tapdraw::App;
use wayland_client::{
    globals::registry_queue_init,
    protocol::{
        wl_compositor::WlCompositor, wl_output::WlOutput, wl_pointer::WlPointer,
        wl_registry::WlRegistry, wl_seat::WlSeat, wl_shm::WlShm, wl_surface::WlSurface,
        wl_touch::WlTouch,
    },
    Connection, Proxy, QueueHandle,
};
#[cfg(feature = "gpu")]
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1;
use wayland_protocols::wp::{
    alpha_modifier::v1::client::wp_alpha_modifier_v1::WpAlphaModifierV1,
    single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
    text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    viewporter::client::wp_viewporter::WpViewporter,
};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::ZwlrLayerShellV1;

use crate::{
    bubble::Bubble,
    bus,
    clock::Clock,
    config::{Colors, Config, Theme},
    draw::{IconsReady, Labels},
    home::Pins,
    keys::Keys,
    launch::Recent,
    notices::{Board, Notices},
    page::Page,
    panel::{Panel, Services},
    system::Sources,
    view::{Ask, Part, View},
};

/// The fonts are forgotten after nothing happened for this long.
const LABELS_REST: Duration = Duration::from_secs(5);

/// What the compositor offers.
pub struct Globals {
    pub compositor: WlCompositor,
    pub shm: WlShm,
    pub layer_shell: ZwlrLayerShellV1,
    pub viewporter: WpViewporter,
    pub single_pixel: Option<WpSinglePixelBufferManagerV1>,
    pub alpha_modifier: Option<WpAlphaModifierV1>,
    #[cfg(feature = "gpu")]
    dmabuf_feedback: RefCell<Option<crate::gpu::dmabuf::DmabufFeedback>>,
    #[cfg(feature = "gpu")]
    gpu: RefCell<crate::gpu::GpuState>,
}

impl Globals {
    #[cfg(feature = "gpu")]
    pub fn gpu_core(&self) -> Option<Rc<RefCell<crate::gpu::GpuCore>>> {
        let feedback = self.dmabuf_feedback.borrow();
        self.gpu.borrow_mut().ensure(feedback.as_ref())
    }

    #[cfg(feature = "gpu")]
    pub fn disable_gpu(&self, reason: &str) {
        self.gpu.borrow_mut().disable(reason);
    }

    pub fn trim_gpu_cache(&self) {
        #[cfg(feature = "gpu")]
        self.gpu.borrow().trim_cache();
    }
}

pub struct State {
    globals: Globals,
    bar_backend: TapwmBackend,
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
    panel: Option<Panel>,
    notices: Option<Notices>,
    board: Board,
    bubble: Option<Bubble>,
    pages: Vec<Page>,
    apps: Option<Installed>,
    recent: Recent,
    /// App IDs pinned to Home.
    pins: Pins,
    keys: Keys,
    typing: Typing,
    /// What the panel shows and changes.
    services: Services,
    sources: Sources,
    config: Config,
    /// Whether the desktop portal prefers a light color scheme (dark when unknown).
    desktop_is_light: bool,
    theme_inbox: Option<bus::Inbox<bool>>,
    labels: Labels,
    /// When the labels were last needed.
    busy: Duration,
    /// There is memory to free after a while.
    is_untidy: bool,
    started: Instant,
}

/// The installed apps, and what tells whether these are still all.
type Installed = (Vec<Option<SystemTime>>, Rc<Vec<App>>);

/// The settings files, and what tells that they changed.
struct Files {
    path: PathBuf,
    changes: Option<tapdraw::Watch>,
}

impl Files {
    fn new(path: &Path) -> Self {
        let paths = vec![path.to_path_buf(), path.with_file_name("colors.toml")];
        Self {
            path: path.to_path_buf(),
            changes: tapdraw::Watch::new(paths)
                .inspect_err(|err| {
                    eprintln!("tap-shell: cannot follow changes to the settings: {err}");
                })
                .ok(),
        }
    }

    /// Whether anything changed since the last call.
    fn changed(&self) -> bool {
        self.changes
            .as_ref()
            .is_some_and(|watch| watch.changed().unwrap_or(false))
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
    #[cfg(feature = "gpu")]
    let force_shm = crate::gpu::env_forces_shm();
    #[cfg(feature = "gpu")]
    let dmabuf_feedback = if force_shm {
        None
    } else {
        list.bind::<ZwpLinuxDmabufV1, _, _>(&qh, 4..=5, ())
            .ok()
            .map(|dmabuf| {
                let feedback = dmabuf.get_default_feedback(&qh, ());
                crate::gpu::dmabuf::DmabufFeedback::new(dmabuf, feedback)
            })
    };
    #[cfg(feature = "gpu")]
    let needs_dmabuf_roundtrip = dmabuf_feedback.is_some();
    #[cfg(feature = "gpu")]
    let gpu_state = if needs_dmabuf_roundtrip {
        crate::gpu::GpuState::Waiting
    } else {
        crate::gpu::GpuState::Disabled
    };
    let globals = Globals {
        compositor: list.bind(&qh, 4..=4, ()).map_err(missing("surfaces"))?,
        shm: list
            .bind(&qh, 1..=1, ())
            .map_err(missing("shared memory"))?,
        layer_shell: list
            .bind(&qh, 4..=4, ())
            .map_err(missing("the layer-shell protocol"))?,
        viewporter: list
            .bind(&qh, 1..=1, ())
            .map_err(missing("the viewporter protocol"))?,
        single_pixel: list.bind(&qh, 1..=1, ()).ok(),
        alpha_modifier: list.bind(&qh, 1..=1, ()).ok(),
        #[cfg(feature = "gpu")]
        dmabuf_feedback: RefCell::new(dmabuf_feedback),
        #[cfg(feature = "gpu")]
        gpu: RefCell::new(gpu_state),
    };
    let seat: WlSeat = list.bind(&qh, 5..=5, ()).map_err(missing("a seat"))?;
    let bar_backend = TapwmBackend::bind(&list, &qh).map_err(missing("the tapwm bar protocol"))?;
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
        panel: None,
        notices: None,
        board: Board::default(),
        bubble: None,
        pages: Vec::new(),
        apps: None,
        recent: Recent::load(sources.recent.clone()),
        pins: Pins::load(sources.pinned.clone()),
        keys: Keys::default(),
        typing: Typing::default(),
        services: Services::start(&sources),
        labels: Labels::with_worker(&config, config.colors, &sources.apps),
        sources,
        config,
        desktop_is_light: false,
        theme_inbox: start_theme_watch(),
        busy: Duration::ZERO,
        is_untidy: false,
        started: Instant::now(),
    };
    #[cfg(feature = "gpu")]
    if needs_dmabuf_roundtrip {
        queue.roundtrip(&mut state)?;
    }
    if state.config.notifications {
        let sources = &state.sources;
        state.notices = Notices::start(sources.session_bus.as_deref(), sources.others)
            .inspect_err(|err| eprintln!("tap-shell: there are no notifications: {err}"))
            .ok();
    }
    let outputs = list.contents().clone_list();
    for global in outputs {
        if global.interface == WlOutput::interface().name {
            state.add_output(list.registry(), global.name, global.version, &qh);
        }
    }

    loop {
        queue.dispatch_pending(&mut state)?;
        if files.as_ref().is_some_and(Files::changed) {
            state.reload(files.as_ref().map(|files| files.path.as_path()));
        }
        state.update_theme();
        let ready = state.labels.take_icons();
        if ready.any() {
            state.icons_ready(ready);
        }
        let now = state.now();
        state.update_clock();
        state.answer_bars(now, &qh);
        state.update_notes(now, &qh)?;
        state.update_panel(now, &qh)?;
        state.repeat_keys(now, &qh);
        state.update_pages(now, &qh)?;
        for view in &mut state.views {
            view.wait(now, &state.config);
            view.draw(now, &state.config, &mut state.labels, &state.globals, &qh)?;
        }
        let timeout = state.rest(now);
        let changes = files.as_ref().and_then(|files| files.changes.as_ref());
        let waiting = changes.map(AsFd::as_fd).into_iter().chain(state.fds());
        tapdraw::wayland::poll_queue(&mut queue, waiting, timeout, || {})?;
    }
}

fn start_theme_watch() -> Option<bus::Inbox<bool>> {
    let (outbox, inbox) = bus::channel().ok()?;
    std::thread::Builder::new()
        .name("theme".into())
        .spawn(move || {
            let _ = tapdraw::portal::watch_color_scheme(|light| outbox.try_send(light));
        })
        .ok()?;
    Some(inbox)
}

mod dispatch;
mod notes;
mod pages;
mod panel;
mod tapwm;

use pages::{is_page, Typing};
use tapwm::TapwmBackend;
pub(crate) use tapwm::TapwmBar;

fn is_panel(part: Part) -> bool {
    matches!(part, Part::Panel | Part::PanelCover)
}

impl State {
    fn now(&self) -> Duration {
        self.started.elapsed()
    }

    /// Readable when there is something to do, except for what tapwm says.
    fn fds(&self) -> impl Iterator<Item = BorrowedFd<'_>> {
        let clock = self.clock.iter().flat_map(Clock::fds);
        clock
            .chain(self.notices.as_ref().map(AsFd::as_fd))
            .chain(self.services.fds())
            .chain(self.theme_inbox.as_ref().map(AsFd::as_fd))
            .chain(self.labels.icon_fd())
    }

    fn icons_ready(&mut self, ready: IconsReady) {
        if ready.listed {
            for page in &mut self.pages {
                page.card.needs_draw = true;
            }
        }
        if ready.window {
            for view in &mut self.views {
                view.redraw();
            }
        }
        if ready.window || ready.loose {
            if let Some(panel) = &mut self.panel {
                panel.redraw();
            }
            if let Some(bubble) = &mut self.bubble {
                bubble.card.needs_draw = true;
            }
        }
    }

    fn add_output(&mut self, registry: &WlRegistry, id: u32, version: u32, qh: &QueueHandle<Self>) {
        let output: WlOutput = registry.bind(id, version.min(4), qh, id);
        let backend = &self.bar_backend;
        let view = View::new(id, output, &self.globals, qh, |surface| {
            backend.create_bar(surface, id, qh)
        });
        self.views.push(view);
    }

    fn view(&mut self, id: u32) -> Option<&mut View> {
        self.views.iter_mut().find(|view| view.id == id)
    }

    fn remove_view(&mut self, id: u32) {
        self.bar_backend.remove_output(id);
        self.fingers.retain(|_, (view, _)| *view != id);
        self.mouse_on = self.mouse_on.filter(|(view, _)| *view != id);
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

    fn reload(&mut self, path: Option<&Path>) {
        let config = load(path);
        if config == self.config {
            return;
        }
        self.config = config;
        self.clock = None;
        self.restyle();
    }

    fn active_colors(&self) -> Colors {
        self.config.palette(self.desktop_is_light)
    }

    fn update_theme(&mut self) {
        let Some(light) = self
            .theme_inbox
            .as_ref()
            .and_then(|inbox| inbox.updates().into_iter().last())
        else {
            return;
        };
        if self.desktop_is_light == light {
            return;
        }
        self.desktop_is_light = light;
        if self.config.theme == Theme::Auto {
            self.restyle();
        }
    }

    /// Paint everything anew.
    fn restyle(&mut self) {
        self.labels = Labels::with_worker(&self.config, self.active_colors(), &self.sources.apps);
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
        let is_on_page = self.pages.iter().any(|page| !page.finder.is_over);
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
            view.set_now(now.map(|clock| &clock.now));
        }
    }

    /// Do what the bars want.
    fn answer_bars(&mut self, now: Duration, qh: &QueueHandle<Self>) {
        let next = |view: &mut View| {
            let ask = (!view.asks.is_empty()).then(|| view.asks.remove(0))?;
            Some((view.id, ask))
        };
        while let Some((id, ask)) = self.views.iter_mut().find_map(next) {
            match ask {
                Ask::Menu(window, anchor) => {
                    for view in &mut self.views {
                        view.close_popup();
                    }
                    if let Some(view) = self.views.iter_mut().find(|view| view.id == id) {
                        view.open_popup(window, anchor, &self.globals, qh);
                    }
                }
                Ask::Panel => self.toggle_panel(id, panel::Opener::Clock, now, qh),
                Ask::Search => self.toggle_search(id, true, qh),
            }
        }
    }

    /// Show on the bars what is new about the apps of the windows.
    fn mark_windows(&mut self) {
        for view in &mut self.views {
            view.mark_windows(|window| self.board.has_new(window));
        }
    }

    /// How long nothing will happen by itself, or `None` for as long as it takes.
    fn rest(&mut self, now: Duration) -> Option<Duration> {
        let views = self.views.iter();
        let mut next = views
            .filter_map(|view| view.deadline(&self.config))
            .chain(self.panel.as_ref().and_then(Panel::deadline))
            .chain(self.bubble.as_ref().and_then(Bubble::deadline))
            .chain(self.keys.deadline())
            .chain(self.pages.iter().filter_map(Page::deadline))
            .min();
        let is_page_new = |page: &Page| page.card.needs_draw || page.is_moving();
        let is_over =
            self.panel.is_some() || self.bubble.is_some() || self.pages.iter().any(is_page_new);
        if is_over || self.views.iter().any(|view| !view.is_quiet()) {
            self.busy = now;
        }
        self.is_untidy |= self.labels.is_awake() || self.pages.iter().any(Page::has_canvas);
        if self.is_untidy {
            let rest = self.busy + LABELS_REST;
            if now >= rest {
                self.is_untidy = false;
                self.labels.rest();
                self.pages.iter_mut().for_each(Page::rest);
                self.views.iter_mut().for_each(View::rest);
                self.globals.trim_gpu_cache();
            } else {
                next = Some(next.map_or(rest, |next| next.min(rest)));
            }
        }
        // Rounded up, so that the time has really come then.
        Some(next?.saturating_sub(now) + Duration::from_millis(1))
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
