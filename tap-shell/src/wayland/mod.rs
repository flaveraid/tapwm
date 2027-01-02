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
        wl_surface::WlSurface,
        wl_touch::{self, WlTouch},
    },
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
};
#[cfg(feature = "gpu")]
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
    zwp_linux_dmabuf_feedback_v1::{self, ZwpLinuxDmabufFeedbackV1},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};
use wayland_protocols::wp::{
    alpha_modifier::v1::client::{
        wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1,
        wp_alpha_modifier_v1::WpAlphaModifierV1,
    },
    single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
    text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::ZwlrLayerShellV1,
    zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};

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
    panel::{Panel, Plan, Services},
    system::Sources,
    view::{Ask, Part, View, MOUSE},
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
                    return state.on_panel(part, down);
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
                        return state.on_panel(part, motion);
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
                        return state.on_panel(part, |plan| plan.up(id, time.into()));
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
                    return state.on_panel(part, motion);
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
                        _ => Vec::new(),
                    };
                    if part == Part::Panel || pressed {
                        state.on_panel(part, what);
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
            wl_pointer::Event::Axis { value, .. } => {
                let Some((view, part)) = state.mouse_on else {
                    return;
                };
                if is_page(part) {
                    return state.on_page(view, part, qh, |page| page.wheel(value));
                }
                match (part, state.view(view)) {
                    (Part::Bar, Some(view)) => view.wheel(value, now),
                    (Part::Panel, _) => state.on_panel(part, |plan| plan.wheel(value)),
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
        if let wl_output::Event::Scale { factor } = event {
            let scale = factor.max(1) as u32;
            if let Some(view) = state.view(*id) {
                view.set_scale(scale);
            }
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

delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlRegion);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ZwlrLayerShellV1);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: WpSinglePixelBufferManagerV1);
delegate_noop!(State: WpAlphaModifierV1);
delegate_noop!(State: WpAlphaModifierSurfaceV1);
#[cfg(feature = "gpu")]
delegate_noop!(State: ignore ZwpLinuxDmabufV1);
#[cfg(feature = "gpu")]
delegate_noop!(State: ignore ZwpLinuxBufferParamsV1);

#[cfg(feature = "gpu")]
impl Dispatch<ZwpLinuxDmabufFeedbackV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpLinuxDmabufFeedbackV1,
        event: zwp_linux_dmabuf_feedback_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Some(feedback) = state.globals.dmabuf_feedback.borrow_mut().as_mut() {
            feedback.handle_event(event);
        }
    }
}
