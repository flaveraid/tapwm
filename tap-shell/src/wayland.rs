//! The connection to tapwm: a bar for each screen, fingers and the mouse, and waiting for
//! whatever comes next.

use std::{
    collections::HashMap,
    error::Error,
    fs::File,
    io::ErrorKind,
    os::fd::{AsFd, OwnedFd},
    path::{Path, PathBuf},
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
        wl_surface::WlSurface,
        wl_touch::{self, WlTouch},
    },
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::ZwlrLayerShellV1,
    zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};

use crate::{
    config::Config,
    draw::Labels,
    map::{Strip, Window},
    protocol::{
        tapwm_bar_manager_v1::TapwmBarManagerV1,
        tapwm_bar_v1::{self, TapwmBarV1},
    },
    view::{Part, View, MOUSE},
};

/// The fonts are forgotten after nothing happened for this long.
const LABELS_REST: Duration = Duration::from_secs(5);

/// What tapwm offers.
pub struct Globals {
    pub compositor: WlCompositor,
    pub shm: WlShm,
    pub layer_shell: ZwlrLayerShellV1,
    pub viewporter: WpViewporter,
    pub manager: TapwmBarManagerV1,
}

impl Globals {
    /// The buffer starts out transparent. `id` is the screen that it is for.
    pub fn new_buffer(
        &self,
        (width, height): (u32, u32),
        qh: &QueueHandle<State>,
        id: u32,
    ) -> Result<(File, WlBuffer), Box<dyn Error>> {
        let bytes = u64::from(width) * u64::from(height) * 4;
        let file = File::from(memfd_create("tap-shell", MemfdFlags::CLOEXEC)?);
        file.set_len(bytes)?;
        let pool = self
            .shm
            .create_pool(file.as_fd(), i32::try_from(bytes)?, qh, ());
        let (w, h) = (width as i32, height as i32);
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, id);
        pool.destroy();
        Ok((file, buffer))
    }
}

pub struct State {
    globals: Globals,
    _seat: WlSeat,
    touch: Option<WlTouch>,
    pointer: Option<WlPointer>,
    views: Vec<View>,
    /// Which bar each finger is on.
    fingers: HashMap<i32, (u32, Part)>,
    /// The bar that the mouse is on, or was on when a button was pressed.
    mouse_on: Option<u32>,
    config: Config,
    labels: Labels,
    /// When the labels were last needed.
    busy: Duration,
    started: Instant,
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
pub fn run(connection: &Connection, path: Option<&Path>) -> Result<(), Box<dyn Error>> {
    let files = path.map(Files::new);
    let config = load(path);
    let (list, mut queue) = registry_queue_init::<State>(connection)?;
    let qh = queue.handle();
    let missing =
        |what: &'static str| move |err| format!("this compositor does not offer {what} ({err})");
    let globals = Globals {
        compositor: list.bind(&qh, 4..=4, ()).map_err(missing("surfaces"))?,
        shm: list
            .bind(&qh, 1..=1, ())
            .map_err(missing("shared memory"))?,
        layer_shell: list
            .bind(&qh, 1..=1, ())
            .map_err(missing("the layer-shell protocol"))?,
        viewporter: list
            .bind(&qh, 1..=1, ())
            .map_err(missing("the viewporter protocol"))?,
        manager: list
            .bind(&qh, 1..=1, ())
            .map_err(missing("the bar protocol of tapwm"))?,
    };
    let seat = list.bind(&qh, 5..=5, ()).map_err(missing("a seat"))?;
    let mut state = State {
        globals,
        _seat: seat,
        touch: None,
        pointer: None,
        views: Vec::new(),
        fingers: HashMap::new(),
        mouse_on: None,
        labels: Labels::new(&config),
        config,
        busy: Duration::ZERO,
        started: Instant::now(),
    };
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
        let now = state.now();
        for view in &mut state.views {
            view.wait(now, &state.config);
            view.draw(now, &state.config, &mut state.labels, &state.globals, &qh)?;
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
        let timeout = timeout.map(|time| Timespec {
            tv_sec: time.as_secs() as i64,
            tv_nsec: i64::from(time.subsec_nanos()),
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

impl State {
    fn now(&self) -> Duration {
        self.started.elapsed()
    }

    fn add_output(&mut self, registry: &WlRegistry, id: u32, version: u32, qh: &QueueHandle<Self>) {
        let output = registry.bind(id, version.min(4), qh, id);
        self.views.push(View::new(id, output, &self.globals, qh));
    }

    fn view(&mut self, id: u32) -> Option<&mut View> {
        self.views.iter_mut().find(|view| view.id == id)
    }

    fn remove_view(&mut self, id: u32) {
        self.fingers.retain(|_, (view, _)| *view != id);
        self.mouse_on = self.mouse_on.filter(|view| *view != id);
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
        self.labels = Labels::new(&self.config);
        for view in &mut self.views {
            view.restyle();
        }
    }

    /// How long nothing will happen by itself, or `None` for as long as it takes.
    fn rest(&mut self, now: Duration) -> Option<Duration> {
        let mut deadlines: Vec<_> = self
            .views
            .iter()
            .filter_map(|view| view.deadline(&self.config))
            .collect();
        if self.views.iter().any(|view| !view.is_quiet()) {
            self.busy = now;
        }
        if self.labels.is_awake() {
            let rest = self.busy + LABELS_REST;
            if now >= rest {
                self.labels.rest();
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
        self.views
            .iter()
            .find_map(|view| Some((view.id, view.part(surface)?)))
    }

    fn cancel_touches(&mut self) {
        self.fingers.clear();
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
        _: &QueueHandle<Self>,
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
                if let Some(view) = state.view(view) {
                    view.down(part, id, (x, y), time.into(), now, &config);
                }
            }
            wl_touch::Event::Motion { time, id, x, y } => {
                if let Some((view, part)) = state.fingers.get(&id).copied() {
                    if let Some(view) = state.view(view) {
                        view.motion(part, id, (x, y), time.into(), now, &config);
                    }
                }
            }
            wl_touch::Event::Up { time, id, .. } => {
                if let Some((view, part)) = state.fingers.remove(&id) {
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
        _: &QueueHandle<Self>,
    ) {
        /// From linux/input-event-codes.h.
        const LEFT_BUTTON: u32 = 0x110;
        let now = state.now();
        let config = state.config.clone();
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                // On the cover, the mouse does nothing but close the previews.
                let found = state.find(&surface);
                state.mouse_on = found.map(|(view, _)| view);
                if let Some((view, Part::Bar)) = found {
                    if let Some(view) = state.view(view) {
                        view.mouse_moved(Some((surface_x, surface_y)), now, &config);
                    }
                }
            }
            wl_pointer::Event::Leave { .. } => {
                if let Some(view) = state.mouse_on.take().and_then(|id| state.view(id)) {
                    view.mouse_moved(None, now, &config);
                }
            }
            wl_pointer::Event::Motion {
                time,
                surface_x,
                surface_y,
            } => {
                let pos = (surface_x, surface_y);
                if let Some(view) = state.mouse_on.and_then(|id| state.view(id)) {
                    if view.has_mouse() {
                        view.mouse_moved(Some(pos), now, &config);
                        view.motion(Part::Bar, MOUSE, pos, time.into(), now, &config);
                    }
                }
            }
            wl_pointer::Event::Button {
                time,
                button: LEFT_BUTTON,
                state: button,
                ..
            } => {
                let pressed = button == WEnum::Value(wl_pointer::ButtonState::Pressed);
                if let Some(view) = state.mouse_on.and_then(|id| state.view(id)) {
                    view.mouse_button(pressed, time.into(), now, &config);
                }
            }
            wl_pointer::Event::Axis { value, .. } => {
                if let Some(view) = state.mouse_on.and_then(|id| state.view(id)) {
                    view.wheel(value, now);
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
    }
}

impl Dispatch<TapwmBarV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &TapwmBarV1,
        event: tapwm_bar_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(view) = state.view(*id) else { return };
        match event {
            tapwm_bar_v1::Event::Window {
                window,
                page,
                width,
                app_id,
                title,
            } => view.window_listed(Window {
                id: window,
                page: page as usize,
                width,
                app_id,
                title,
            }),
            tapwm_bar_v1::Event::Strip {
                pages,
                focus,
                active,
                page_width,
                height,
                keyboard,
            } => {
                view.strip_changed(Strip {
                    pages: pages as usize,
                    focus: focus as usize,
                    active,
                    page_width: page_width.into(),
                    height: height.into(),
                    keyboard: keyboard != 0,
                    ..Strip::default()
                });
                state
                    .labels
                    .keep(state.views.iter().map(|view| &view.strip));
            }
            tapwm_bar_v1::Event::Position { position } => view.moved(position),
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
                if let Some(view) = state.view(*id) {
                    view.configured(*part, serial, width, height);
                }
            }
            zwlr_layer_surface_v1::Event::Closed if *part == Part::Bar => state.remove_view(*id),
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
            if let Some(view) = state.view(*id) {
                view.set_scale(factor.max(1) as u32);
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
        if let (wl_buffer::Event::Release, Some(view)) = (event, state.view(*id)) {
            view.buffer_released(buffer);
        }
    }
}

/// The screen is ready for the next frame.
impl Dispatch<WlCallback, u32> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (wl_callback::Event::Done { .. }, Some(view)) = (event, state.view(*id)) {
            view.frame_done();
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
delegate_noop!(State: TapwmBarManagerV1);
