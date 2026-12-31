//! Compositor state and the per-iteration bookkeeping that ties it together.

use std::{
    error::Error,
    ffi::OsString,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, OnceLock},
    time::Duration,
};

use smithay::{
    backend::renderer::element::Id,
    desktop::{
        layer_map_for_output,
        space::SpaceElement,
        utils::{send_frames_surface_tree, with_surfaces_surface_tree},
        LayerSurface, PopupGrab, PopupManager, PopupUngrabStrategy, Window,
    },
    input::{pointer::CursorImageStatus, SeatState},
    output::{Mode, PhysicalProperties, Subpixel},
    reexports::{
        calloop::{
            generic::Generic,
            timer::{TimeoutAction, Timer},
            EventLoop, Interest, LoopHandle, LoopSignal, Mode as PollMode, PostAction,
        },
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::wl_surface::WlSurface,
            Client, Display, DisplayHandle, Resource,
        },
    },
    utils::{Clock, IsAlive, Logical, Monotonic, Physical, Point, Rectangle, Size, SERIAL_COUNTER},
    wayland::{
        compositor::{with_states, CompositorClientState},
        seat::WaylandFocus,
        shell::xdg::{XdgToplevelSurfaceData, XdgToplevelSurfaceRoleAttributes},
        socket::ListeningSocketSource,
    },
};
use tapdraw::Watch;
use tracing::{debug, info, warn};

use crate::{
    activation::Activation,
    backend::{Backend, Drawn},
    bar,
    capture::Capture,
    colors,
    config::{Config, Pinch},
    foreign::Foreign,
    idle::Idle,
    input::Input,
    input_method::InputMethod,
    keyboards::Keyboards,
    labels::Labels,
    layers::{is_empty_page, ABOVE, BELOW},
    lock::Lock,
    monitors::{Monitor, MonitorId, Monitors, Side},
    overview::{self, Group},
    power_button::Power,
    problems::Problems,
    protocols::Protocols,
    render::{Cursor, OverviewParts},
    screen::Screen,
    settings::{Options, Settings},
    shortcut_label::ShortcutLabel,
    shortcuts::Shortcuts,
    sleep::Sleep,
    start::Purpose,
    text_input::{self, TextFields},
    toplevels::Toplevels,
    virtual_keyboard::VirtualKeyboards,
    wallpaper::Wallpaper,
    x11::X11,
};

/// Windows that are off screen are told to draw this long after they last did, so that apps
/// which wait for a frame before doing anything else do not hang.
const HIDDEN_FRAME_INTERVAL: Duration = Duration::from_secs(1);

/// How long to wait for the rest when a settings file changes.
const SETTLING_TIME: Duration = Duration::from_millis(50);

/// Connects the parts of tapwm. What belongs to one job is in the type for that job.
pub struct App {
    pub display: DisplayHandle,
    pub loop_handle: LoopHandle<'static, App>,
    pub loop_signal: LoopSignal,
    pub socket_name: OsString,
    pub clock: Clock<Monotonic>,
    pub backend: Option<Backend>,
    pub settings: Settings,
    pub protocols: Protocols,

    pub monitors: Monitors,
    /// Windows that exist but have not drawn anything yet.
    pub unmapped: Vec<Window>,
    pub popups: PopupManager,
    pub popup_grab: Option<PopupGrab<App>>,
    /// A panel that was touched and wants the keyboard.
    pub focused_layer: Option<LayerSurface>,
    pub toplevels: Toplevels,
    pub activation: Activation,
    pub foreign: Foreign,

    pub input: Input,
    pub keyboards: Keyboards,
    pub virtual_keyboards: VirtualKeyboards,
    pub input_method: InputMethod,
    pub text_fields: TextFields,
    pub shortcuts: Shortcuts,

    pub cursor: Cursor,
    pub overview_parts: OverviewParts,
    pub labels: Labels,
    pub problems: Problems,
    pub shortcut_label: ShortcutLabel,
    /// Marks the active one of two windows.
    pub active_line: Id,
    /// Windows that are off screen are told to draw in a moment.
    hidden_frames_planned: bool,

    pub screen: Screen,
    pub capture: Capture,
    pub wallpaper: Wallpaper,
    pub lock: Lock,
    pub idle: Idle,
    pub sleep: Sleep,
    pub power: Power,
    pub x11: X11,
}

impl App {
    /// Set up all Wayland state and start listening on a new socket.
    pub fn new(
        event_loop: &EventLoop<'static, App>,
        options: Options,
    ) -> Result<Self, Box<dyn Error>> {
        let settings = Settings::new(options);
        let display: Display<App> = Display::new()?;
        let dh = display.handle();
        let loop_handle = event_loop.handle();

        let socket = ListeningSocketSource::new_auto().map_err(|err| {
            format!(
                "{err}. It has to be a directory only you can access, which systemd-logind \
                 and elogind create at login. Without them, see \
                 docs/without-systemd.md."
            )
        })?;
        let socket_name = socket.socket_name().to_os_string();
        info!(socket = ?socket_name, "listening");
        loop_handle.insert_source(socket, |stream, _, app| {
            app.add_client(stream, Arc::new(ClientState::new(false)));
        })?;
        loop_handle.insert_source(
            Generic::new(display, Interest::READ, PollMode::Level),
            |_, display, app| {
                dispatch_clients(display, app)?;
                Ok(PostAction::Continue)
            },
        )?;

        let mut seats = SeatState::new();
        let input = Input::new(&dh, &mut seats, &settings.config.gestures)?;

        Screen::create_globals(&dh);
        Capture::create_globals(&dh);
        Foreign::create_globals(&dh);
        text_input::create_global(&dh);
        bar::create_global(&dh);

        let mut app = Self {
            loop_signal: event_loop.get_signal(),
            socket_name,
            clock: Clock::new(),
            backend: None,
            monitors: Monitors::new(settings.config.separator_width),
            settings,

            unmapped: Vec::new(),
            popups: PopupManager::default(),
            popup_grab: None,
            focused_layer: None,
            toplevels: Toplevels::new(&dh),
            lock: Lock::new(&dh),
            idle: Idle::new(&dh, loop_handle.clone()),
            protocols: Protocols::new(&dh, seats),
            activation: Activation::new(&dh),
            foreign: Foreign::default(),

            input,
            keyboards: Keyboards::default(),
            virtual_keyboards: VirtualKeyboards::default(),
            input_method: InputMethod::default(),
            text_fields: TextFields::default(),
            shortcuts: Shortcuts::default(),

            cursor: Cursor::new(),
            overview_parts: OverviewParts::default(),
            labels: Labels::default(),
            problems: Problems::default(),
            shortcut_label: ShortcutLabel::default(),
            active_line: Id::new(),
            hidden_frames_planned: false,

            screen: Screen::default(),
            capture: Capture::default(),
            wallpaper: Wallpaper::default(),
            sleep: Sleep::default(),
            power: Power::default(),
            x11: X11::default(),
            loop_handle,
            display: dh,
        };
        app.monitors
            .tablet_mut()
            .set_timings(&app.settings.config.animations);
        Ok(app)
    }

    /// A program has connected.
    pub fn add_client(&mut self, stream: UnixStream, state: Arc<ClientState>) {
        match self.display.insert_client(stream, state.clone()) {
            Ok(client) => {
                if let Ok(credentials) = client.get_credentials(&self.display) {
                    let _ = state.program.set(program_name(credentials.pid));
                    let _ = state.process.set(credentials.pid);
                }
            }
            Err(err) => warn!(%err, "could not accept client"),
        }
    }

    pub fn now(&self) -> Duration {
        self.clock.now().into()
    }

    /// Update the size of a nested screen.
    pub fn resize_output(&mut self, size: Size<i32, Physical>) {
        let tablet = self.monitors.tablet();
        if let Some(output) = &tablet.output {
            let mode = Mode {
                size,
                refresh: 60_000,
            };
            output.change_current_state(Some(mode), None, None, None);
            output.set_preferred(mode);
            self.output_resized(tablet.id);
        }
    }

    pub fn output_resized(&mut self, id: MonitorId) {
        self.place_monitors();
        let Some(monitor) = self.monitors.get(id) else {
            return;
        };
        let size = monitor.output_size();
        if id == self.monitors.tablet().id {
            self.input.set_screen(f64::from(size.w), f64::from(size.h));
        }
        if let Some(output) = &monitor.output {
            layer_map_for_output(output).arrange();
        }
        let usable = self.unreserved_area(monitor, false);
        if let Some(monitor) = self.monitors.get_mut(id) {
            monitor.usable = usable.unwrap_or_else(|| Rectangle::from_size(size));
            // They no longer fit where they were.
            monitor.panels.jump();
        }
        self.resize_windows(id);
    }

    /// Fit all windows to the usable part of a screen. Those on the strip get
    /// their new size from `update_focus`.
    pub fn resize_windows(&mut self, id: MonitorId) {
        let is_in_use = id == self.monitors.in_use().id;
        let Some(monitor) = self.monitors.get_mut(id) else {
            return;
        };
        monitor.fit_strip(self.settings.config.vertical_split_in_portrait);
        if is_in_use {
            for window in self.unmapped.iter().filter(|w| is_configured(w)) {
                monitor.configure_new(window, &self.settings.config.floating_apps);
            }
        }
    }

    /// Use this settings file and the color file next to it, now and whenever they change.
    pub fn watch_config(&mut self, path: PathBuf) {
        let color_path = colors::path(&path);
        if let Err(err) = self.watch_files(vec![path.clone(), color_path.clone()]) {
            warn!(%err, "changes to the settings are not noticed until the next start");
        }
        self.settings.use_files(path, color_path);
        self.reload_config();
    }

    fn watch_files(&self, paths: Vec<PathBuf>) -> Result<(), Box<dyn Error>> {
        let source = Generic::new(Watch::new(paths)?, Interest::READ, PollMode::Level);
        self.loop_handle
            .insert_source(source, |_, watch, app| {
                app.plan_reload();
                Ok(match watch.read() {
                    Ok(()) => PostAction::Continue,
                    Err(err) => {
                        warn!(%err, "changes to the settings are no longer noticed");
                        PostAction::Remove
                    }
                })
            })
            .map_err(|err| err.error)?;
        Ok(())
    }

    fn plan_reload(&mut self) {
        if self.settings.reload_planned {
            return;
        }
        let timer = Timer::from_duration(SETTLING_TIME);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.settings.reload_planned = false;
            app.reload_config();
            TimeoutAction::Drop
        });
        self.settings.reload_planned = timer.is_ok();
    }

    /// Change something in the settings file, and use it.
    pub fn change_setting(&mut self, name: &str, value: &str) {
        if self.settings.write(name, value) {
            self.reload_config();
        }
    }

    fn reload_config(&mut self) {
        let changes = self.settings.read_changes();
        if let Some(text) = &changes.config {
            self.use_settings(text);
        }
        if changes.config.is_some() || changes.colors {
            self.use_colors();
        }
    }

    pub fn desktop_theme_changed(&mut self, light: bool) {
        if self.settings.prefer_light(light) {
            self.use_colors();
        }
    }

    fn use_colors(&mut self) {
        self.settings.mix_colors();
        self.monitors.redraw_all();
    }

    fn use_settings(&mut self, text: &str) {
        let path = self.settings.path().map(Path::to_owned);
        let (config, mut problems) = Config::parse(text);
        problems.extend(self.wallpaper_problem(&config));
        for problem in &problems {
            warn!(?path, "problem in settings: {problem}");
        }
        if let Some(path) = &path {
            self.show_problems(path, problems);
        }
        info!(?path, "settings loaded");
        self.input.set_gestures(&config.gestures);
        let before = std::mem::replace(&mut self.settings.config, config);
        if self.settings.config.when_unused != before.when_unused {
            self.plan_steps_anew();
        }
        if self.settings.config.on_screen_keyboard_auto != before.on_screen_keyboard_auto {
            self.show_keys_as_newly_set(before.on_screen_keyboard_auto);
        }
        if !self.settings.config.show_touches {
            self.input.touches.clear();
        }
        for monitor in self.monitors.iter_mut() {
            monitor.strip.set_gap(self.settings.config.separator_width);
            monitor.set_timings(&self.settings.config.animations);
            if let Some(output) = &monitor.output {
                layer_map_for_output(output).arrange();
            }
        }
        for id in self.monitors.ids() {
            self.resize_windows(id);
        }
        self.use_monitor_settings(&before);
        self.update_wallpaper();
        if let Some(Backend::Tty(tty)) = &mut self.backend {
            tty.configure_touchpads(&self.settings.config.touchpad);
        }
        self.follow_tablet();
    }

    /// Tell all windows and panels on a screen how finely to draw.
    pub fn scale_changed(&self, id: MonitorId) {
        let Some(monitor) = self.monitors.get(id) else {
            return;
        };
        let is_in_use = id == self.monitors.in_use().id;
        let new = self.unmapped.iter().filter(|_| is_in_use);
        for window in monitor.windows_here().chain(new) {
            window.with_surfaces(|_, states| monitor.send_scale(states));
        }
        let above = monitor.layers(&ABOVE).into_iter();
        for (layer, _) in above.chain(monitor.layers(&BELOW)) {
            layer.with_surfaces(|_, states| monitor.send_scale(states));
        }
        if let Some(surface) = monitor.lock_screen.surface() {
            with_surfaces_surface_tree(surface, |_, states| monitor.send_scale(states));
        }
    }

    /// The surface under a point on a screen, and where that surface starts.
    pub fn surface_under(
        &self,
        monitor: &Monitor,
        point: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        if self.lock.is_locked() {
            return self.lock_surface_under(monitor, point);
        }
        let above = monitor.layer_surface_under(&ABOVE, point);
        // Windows are pictures then, but panels work as usual. So they are when a bar makes
        // them small.
        if monitor.overview.is_open() || monitor.bar.has_room() {
            return above;
        }
        above
            .or_else(|| monitor.window_surface_under(point))
            .or_else(|| monitor.layer_surface_under(&BELOW, point))
    }

    /// Find a window by its main surface, whether or not it is showing yet.
    pub fn window_for(&self, surface: &WlSurface) -> Option<&Window> {
        self.monitors
            .windows()
            .chain(&self.unmapped)
            .find(|w| w.wl_surface().as_deref() == Some(surface))
    }

    /// Show a window now that it has something to show.
    pub fn map_window(&mut self, window: Window) {
        self.unmapped.retain(|w| *w != window);
        let monitor = self.monitors.in_use();
        let id = monitor.id;
        monitor.enter(&window);
        self.report(&format!("Window opened: {}", title(&window)));
        self.place_new(window);
        self.leave_overview(id);
        self.monitors.redraw(id);
    }

    /// Take a window off the screen.
    pub fn unmap_window(&mut self, window: &Window) {
        let now = self.now();
        let Some(monitor) = self.monitors.holding_mut(window) else {
            return;
        };
        if monitor.take_window(window, now) {
            if let Some(output) = &monitor.output {
                window.output_leave(output);
            }
            monitor.needs_redraw = true;
            self.report("Window closed");
        }
    }

    /// Bring a window to the front.
    pub fn go_to(&mut self, window: &Window) {
        let now = self.now();
        if let Some(monitor) = self.monitors.holding_mut(window) {
            monitor.go_to(window, now);
            let id = monitor.id;
            self.monitors.use_one(id);
        }
        self.focused_layer = None;
        // It may have been picked in the overview of another screen.
        self.leave_all_overviews();
    }

    pub fn close_window(&mut self, window: &Window) {
        let now = self.now();
        for monitor in self.monitors.iter_mut() {
            monitor.overview.dismiss(window, now);
        }
        if let Some(toplevel) = window.toplevel() {
            toplevel.send_close();
        }
        self.monitors.redraw_all();
    }

    /// Open the overview on the screen in use, or go back from it.
    pub fn toggle_overview(&mut self) {
        let monitor = self.monitors.in_use();
        let id = monitor.id;
        if monitor.overview.is_open() {
            self.go_back_from_overview(id);
        } else {
            self.open_overview(id);
        }
    }

    /// Leave it for the window in the middle if the user moved there, or for where it was opened.
    pub fn go_back_from_overview(&mut self, id: MonitorId) {
        let monitor = self.monitors.get(id);
        match monitor.and_then(|m| m.overview.chosen()).cloned() {
            Some(window) => self.go_to(&window),
            None => self.leave_overview(id),
        }
    }

    fn open_overview(&mut self, id: MonitorId) {
        self.leave_all_overviews();
        self.dismiss_popups();
        let now = self.now();
        if let Some(monitor) = self.monitors.get_mut(id) {
            monitor.open_overview(now);
            monitor.needs_redraw = true;
        }
        // It ends right away if there are no windows at all.
        self.arrange_overview(id, now);
        let monitor = self.monitors.get(id);
        if monitor.is_some_and(|monitor| monitor.overview.is_open()) {
            self.report("Overview opened");
        }
    }

    /// Fingers begin to pinch in to open the overview, or out to go back.
    pub fn begin_overview_pinch(&mut self, id: MonitorId, pinch: Pinch, from_touch: bool) {
        let Some(monitor) = self.monitors.get(id) else {
            return;
        };
        match (pinch, monitor.overview.is_open()) {
            (Pinch::In, false) => self.open_overview(id),
            (Pinch::Out, true) => {
                // Spreading the fingers over a window goes to that one.
                let target = from_touch.then(|| self.window_between_fingers()).flatten();
                match target {
                    Some(window) => self.go_to(&window),
                    None => self.go_back_from_overview(id),
                }
            }
            _ => return,
        }
        if let Some(monitor) = self.monitors.get_mut(id) {
            monitor.overview.begin_pinch(pinch);
        }
    }

    /// In the overview, the window of the tablet in the middle of the fingers.
    fn window_between_fingers(&self) -> Option<Window> {
        let middle = self.input.middle_of_fingers()?;
        let tablet = self.monitors.tablet();
        let window = tablet.overview.item_at(middle, self.now())?;
        tablet.holds(&window).then_some(window)
    }

    /// The fingers lifted. If they did not get far `enough`, all goes back to how it was.
    pub fn end_overview_pinch(&mut self, id: MonitorId, enough: bool) {
        let now = self.now();
        let Some(monitor) = self.monitors.get_mut(id) else {
            return;
        };
        match (monitor.overview.end_pinch(now), enough) {
            (Some(Pinch::In), false) => self.leave_overview(id),
            (Some(Pinch::Out), false) => self.open_overview(id),
            _ => {}
        }
    }

    /// Let the windows of a screen move back, with the focused one on screen.
    pub fn leave_overview(&mut self, id: MonitorId) {
        let now = self.now();
        let monitor = self.monitors.get_mut(id);
        if monitor.is_some_and(|monitor| monitor.leave_overview(now)) {
            self.report("Overview closed");
        }
    }

    fn leave_all_overviews(&mut self) {
        for id in self.monitors.ids() {
            self.leave_overview(id);
        }
    }

    fn arrange_overview(&mut self, id: MonitorId, now: Duration) {
        let monitor = self.monitors.get(id);
        let Some(monitor) = monitor.filter(|monitor| monitor.overview.is_showing()) else {
            return;
        };
        let groups = self.overview_groups(monitor);
        self.overview_parts.prepare(&groups);
        if let Some(monitor) = self.monitors.get_mut(id) {
            monitor.overview.arrange(&groups, now);
        }
    }

    /// What the overview on a screen shows: the windows that are `here`, and those of the other
    /// screens in a part at the side where that screen is.
    fn overview_groups(&self, here: &Monitor) -> Vec<Group<Window>> {
        let others = self.monitors.iter().filter(|other| other.id != here.id);
        let others: Vec<_> = others.collect();
        let from = here.area();
        let sides: Vec<_> = others
            .iter()
            .map(|other| Side::between(from, other.area()))
            .collect();
        let (area, zones) = overview::divide(here.usable.to_f64(), &sides);
        let mut groups = vec![Group {
            monitor: here.id,
            pages: here.overview_pages(),
            size: here.usable.size.to_f64(),
            area,
            header: 0.0,
            footer: self.settings.config.overview.room_in_row(),
            current: here.strip.focused_page(),
        }];
        for (other, area) in others.into_iter().zip(zones) {
            groups.push(Group {
                monitor: other.id,
                pages: other.overview_pages(),
                size: other.usable.size.to_f64(),
                area,
                header: self.name_room(),
                footer: self.settings.config.overview.room(),
                current: other.strip.focused_page(),
            });
        }
        groups
    }

    /// Close any open menu.
    pub fn dismiss_popups(&mut self) {
        if let Some(mut grab) = self.popup_grab.take() {
            if !grab.has_ended() {
                grab.ungrab(PopupUngrabStrategy::All);
            }
            self.monitors.redraw_all();
        }
    }

    /// Give the keyboard to the focused window of the screen in use.
    fn update_focus(&mut self) {
        if self.lock.is_locked() {
            self.focus_lock_screen();
            return;
        }
        if self
            .popup_grab
            .as_ref()
            .is_some_and(|grab| grab.has_ended())
        {
            self.popup_grab = None;
        }
        let monitor = self.monitors.in_use();
        // Home stays there when the strip leaves it, but keys are for the window then.
        let is_on_empty = monitor.strip.focused_page() == monitor.strip.empty_page();
        let is_done = |layer: &LayerSurface| {
            !layer.alive() || (!is_on_empty && is_empty_page(layer.wl_surface()))
        };
        if self.focused_layer.as_ref().is_some_and(is_done) {
            self.focused_layer = None;
        }
        let surface = self
            .exclusive_layer()
            .or_else(|| self.focused_layer.clone())
            .map(|layer| layer.wl_surface().clone())
            .or_else(|| {
                if monitor.overview.is_open() {
                    return None;
                }
                let focused = monitor.focused_window();
                let window = || focused.and_then(|w| w.wl_surface().map(|s| s.into_owned()));
                let list = || {
                    monitor
                        .list_of_apps()
                        .map(|layer| layer.wl_surface().clone())
                };
                window().or_else(list)
            });
        self.activation.person_is_at(surface.as_ref());
        if let Some(grab) = &self.popup_grab {
            let root = grab
                .current_grab()
                .and_then(|s| self.root_window_surface(&s));
            if root == surface {
                // The menu has the keyboard until it closes.
                return;
            }
            self.dismiss_popups();
        }
        if self.input.keyboard.current_focus() != surface {
            let keyboard = self.input.keyboard.clone();
            keyboard.set_focus(self, surface, SERIAL_COUNTER.next_serial());
        }
    }

    /// The window surface that a popup, or the window itself, belongs to.
    pub fn root_window_surface(&self, surface: &WlSurface) -> Option<WlSurface> {
        match self.popups.find_popup(surface) {
            Some(popup) => smithay::desktop::find_popup_root_surface(&popup).ok(),
            None => Some(surface.clone()),
        }
    }

    /// Run after every batch of events: tidy up, draw if needed, and send
    /// everything to clients.
    pub fn after_dispatch(&mut self) {
        self.popups.cleanup();
        for id in self.monitors.ids() {
            if let Some(output) = self.monitors.output_of(id) {
                layer_map_for_output(output).cleanup();
            }
            self.update_usable_area(id);
        }
        let in_use = self.monitors.in_use().id;
        for monitor in self.monitors.iter_mut() {
            monitor.update_windows(monitor.id == in_use);
        }
        self.update_focus();
        self.update_toplevels();
        self.update_shortcut_target();
        for id in self.monitors.ids() {
            self.update_bar(id);
        }
        let monitor = self.monitors.with_pointer();
        let is_stale = monitor.needs_redraw && !monitor.strip.is_dragging();
        if self.cursor.visible && is_stale {
            self.refresh_pointer_focus();
        }
        self.update_lock();
        self.update_idle();
        for id in self.monitors.ids() {
            self.draw_if_needed(id);
        }
        self.update_sleep();
        self.take_pictures();
        self.activation.end_batch();
        if let Err(err) = self.display.flush_clients() {
            warn!(%err, "could not flush clients");
        }
    }

    /// Whether the next frame of a screen will differ even if nothing else happens.
    pub fn is_moving(&self, monitor: &Monitor) -> bool {
        monitor.is_moving(&self.settings.config.animations)
            || (monitor.id == self.monitors.tablet().id
                && (self.input.touches.is_fading() || self.shortcut_label.is_fading()))
    }

    fn draw_if_needed(&mut self, id: MonitorId) {
        let Some(monitor) = self.monitors.get(id) else {
            return;
        };
        if monitor.frame_pending || !(monitor.needs_redraw || self.is_moving(monitor)) {
            return;
        }
        let now = self.now();
        self.update_panels(id, now);
        let is_tablet = id == self.monitors.tablet().id;
        let Some(monitor) = self.monitors.get_mut(id) else {
            return;
        };
        if monitor.strip.waiting_for().all(has_caught_up) {
            monitor.strip.stop_waiting(now);
        }
        monitor.strip.tick(now);
        monitor.tick_bar(&self.settings.config.animations, now);
        monitor.tick_floats(now);
        if is_tablet {
            self.input.touches.tick(now);
            self.shortcut_label.tick(now);
        }
        monitor.needs_redraw = false;
        self.arrange_overview(id, now);
        self.update_labels(id);
        self.update_problems(id);
        let Some((backend, scene)) = self.scene(id, now) else {
            return;
        };
        match backend.draw(&scene) {
            Ok(Drawn::Not) => {}
            Ok(drawn) => {
                if drawn == Drawn::Queued {
                    self.monitors.set_frame_pending(id, true);
                } else {
                    self.wait_one_frame(id);
                }
                if let Some(monitor) = self.monitors.get_mut(id) {
                    monitor.lock_screen.drawn = self.lock.is_covered();
                }
                self.capture.drawn(id);
                self.send_visible_frames(id);
            }
            Err(err) => {
                warn!(%err, "could not draw a frame");
                self.monitors.redraw(id);
                self.wait_one_frame(id);
            }
        }
    }

    /// Hold off drawing for one refresh, for when the display will not tell us.
    fn wait_one_frame(&mut self, id: MonitorId) {
        let refresh = self
            .monitors
            .output_of(id)
            .and_then(|o| o.current_mode())
            .map_or(60_000, |mode| mode.refresh.max(1_000));
        let frame = Duration::from_secs_f64(1_000.0 / f64::from(refresh));
        let timer =
            self.loop_handle
                .insert_source(Timer::from_duration(frame), move |_, _, app| {
                    app.monitors.set_frame_pending(id, false);
                    TimeoutAction::Drop
                });
        self.monitors.set_frame_pending(id, timer.is_ok());
    }

    /// Tell windows on a screen that it is time to draw their next frame.
    fn send_visible_frames(&self, id: MonitorId) {
        let Some(monitor) = self.monitors.get(id) else {
            return;
        };
        let Some(output) = &monitor.output else {
            return;
        };
        let now = self.now();
        if self.lock.is_covered() {
            self.send_lock_frames(monitor, output, now);
            return;
        }
        let placed = monitor.strip.placed().map(|placed| placed.item);
        let on_strip = placed.filter(|window| monitor.shows_on_strip(window));
        let floats = monitor.visible_floats().map(|float| float.window);
        for window in on_strip.chain(floats) {
            window.send_frame(output, now, None, |_, _| Some(output.clone()));
        }
        let above = monitor.layers(&ABOVE).into_iter();
        for (layer, _) in above.chain(monitor.layers(&BELOW)) {
            layer.send_frame(output, now, None, |_, _| Some(output.clone()));
        }
        let has_pointer = self.monitors.with_pointer().id == id;
        if let (CursorImageStatus::Surface(surface), true) = (&self.cursor.status, has_pointer) {
            send_frames_surface_tree(surface, output, now, None, |_, _| Some(output.clone()));
        }
    }

    /// Whether a screen, or a recording, changes when a window of that screen draws.
    pub fn shows_window(&self, monitor: &Monitor, window: &Window) -> bool {
        self.capture.records(window)
            || (!self.lock.is_covered()
                && (monitor.floats.contains(window) || monitor.shows_on_strip(window)))
    }

    /// Something has drawn. If it cannot be seen, let it do so again after a while.
    pub fn plan_hidden_frames(&mut self) {
        if self.hidden_frames_planned {
            return;
        }
        let timer = Timer::from_duration(HIDDEN_FRAME_INTERVAL);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.hidden_frames_planned = false;
            let now = app.now();
            for monitor in app.monitors.iter() {
                monitor.send_hidden_frames(now);
            }
            TimeoutAction::Drop
        });
        self.hidden_frames_planned = timer.is_ok();
    }

    /// Start a program as a client of this compositor.
    pub fn spawn(&self, command: &str) {
        match self.start(command, Purpose::Other) {
            Ok((child, _)) => wait_for(child),
            Err(err) => warn!(command, %err, "could not start program"),
        }
    }

    pub fn run_in_background(&self, command: &mut Command) {
        match command.spawn() {
            Ok(child) => wait_for(child),
            Err(err) => warn!(?command, %err, "could not start program"),
        }
    }

    /// Note that something happened, in the log and to the command that the
    /// settings file has for it.
    pub fn report(&self, event: &str) {
        info!("{event}");
        if self.settings.config.event_command.is_empty() {
            return;
        }
        let command = &self.settings.config.event_command;
        self.run_in_background(self.shell(command).env("TAPWM_EVENT", event));
    }

    /// The name and process id of the program that a surface comes from, for the log.
    pub fn program_of(&self, surface: &WlSurface) -> String {
        let client = self.display.get_client(surface.id());
        let client = client.ok();
        let state = client.as_ref().and_then(|c| c.get_data::<ClientState>());
        let program = state.and_then(|state| state.program.get());
        program.cloned().unwrap_or_default()
    }

    pub fn quit(&self) {
        self.loop_signal.stop();
    }
}

/// `Display::dispatch_clients` needs `&mut Display`, which calloop only hands
/// out through an unsafe call.
#[allow(unsafe_code)]
fn dispatch_clients(
    display: &mut smithay::reexports::calloop::generic::NoIoDrop<Display<App>>,
    app: &mut App,
) -> std::io::Result<()> {
    // SAFETY: the display is not dropped here, only dispatched.
    unsafe { display.get_mut() }.dispatch_clients(app)?;
    Ok(())
}

/// The name and process id of a program, for the log.
fn program_name(pid: i32) -> String {
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
    format!("{} ({pid})", name.trim_end())
}

/// Whether the window has been told its size yet.
pub fn is_configured(window: &Window) -> bool {
    window
        .toplevel()
        .is_some_and(|toplevel| toplevel.is_initial_configure_sent())
}

/// Something that the app has said about its window, or nothing.
fn described(
    window: &Window,
    what: impl FnOnce(&XdgToplevelSurfaceRoleAttributes) -> Option<String>,
) -> String {
    let Some(toplevel) = window.toplevel() else {
        return String::new();
    };
    with_states(toplevel.wl_surface(), |states| {
        let data = states.data_map.get::<XdgToplevelSurfaceData>()?;
        let data = data.lock().ok()?;
        what(&data)
    })
    .unwrap_or_default()
}

/// The title of a window, or the name of the app if it has none.
fn title(window: &Window) -> String {
    described(window, |data| {
        data.title.clone().or_else(|| data.app_id.clone())
    })
}

/// The title of a window, which may be empty.
pub fn window_title(window: &Window) -> String {
    described(window, |data| data.title.clone())
}

/// The name by which an app is known to the system.
pub fn app_id(window: &Window) -> String {
    described(window, |data| data.app_id.clone())
}

/// Whether the window has drawn itself at the last size it was given.
pub fn has_caught_up(window: &Window) -> bool {
    window.toplevel().is_none_or(|toplevel| {
        let wanted = toplevel.with_pending_state(|state| state.size);
        toplevel.current_state().size == wanted
    })
}

pub fn set_size(window: &Window, size: Size<i32, Logical>) {
    if let Some(toplevel) = window.toplevel() {
        toplevel.with_pending_state(|state| {
            state.size = Some(size);
            state.bounds = Some(size);
            state.states.set(xdg_toplevel::State::Maximized);
        });
    }
}

/// Tell a window how much of the screen to fill.
pub fn configure_size(window: &Window, size: Size<i32, Logical>) {
    set_size(window, size);
    if let Some(toplevel) = window.toplevel() {
        toplevel.send_pending_configure();
    }
}

/// Physical properties for a screen that is not a real monitor.
pub fn virtual_output() -> PhysicalProperties {
    PhysicalProperties {
        size: (0, 0).into(),
        subpixel: Subpixel::Unknown,
        make: "tapwm".into(),
        model: "virtual".into(),
    }
}

#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
    /// For the log.
    program: OnceLock<String>,
    /// Asking the system each time is slow.
    process: OnceLock<i32>,
    /// Whether the client connected through a security-context sandbox socket.
    pub sandboxed: bool,
}

impl ClientState {
    pub fn new(sandboxed: bool) -> Self {
        Self {
            sandboxed,
            ..Self::default()
        }
    }

    /// Say which program this is, for one that tapwm made the connection for. The system would
    /// answer that tapwm is at the other end.
    pub fn started(&self, command: &str, process: u32) {
        let name = command.split_whitespace().next().unwrap_or(command);
        let _ = self.program.set(name.into());
        let _ = self.process.set(process as i32);
    }

    /// The process id of a program.
    pub fn process_of(client: &Client) -> Option<i32> {
        client.get_data::<Self>()?.process.get().copied()
    }
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, reason: DisconnectReason) {
        let program = self.program.get().map_or("unknown", String::as_str);
        match reason {
            DisconnectReason::ConnectionClosed => debug!(program, "Program disconnected"),
            DisconnectReason::ProtocolError(err) => warn!(
                program,
                object = err.object_interface,
                code = err.code,
                "Disconnected a program that broke the rules: {}",
                err.message
            ),
        }
    }
}

/// Wait on a thread so finished programs do not linger as zombies.
fn wait_for(mut child: std::process::Child) {
    std::thread::spawn(move || child.wait());
}

/// Implements trivial `GlobalDispatch<I, ()>` for `App`, optionally gating `can_view`.
macro_rules! plain_global {
    ($($interface:ty),+ => |$client:ident| $can_view:expr) => {$(
        impl smithay::reexports::wayland_server::GlobalDispatch<$interface, ()> for crate::state::App {
            fn bind(
                _app: &mut Self,
                _display: &smithay::reexports::wayland_server::DisplayHandle,
                _client: &smithay::reexports::wayland_server::Client,
                resource: smithay::reexports::wayland_server::New<$interface>,
                _data: &(),
                data_init: &mut smithay::reexports::wayland_server::DataInit<'_, Self>,
            ) {
                data_init.init(resource, ());
            }

            fn can_view($client: smithay::reexports::wayland_server::Client, _data: &()) -> bool {
                $can_view
            }
        }
    )+};
    ($($interface:ty),+ $(,)?) => {$(
        impl smithay::reexports::wayland_server::GlobalDispatch<$interface, ()> for crate::state::App {
            fn bind(
                _app: &mut Self,
                _display: &smithay::reexports::wayland_server::DisplayHandle,
                _client: &smithay::reexports::wayland_server::Client,
                resource: smithay::reexports::wayland_server::New<$interface>,
                _data: &(),
                data_init: &mut smithay::reexports::wayland_server::DataInit<'_, Self>,
            ) {
                data_init.init(resource, ());
            }
        }
    )+};
}
pub(crate) use plain_global;
