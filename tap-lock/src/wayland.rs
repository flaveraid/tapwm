//! The connection to the compositor: locks the screen, and waits for whatever comes next.

use std::{
    error::Error,
    io::ErrorKind,
    path::Path,
    time::{Duration, Instant},
};

use rustix::{
    event::{poll, PollFd, PollFlags, Timespec},
    io::Errno,
};
use tap_shell::{clock::Clock, config::Config, draw::Labels, keys::Keys, memory};
use tapdraw::Library;
use wayland_client::{
    backend::WaylandError,
    delegate_noop,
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
        wl_shm::WlShm,
        wl_shm_pool::WlShmPool,
        wl_subcompositor::WlSubcompositor,
        wl_subsurface::WlSubsurface,
        wl_surface::WlSurface,
        wl_touch::{self, WlTouch},
    },
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::{
    ext::session_lock::v1::client::{
        ext_session_lock_manager_v1::ExtSessionLockManagerV1,
        ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
        ext_session_lock_v1::{self, ExtSessionLockV1},
    },
    wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

use crate::{
    checker::Checker,
    gate::{Gate, On},
    protocol::tapwm_lock_v1::TapwmLockV1,
    view::{on, View},
};

/// Fonts and pictures are forgotten after nothing happened for this long.
const LABELS_REST: Duration = Duration::from_secs(5);
/// Stands for the mouse among the fingers.
const MOUSE: i32 = -1;

/// What the compositor offers.
pub struct Globals {
    pub compositor: WlCompositor,
    pub parts: WlSubcompositor,
    pub shm: WlShm,
    pub viewporter: WpViewporter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lock {
    /// The compositor has not answered yet.
    Asked,
    Locked,
    Refused,
}

pub struct State {
    globals: Globals,
    lock: ExtSessionLockV1,
    is_locked: Lock,
    /// Only tapwm has this.
    typing: Option<TapwmLockV1>,
    /// What tapwm was told last.
    types: Option<bool>,
    touch: Option<WlTouch>,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    keys: Keys,
    /// The screen that the mouse is on, and where.
    mouse: Option<(u32, (f64, f64))>,
    views: Vec<View>,
    gate: Gate,
    checker: Checker,
    /// The password was right.
    is_open: bool,
    clock: Option<Clock>,
    labels: Labels,
    /// When something was last drawn, if there is memory to free since then.
    busy: Option<Duration>,
    started: Instant,
}

/// Lock the screen until someone types the right password. The settings of tap-shell are in the
/// file at `path`.
pub fn run(
    connection: &Connection,
    path: Option<&Path>,
    checker: Checker,
) -> Result<(), Box<dyn Error>> {
    let (config, problems) = Config::load(path);
    for problem in problems {
        eprintln!("tap-lock: {problem}");
    }
    let (list, mut queue) = registry_queue_init::<State>(connection)?;
    let qh = queue.handle();
    let missing =
        |what: &'static str| move |err| format!("this compositor does not offer {what} ({err})");
    let globals = Globals {
        compositor: list.bind(&qh, 4..=4, ()).map_err(missing("surfaces"))?,
        parts: list.bind(&qh, 1..=1, ()).map_err(missing("subsurfaces"))?,
        shm: list
            .bind(&qh, 1..=1, ())
            .map_err(missing("shared memory"))?,
        viewporter: list
            .bind(&qh, 1..=1, ())
            .map_err(missing("the viewporter protocol"))?,
    };
    let manager: ExtSessionLockManagerV1 = list
        .bind(&qh, 1..=1, ())
        .map_err(missing("the ext-session-lock protocol"))?;
    let _: WlSeat = list.bind(&qh, 5..=5, ()).map_err(missing("a seat"))?;
    let clock = Clock::start(config.hours, Path::new("/sys/class/power_supply"))
        .inspect_err(|err| eprintln!("tap-lock: there is no clock: {err}"))
        .ok();
    let mut state = State {
        globals,
        lock: manager.lock(&qh, ()),
        is_locked: Lock::Asked,
        typing: list.bind(&qh, 1..=1, ()).ok(),
        types: None,
        touch: None,
        pointer: None,
        keyboard: None,
        keys: Keys::default(),
        mouse: None,
        views: Vec::new(),
        gate: Gate::default(),
        checker,
        is_open: false,
        clock,
        labels: Labels::new(&config, &Library::of(Vec::new())),
        busy: None,
        started: Instant::now(),
    };
    for global in list.contents().clone_list() {
        if global.interface == WlOutput::interface().name {
            state.add_output(list.registry(), global.name, global.version, &qh);
        }
    }

    let mut last = state.now();
    loop {
        let pass = tap_profile::pass();
        queue.dispatch_pending(&mut state)?;
        match state.is_locked {
            Lock::Refused => return Err("another program has locked the screen".into()),
            // Before that, there is nothing to unlock.
            Lock::Locked if state.is_open => {
                state.lock.unlock_and_destroy();
                // It has to arrive before the connection ends.
                queue.roundtrip(&mut state)?;
                return Ok(());
            }
            _ => {}
        }
        let now = state.now();
        state.update(now, now - last, &qh)?;
        last = now;
        let timeout = state.rest(now);
        let is_sent = is_done(queue.flush())?;
        let Some(reading) = queue.prepare_read() else {
            continue;
        };
        let connection = reading.connection_fd();
        let mut news = PollFlags::IN;
        news.set(PollFlags::OUT, !is_sent);
        let mut waiting = vec![PollFd::new(&connection, news)];
        let others = state.clock.iter().flat_map(Clock::fds);
        let others = others.chain(state.checker.fd());
        waiting.extend(others.map(|fd| PollFd::from_borrowed_fd(fd, PollFlags::IN)));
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
            is_done(reading.read().map(drop))?;
        }
    }
}

/// Whether something was sent or received. `false` means that this has to wait.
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
        let view = View::new(id, output, &self.lock, &self.globals, qh);
        self.views.push(view);
    }

    fn view(&mut self, id: u32) -> Option<&mut View> {
        self.views.iter_mut().find(|view| view.id == id)
    }

    /// Everything that is not an answer to one event.
    fn update(
        &mut self,
        now: Duration,
        passed: Duration,
        qh: &QueueHandle<Self>,
    ) -> Result<(), Box<dyn Error>> {
        if self.clock.as_mut().is_some_and(Clock::update) {
            self.views.iter_mut().for_each(View::time_changed);
        }
        for reply in self.checker.replies() {
            self.is_open |= self.gate.reply(reply, now);
        }
        while let Some(key) = self.keys.again(now) {
            self.wants_check(|gate| gate.key(&key, now), now);
        }
        let was_busy = self.gate.is_busy();
        let was_moving = self.gate.is_moving();
        self.gate.tick(now, passed);
        if was_busy && !self.gate.is_busy() {
            self.checker.forget();
        }
        if was_moving || std::mem::take(&mut self.gate.is_new) {
            self.views.iter_mut().for_each(View::field_changed);
        }
        let types = self.gate.is_open();
        if self.types != Some(types) {
            self.types = Some(types);
            if let Some(typing) = &self.typing {
                typing.set_typing(types.into());
            }
        }
        let time = self.clock.as_ref().map(|clock| clock.now.clone());
        let time = time.unwrap_or_default();
        for view in &mut self.views {
            let is_new = view.draw(
                (&self.gate, now),
                passed,
                &time,
                &mut self.labels,
                &self.globals,
                qh,
            )?;
            if is_new {
                self.busy = Some(now);
            }
        }
        Ok(())
    }

    /// How long nothing will happen by itself, or `None` for as long as it takes.
    fn rest(&mut self, now: Duration) -> Option<Duration> {
        let mut deadlines = Vec::new();
        deadlines.extend(self.gate.deadline());
        deadlines.extend(self.keys.deadline());
        if let Some(busy) = self.busy {
            let rest = busy + LABELS_REST;
            if now >= rest {
                self.busy = None;
                self.labels.rest(&[]);
                memory::give_back();
            } else {
                deadlines.push(rest);
            }
        }
        let next = deadlines.into_iter().min()?;
        // Rounded up, so that the time has really come then.
        Some(next.saturating_sub(now) + Duration::from_millis(1))
    }

    /// Do something with fingers or keys, and send the password off if that asks for it.
    fn wants_check(&mut self, what: impl FnOnce(&mut Gate) -> bool, now: Duration) {
        if !what(&mut self.gate) {
            return;
        }
        match self.checker.ask(&self.gate.secret) {
            Ok(()) => self.gate.sent(now),
            Err(err) => {
                eprintln!("tap-lock: could not check the password: {err}");
                self.gate.failed();
            }
        }
    }

    fn down(&mut self, view: u32, id: i32, pos: (f64, f64)) {
        let now = self.now();
        let is_open = self.gate.is_open();
        if let Some(view) = self.views.iter().find(|known| known.id == view) {
            let below = if is_open {
                on(view.size(), pos)
            } else {
                On::Nothing
            };
            self.gate.down(id, below, pos.1, now);
        }
    }

    fn up(&mut self, id: i32) {
        let now = self.now();
        self.wants_check(|gate| gate.up(id, now), now);
    }

    fn find(&self, surface: &WlSurface) -> Option<u32> {
        let view = self.views.iter().find(|view| view.surface == *surface);
        view.map(|view| view.id)
    }
}

impl Dispatch<ExtSessionLockV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.is_locked = match event {
            ext_session_lock_v1::Event::Locked => Lock::Locked,
            _ => Lock::Refused,
        };
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            if let Some(view) = state.view(*id) {
                view.configured(serial, width, height);
            }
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
            wl_touch::Event::Down {
                surface, id, x, y, ..
            } => {
                if let Some(view) = state.find(&surface) {
                    state.down(view, id, (x, y));
                }
            }
            wl_touch::Event::Motion { id, y, .. } => state.gate.motion(id, y, state.now()),
            wl_touch::Event::Up { id, .. } => state.up(id),
            wl_touch::Event::Cancel => state.gate.cancel(),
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
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                let view = state.find(&surface);
                state.mouse = view.map(|view| (view, (surface_x, surface_y)));
            }
            wl_pointer::Event::Leave { .. } => {
                state.mouse = None;
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                if let Some((_, pos)) = &mut state.mouse {
                    *pos = (surface_x, surface_y);
                    // Without a button down, this does nothing.
                    let now = state.started.elapsed();
                    if state.gate.has_finger(MOUSE) {
                        state.gate.motion(MOUSE, surface_y, now);
                    }
                }
            }
            wl_pointer::Event::Button {
                button: LEFT_BUTTON,
                state: is_down,
                ..
            } => match (is_down, state.mouse) {
                (WEnum::Value(wl_pointer::ButtonState::Pressed), Some((view, pos))) => {
                    state.down(view, MOUSE, pos);
                }
                (WEnum::Value(wl_pointer::ButtonState::Released), _) => state.up(MOUSE),
                _ => {}
            },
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
        let now = state.now();
        match event {
            wl_keyboard::Event::Keymap {
                format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
                fd,
                size,
            } => state.keys.set_keymap(fd, size),
            wl_keyboard::Event::Leave { .. } => state.keys.release_all(),
            wl_keyboard::Event::Key {
                key,
                state: is_down,
                ..
            } => {
                if is_down != WEnum::Value(wl_keyboard::KeyState::Pressed) {
                    state.keys.release(key);
                } else if let Some(key) = state.keys.press(key, now) {
                    state.wants_check(|gate| gate.key(&key, now), now);
                }
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                let keys = &mut state.keys;
                keys.set_modifiers(mods_depressed, mods_latched, mods_locked, group);
                state.gate.set_caps_lock(keys.is_caps_lock_on());
            }
            wl_keyboard::Event::RepeatInfo { rate, delay } => state.keys.set_repeat(rate, delay),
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
                state.gate.cancel();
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
        if !has.contains(wl_seat::Capability::Keyboard) {
            if let Some(keyboard) = state.keyboard.take() {
                keyboard.release();
                state.keys = Keys::default();
            }
        } else if state.keyboard.is_none() {
            state.keyboard = Some(seat.get_keyboard(qh, ()));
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
        _: wl_callback::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Some(view) = state.view(*id) {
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
            wl_registry::Event::GlobalRemove { name } => {
                state.views.retain(|view| {
                    let stays = view.id != name;
                    if !stays {
                        view.destroy();
                    }
                    stays
                });
            }
            _ => {}
        }
    }
}

delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlSubcompositor);
delegate_noop!(State: WlSubsurface);
delegate_noop!(State: WlRegion);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: ExtSessionLockManagerV1);
delegate_noop!(State: TapwmLockV1);
