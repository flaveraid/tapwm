//! The locked screen (the ext-session-lock protocol).
//!
//! A separate program asks for the lock, draws the lock screen and checks the
//! password. tapwm hides everything else until that program says it is done, and
//! starts it again if it dies before that.

use std::{
    process::{Child, ExitStatus},
    time::{Duration, Instant},
};

use smithay::{
    backend::renderer::{element::RenderElementStates, utils::with_renderer_surface_state},
    desktop::{
        utils::{send_frames_surface_tree, under_from_surface_tree, with_surfaces_surface_tree},
        LayerSurface, WindowSurfaceType,
    },
    input::pointer::CursorImageStatus,
    output::Output,
    reexports::{
        calloop::{
            timer::{TimeoutAction, Timer},
            RegistrationToken,
        },
        rustix::process::{kill_process_group, Pid, Signal},
        wayland_protocols::ext::session_lock::v1::server::{
            ext_session_lock_manager_v1::ExtSessionLockManagerV1,
            ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
            ext_session_lock_v1::{ExtSessionLockV1, Request},
        },
        wayland_server::{
            backend::ClientId,
            delegate_dispatch, delegate_global_dispatch,
            protocol::{wl_output::WlOutput, wl_surface::WlSurface},
            Client, DataInit, Dispatch, DisplayHandle, Resource,
        },
    },
    utils::{IsAlive, Logical, Point, Rectangle, Size, SERIAL_COUNTER},
    wayland::{
        compositor::with_states,
        session_lock::{
            ExtLockSurfaceUserData, LockSurface, SessionLockHandler, SessionLockManagerGlobalData,
            SessionLockManagerState, SessionLockState, SessionLocker,
        },
        shell::wlr_layer::Layer,
    },
};
use tracing::{debug, error, warn};

use crate::{
    config::Config,
    layers::{drop_to_edge, ABOVE},
    monitors::{Monitor, MonitorId},
    presentation::Waiting,
    sandbox::is_trusted,
    start::Purpose,
    state::App,
    watcher,
};

/// Keep showing the windows for up to this long while the lock program draws, to
/// not flash an empty screen. Input is cut off from the start.
const DRAWING_TIME: Duration = Duration::from_secs(1);

/// How often to check that a lock program is there.
const CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// How long to wait before retrying after both lock commands are missing.
const RETRY_INTERVAL: Duration = Duration::from_secs(5);

/// A lock program that has not locked the screen after this long is stuck.
const STUCK_TIME: Duration = Duration::from_secs(5);

/// A command that tells a desktop shell to lock ends before the shell has done so.
const SHELL_TIME: Duration = Duration::from_secs(2);

/// What a command ends with if it is not installed.
const NOT_FOUND: i32 = 127;

#[derive(Debug)]
pub struct Lock {
    manager: SessionLockManagerState,
    locked: bool,
    /// The windows are hidden.
    covered: bool,
    /// Tells the lock program that nothing is visible any more. Kept until that is
    /// true.
    confirmation: Option<SessionLocker>,
    /// The only one that can unlock. `None` if the lock program died.
    owner: Option<ExtSessionLockV1>,
    /// All lock screens, including those that are not used.
    /// The last lock program that tapwm started. It may have gone to the
    /// background, so that it ended does not mean that it is gone.
    program: Option<Child>,
    /// When it was started.
    started: Instant,
    /// How many were started since the screen was last locked by one.
    attempts: usize,
    /// How many of these were not installed.
    missing: usize,
    /// Whether the missing lock program error was already logged for this lock cycle.
    reported_missing: bool,
    /// Takes turns with the one from the settings if that does not lock the screen.
    /// May be empty.
    pub fallback: String,
    check: Option<RegistrationToken>,
}

/// What a screen shows while it is locked.
#[derive(Debug, Default)]
pub struct LockScreen {
    surface: Option<LockSurface>,
    /// The size it was given.
    size: Option<Size<i32, Logical>>,
    /// A frame without the windows was sent to the screen.
    pub drawn: bool,
}

impl LockScreen {
    pub fn surface(&self) -> Option<&WlSurface> {
        let surface = self.surface.as_ref().map(LockSurface::wl_surface);
        surface.filter(|surface| surface.alive())
    }

    /// Whether there is one, and whether it has something to show.
    fn is_ready(&self) -> Option<bool> {
        with_renderer_surface_state(self.surface()?, |state| state.buffer().is_some())
            .or(Some(false))
    }
}

impl Monitor {
    /// The wallpaper, for a lock screen that lets it shine through. While there is no lock
    /// screen, there is no wallpaper either.
    ///
    /// Only the lowest layer counts, as those above it can show what is private, such as the
    /// files on a desktop.
    pub fn wallpaper_below_lock(&self) -> Option<(LayerSurface, Point<f64, Logical>)> {
        self.lock_screen.is_ready().filter(|ready| *ready)?;
        let (layer, origin) = self.layers(&[Layer::Background]).pop()?;
        let place = Rectangle::new(origin, layer.bbox().size.to_f64());
        let screen = Rectangle::from_size(self.output_size()).to_f64();
        place.contains_rect(screen).then_some((layer, origin))
    }
}

impl Lock {
    pub fn new(display: &DisplayHandle) -> Self {
        Self {
            manager: SessionLockManagerState::new::<App, _>(display, is_trusted),
            locked: false,
            covered: false,
            confirmation: None,
            owner: None,
            program: None,
            started: Instant::now(),
            attempts: 0,
            missing: 0,
            reported_missing: false,
            fallback: Config::default().lock_command,
            check: None,
        }
    }

    /// Only the lock screen gets input.
    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// Whether this program locked the screen.
    pub fn is_owned_by(&self, client: &Client) -> bool {
        let owner = self.owner.as_ref().and_then(Resource::client);
        owner.as_ref() == Some(client)
    }

    /// Only the lock screen may be drawn.
    pub fn is_covered(&self) -> bool {
        self.covered
    }
}

impl App {
    /// Start the lock program, which then asks to lock the screen.
    pub fn start_lock_program(&mut self) {
        if self.lock.owner.is_some() || self.lock.check.is_some() {
            return;
        }
        self.lock.attempts = 0;
        self.lock.missing = 0;
        self.lock.reported_missing = false;
        self.try_lock_program();
    }

    /// Lock and hide the screen without waiting for a lock program, and start one.
    pub fn lock_now(&mut self) {
        if self.settings.config.lock_command.is_empty() {
            // Nothing could unlock it.
            return;
        }
        self.begin_lock();
        self.cover();
        self.start_lock_program();
    }

    /// Cut off input. What is on the screen stays until it is covered.
    fn begin_lock(&mut self) {
        if self.lock.locked {
            return;
        }
        self.drop_all_input();
        self.lock.locked = true;
        self.monitors.redraw_all();
        watcher::set_locked(true);
    }

    fn try_lock_program(&mut self) {
        let mut command = self.settings.config.lock_command.clone();
        if command.is_empty() {
            warn!("there is no lock-command in the settings");
            return;
        }
        if self.lock.attempts % 2 == 1 && !self.lock.fallback.is_empty() {
            command = self.lock.fallback.clone();
        }
        self.lock.attempts += 1;
        self.lock.started = Instant::now();
        match self.start(&command, Purpose::Other) {
            Ok((child, _)) => self.lock.program = Some(child),
            Err(err) => warn!(command, %err, "could not start the lock program"),
        }
        let delay = if self.lock.missing >= 2 {
            RETRY_INTERVAL
        } else {
            CHECK_INTERVAL
        };
        self.check_lock_program_after(delay);
    }

    /// Look after the lock program. As long as the screen is locked and there is
    /// none, keep starting one.
    fn check_lock_program_soon(&mut self) {
        self.check_lock_program_after(CHECK_INTERVAL);
    }

    fn check_lock_program_after(&mut self, delay: Duration) {
        if let Some(timer) = self.lock.check.take() {
            self.loop_handle.remove(timer);
        }
        let timer = Timer::from_duration(delay);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.lock.check = None;
            app.check_lock_program();
            TimeoutAction::Drop
        });
        self.lock.check = timer.ok();
    }

    fn check_lock_program(&mut self) {
        if self.lock.owner.is_some() {
            return;
        }
        let waited = self.lock.started.elapsed();
        match self.lock.program.as_mut().map(Child::try_wait) {
            Some(Ok(None)) if waited < STUCK_TIME => return self.check_lock_program_soon(),
            Some(Ok(None)) => {
                self.report("The lock program is stuck, stopping it");
                self.stop_lock_program();
            }
            Some(Ok(Some(status))) if status.success() && waited < SHELL_TIME => {
                return self.check_lock_program_soon();
            }
            Some(Ok(Some(status))) => self.lock_program_ended(status),
            Some(Err(_)) | None => {}
        }
        self.lock.program = None;
        if self.lock.locked && self.lock.missing >= 2 && !self.lock.reported_missing {
            self.lock.reported_missing = true;
            error!("no lock program is working; keeping the screen locked (switch VT to recover)");
            self.report("No lock program is installed, keeping the screen locked");
        }
        if self.lock.locked || (self.lock.attempts == 1 && !self.lock.fallback.is_empty()) {
            self.try_lock_program();
        }
    }

    fn lock_program_ended(&mut self, status: ExitStatus) {
        if status.code() == Some(NOT_FOUND) {
            self.lock.missing += 1;
        }
        if !status.success() {
            self.report(&format!("Lock program failed ({status})"));
        }
    }

    fn stop_lock_program(&mut self) {
        let Some(mut child) = self.lock.program.take() else {
            return;
        };
        // It is stuck, so do not ask nicely.
        if let Err(err) = kill_process_group(Pid::from_child(&child), Signal::KILL) {
            debug!(%err, "could not stop the lock program");
        }
        std::thread::spawn(move || child.wait());
    }

    /// Run after every batch of events.
    pub fn update_lock(&mut self) {
        if !self.lock.locked {
            return;
        }
        for id in self.monitors.ids() {
            self.resize_lock_surface(id);
        }
        let screens = self
            .monitors
            .enabled_iter()
            .map(|monitor| &monitor.lock_screen);
        let ready: Vec<_> = screens.filter_map(LockScreen::is_ready).collect();
        if !ready.is_empty() && ready.iter().all(|ready| *ready) {
            self.cover();
        }
        if self.is_hidden() {
            if let Some(confirmation) = self.lock.confirmation.take() {
                confirmation.lock();
                self.report("Screen locked");
            }
        }
    }

    /// Whether the windows are really gone from the screen.
    pub fn is_hidden(&self) -> bool {
        // On another virtual terminal nothing of this one can be seen.
        let paused = self.screen.is_off() || self.backend.as_ref().is_some_and(|b| b.is_paused());
        let hidden = self
            .monitors
            .enabled_iter()
            .all(|monitor| monitor.lock_screen.drawn && !monitor.frame_pending);
        self.lock.covered && (hidden || paused)
    }

    fn cover(&mut self) {
        if !self.lock.covered {
            self.lock.covered = true;
            self.monitors.redraw_all();
        }
    }

    fn unlock_screen(&mut self) {
        self.lock.locked = false;
        self.lock.covered = false;
        self.lock.owner = None;
        self.lock.missing = 0;
        self.lock.reported_missing = false;
        for monitor in self.monitors.iter_mut() {
            monitor.lock_screen = LockScreen::default();
        }
        if let Some(timer) = self.lock.check.take() {
            self.loop_handle.remove(timer);
        }
        self.monitors.redraw_all();
        watcher::set_locked(false);
        self.report("Screen unlocked");
    }

    /// Take input away from whatever has it.
    fn drop_all_input(&mut self) {
        self.touch_cancelled();
        self.touchpad_cancelled();
        self.pen_left(self.now());
        self.dismiss_popups();
        self.input.pressed_on = None;
        for monitor in self.monitors.iter_mut() {
            monitor.separator_drag = None;
            monitor.overview.end();
        }
        self.focused_layer = None;
        self.cursor.status = CursorImageStatus::default_named();
        let serial = SERIAL_COUNTER.next_serial();
        let time = self.now().as_millis() as u32;
        let (keyboard, pointer, touch) = (
            self.input.keyboard.clone(),
            self.input.pointer.clone(),
            self.input.touch.clone(),
        );
        keyboard.unset_grab(self);
        pointer.unset_grab(self, serial, time);
        touch.unset_grab(self);
    }

    /// Keep the lock screen of a screen above the on-screen keyboard, which would otherwise hide
    /// the password field of some.
    fn resize_lock_surface(&mut self, id: MonitorId) {
        let Some(monitor) = self.monitors.get(id) else {
            return;
        };
        let Some(surface) = monitor.lock_screen.surface.as_ref().filter(|s| s.alive()) else {
            return;
        };
        let size = monitor.output_size();
        // It has to start in the corner, so only what is below it can be left out.
        let height = self
            .unreserved_area(monitor, true)
            .map_or(size.h, |area| area.loc.y + area.size.h);
        let size = (size.w, height).into();
        if monitor.lock_screen.size != Some(size) {
            surface.with_pending_state(|state| {
                state.size = Some((size.w as u32, size.h as u32).into());
            });
            surface.send_configure();
            if let Some(monitor) = self.monitors.get_mut(id) {
                monitor.lock_screen.size = Some(size);
            }
        }
    }

    /// Give the lock screen the keyboard, or nobody while there is none.
    pub fn focus_lock_screen(&mut self) {
        let keyboard = self.input.keyboard.clone();
        // An input method must not come between the password and the lock screen.
        if keyboard.is_grabbed() {
            keyboard.unset_grab(self);
        }
        // Any of them will do if there is none on the screen in use.
        let surface = self
            .monitors
            .from_in_use()
            .find_map(|monitor| monitor.lock_screen.surface())
            .cloned();
        self.activation.person_is_at(surface.as_ref());
        if keyboard.current_focus() != surface {
            keyboard.set_focus(self, surface, SERIAL_COUNTER.next_serial());
        }
    }

    /// What is under a point on a locked screen.
    pub fn lock_surface_under(
        &self,
        monitor: &Monitor,
        point: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let kind = WindowSurfaceType::ALL;
        let layers = self.layers_over_lock(monitor);
        let layer = layers.into_iter().find_map(|(layer, origin)| {
            let (surface, offset) = layer.surface_under(point - origin, kind)?;
            Some((surface, origin + offset.to_f64()))
        });
        layer.or_else(|| {
            let (surface, origin) =
                under_from_surface_tree(monitor.lock_screen.surface()?, point, (0, 0), kind)?;
            Some((surface, origin.to_f64()))
        })
    }

    /// Tell what is on a locked screen that it is time to draw the next frame.
    pub fn send_lock_frames(
        &self,
        monitor: &Monitor,
        output: &Output,
        now: Duration,
        drawn: &RenderElementStates,
    ) -> Waiting {
        let mut waiting = Waiting::default();
        for (layer, _) in self.layers_over_lock(monitor) {
            layer.with_surfaces(|surface, data| waiting.take(surface, data, drawn));
            layer.send_frame(output, now, None, |_, _| Some(output.clone()));
        }
        if let Some(surface) = monitor.lock_screen.surface() {
            with_surfaces_surface_tree(surface, |s, data| waiting.take(s, data, drawn));
            send_frames_surface_tree(surface, output, now, None, |_, _| Some(output.clone()));
        }
        waiting
    }

    /// Whether this surface may show and get touches while the screen is locked,
    /// apart from the lock screen itself.
    pub fn is_allowed_over_lock(&self, surface: &WlSurface) -> bool {
        surface
            .client()
            .is_some_and(|client| self.is_own_on_screen_keyboard(&client))
    }

    /// Layers to draw and to touch, with the space of those that are hidden given up.
    pub fn layers_over_lock(&self, monitor: &Monitor) -> Vec<(LayerSurface, Point<f64, Logical>)> {
        let mut layers = monitor.layers(&ABOVE);
        layers.retain(|(layer, _)| self.is_allowed_over_lock(layer.wl_surface()));
        let screen = monitor.output_size().h;
        for (layer, origin) in &mut layers {
            let area = Rectangle::new(origin.to_i32_round(), layer.bbox().size);
            origin.y += f64::from(drop_to_edge(layer, area, screen));
        }
        layers
    }
}

impl SessionLockHandler for App {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.lock.manager
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        if self.lock.owner.is_some() {
            // Dropping the confirmation refuses.
            debug!("the screen is already locked");
            return;
        }
        self.lock.owner = Some(confirmation.ext_session_lock().clone());
        self.lock.attempts = 0;
        self.lock.missing = 0;
        self.lock.reported_missing = false;
        self.lock.confirmation = Some(confirmation);
        if self.lock.locked {
            // This one takes over from a lock program that died, or from tapwm.
            return;
        }
        self.begin_lock();
        let timer = Timer::from_duration(DRAWING_TIME);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            if app.lock.locked {
                app.cover();
            }
            TimeoutAction::Drop
        });
        if timer.is_err() {
            self.cover();
        }
    }

    /// Smithay calls this even if the program never had the lock, so it is dealt
    /// with below instead.
    fn unlock(&mut self) {}

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        let owner = self.lock.owner.as_ref().and_then(Resource::client);
        if owner.is_none() || surface.wl_surface().client() != owner {
            return;
        }
        let monitor = self.monitors.with_output(&output);
        let Some(id) = monitor.map(|monitor| monitor.id) else {
            return;
        };
        if let Some(monitor) = self.monitors.get_mut(id) {
            with_states(surface.wl_surface(), |states| monitor.send_scale(states));
            monitor.lock_screen.surface = Some(surface);
            monitor.lock_screen.size = None;
        }
        self.resize_lock_surface(id);
    }
}

delegate_global_dispatch!(App: [ExtSessionLockManagerV1: SessionLockManagerGlobalData] => SessionLockManagerState);
delegate_dispatch!(App: [ExtSessionLockManagerV1: ()] => SessionLockManagerState);
delegate_dispatch!(App: [ExtSessionLockSurfaceV1: ExtLockSurfaceUserData] => SessionLockManagerState);

impl Dispatch<ExtSessionLockV1, SessionLockState> for App {
    fn request(
        app: &mut Self,
        client: &Client,
        resource: &ExtSessionLockV1,
        request: Request,
        data: &SessionLockState,
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let unlock = matches!(request, Request::UnlockAndDestroy)
            && app.lock.owner.as_ref() == Some(resource)
            && app.lock.confirmation.is_none();
        <SessionLockManagerState as Dispatch<ExtSessionLockV1, SessionLockState, App>>::request(
            app, client, resource, request, data, display, data_init,
        );
        if unlock {
            app.unlock_screen();
        }
    }

    fn destroyed(
        app: &mut Self,
        _client: ClientId,
        resource: &ExtSessionLockV1,
        _data: &SessionLockState,
    ) {
        if app.lock.owner.as_ref() != Some(resource) {
            return;
        }
        // It ended without unlocking.
        app.lock.owner = None;
        for monitor in app.monitors.iter_mut() {
            monitor.lock_screen.surface = None;
        }
        app.lock.confirmation = None;
        app.cover();
        app.monitors.redraw_all();
        app.report("Lock program ended, starting it again");
        app.check_lock_program_soon();
    }
}
