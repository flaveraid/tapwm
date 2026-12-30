//! Compositor state and the per-iteration bookkeeping that ties it together.

use std::collections::HashMap;
use std::{
    error::Error,
    ffi::OsString,
    os::unix::net::UnixStream,
    path::PathBuf,
    process::Command,
    sync::{Arc, OnceLock},
    time::Duration,
};

use crate::start::Purpose;
use smithay::{
    backend::{input::TouchSlot, renderer::element::Id},
    desktop::{
        layer_map_for_output, space::SpaceElement, LayerSurface, PopupGrab, PopupManager,
        PopupUngrabStrategy, Window, WindowSurfaceType,
    },
    input::{
        keyboard::{KeyboardHandle, XkbConfig},
        pointer::{CursorImageStatus, PointerHandle},
        touch::TouchHandle,
        Seat, SeatState,
    },
    output::{Mode, PhysicalProperties, Subpixel},
    reexports::{
        calloop::{
            generic::Generic,
            timer::{TimeoutAction, Timer},
            EventLoop, Interest, LoopHandle, LoopSignal, Mode as PollMode, PostAction,
            RegistrationToken,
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
        compositor::{with_states, CompositorClientState, CompositorState},
        dmabuf::DmabufState,
        input_method::InputMethodManagerState,
        output::OutputManagerState,
        seat::WaylandFocus,
        selection::{data_device::DataDeviceState, primary_selection::PrimarySelectionState},
        shell::{
            wlr_layer::WlrLayerShellState,
            xdg::{
                decoration::XdgDecorationState, XdgShellState, XdgToplevelSurfaceData,
                XdgToplevelSurfaceRoleAttributes,
            },
        },
        shm::ShmState,
        socket::ListeningSocketSource,
        viewporter::ViewporterState,
        virtual_keyboard::VirtualKeyboardManagerState,
    },
};
use tapdraw::Watch;
use tracing::{debug, info, warn};

use crate::{
    activation::Activation,
    animation::Kind,
    backend::Backend,
    bar, blur_shell,
    capture::Capture,
    colors::{self, Colors},
    config::{Config, ConfigFile, Pinch},
    foreign::Foreign,
    gesture::Recognizer,
    idle::Idle,
    input_method::InputMethod,
    keyboards::Keyboards,
    labels::Labels,
    layers::{is_empty_page, ABOVE, BELOW},
    lock::Lock,
    lock_keys,
    monitors::{Away, Mirror, Monitor, MonitorId, Side},
    output_settings::OutputSettings,
    overview::{self, Group},
    pip_shell::{self, XdgSurfaces},
    problems::Problems,
    render::{Cursor, OverviewParts},
    screen::Screen,
    shortcut_label::ShortcutLabel,
    shortcuts::{Target, Terminals},
    strip::{Placed, Timings},
    text_input::{self, TextFields},
    toplevels::Toplevels,
    touches::Touches,
    typing_help::TypingHelp,
    workspaces::Workspaces,
};
use smithay::{
    desktop::utils::{send_frames_surface_tree, with_surfaces_surface_tree},
    wayland::{
        compositor::SurfaceData,
        cursor_shape::CursorShapeManagerState,
        fractional_scale::{with_fractional_scale, FractionalScaleManagerState},
        security_context::SecurityContextState,
        selection::{
            ext_data_control::DataControlState as ExtDataControlState,
            wlr_data_control::DataControlState as WlrDataControlState,
        },
        shell::xdg::dialog::XdgDialogState,
    },
};

use crate::{
    input::{TouchOwner, TrackedTouch},
    limits::{may, Access, Feature, Limits},
    power_button::Power,
    sandbox::is_trusted,
    sleep::Sleep,
    virtual_keyboard::VirtualKeys,
    wallpaper::Wallpaper,
    x11::X11,
};

/// Windows that are off screen are told to draw this long after they last did, so that apps
/// which wait for a frame before doing anything else do not hang.
const HIDDEN_FRAME_INTERVAL: Duration = Duration::from_secs(1);

/// How long to wait for the rest when a settings file changes.
const SETTLING_TIME: Duration = Duration::from_millis(50);

/// Settings from the command line.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Output scale. Chosen from the display's pixel density when not set.
    pub scale: Option<i32>,
    /// Program started by the terminal shortcut and gesture.
    pub terminal: Option<String>,
}

pub struct App {
    /// Command-line settings, which win over the settings file.
    pub options: Options,
    pub config: Config,
    /// Which programs may do more than others.
    pub limits: Limits,
    pub wallpaper: Wallpaper,
    config_file: Option<ConfigFile>,
    color_file: Option<ConfigFile>,
    /// What the color file says.
    color_text: String,
    /// They changed, and are read in a moment.
    reload_planned: bool,
    /// Whether the desktop portal prefers a light color scheme (dark when unknown).
    desktop_is_light: bool,
    /// The active palette from the settings and color file.
    pub colors: Colors,
    pub display: DisplayHandle,
    pub loop_handle: LoopHandle<'static, App>,
    pub loop_signal: LoopSignal,
    pub socket_name: OsString,
    pub clock: Clock<Monotonic>,

    pub backend: Option<Backend>,

    /// The screen whose turn it is. The others wait in `parked`, see `monitors.rs`.
    pub monitor: Monitor,
    pub parked: Vec<Monitor>,
    pub mirrors: Vec<Mirror>,
    /// The number for the next monitor.
    pub next_monitor: MonitorId,
    /// The screen that has the keyboard and gets new windows.
    pub in_use: MonitorId,
    /// The screen that fingers touch.
    pub tablet: MonitorId,
    /// The screen that the mouse pointer is on.
    pub pointer_on: MonitorId,
    /// Where the surface under it began when it was last told about the pointer.
    pub pointer_corner: Option<Point<f64, Logical>>,
    /// The one it was on when a button was pressed, until that is let go.
    pub pressed_on: Option<MonitorId>,
    /// The one that a swipe on a touchpad is for.
    pub touchpad_on: MonitorId,
    pub mirroring: bool,
    /// Windows of monitors that are unplugged.
    pub away: Vec<Away>,

    pub overview_parts: OverviewParts,
    pub labels: Labels,
    pub problems: Problems,
    /// Windows that exist but have not drawn anything yet.
    pub unmapped: Vec<Window>,
    pub popups: PopupManager,
    pub popup_grab: Option<PopupGrab<App>>,
    /// A panel that was touched and wants the keyboard.
    pub focused_layer: Option<LayerSurface>,
    pub keyboards: Keyboards,
    /// Programs that can type, which makes them on-screen keyboards.
    pub typing_clients: HashMap<ClientId, Option<VirtualKeys>>,
    /// The on-screen keyboard whose modifiers the focused app has. `None` if it has those of
    /// the physical one.
    pub modifiers_from: Option<ClientId>,
    pub input_method: InputMethod,
    pub text_fields: TextFields,
    pub typing_help: TypingHelp,
    /// Active touchscreen slots and which subsystem owns each one.
    pub touch_slots: HashMap<TouchSlot, TrackedTouch>,
    /// The dots that show where fingers are.
    pub touches: Touches,
    pub toplevels: Toplevels,
    pub workspaces: Workspaces,
    pub screen: Screen,
    pub output_settings: OutputSettings,
    pub capture: Capture,
    pub lock: Lock,
    pub idle: Idle,
    pub sleep: Sleep,
    pub power: Power,
    pub x11: X11,

    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub xdg_surfaces: XdgSurfaces,
    pub layer_shell_state: WlrLayerShellState,
    pub shm_state: ShmState,
    pub dmabuf_state: DmabufState,
    pub seat_state: SeatState<App>,
    pub data_device_state: DataDeviceState,
    pub primary_selection_state: PrimarySelectionState,
    /// For clipboard managers. The first is the older protocol for the same.
    pub _data_control_states: (WlrDataControlState, ExtDataControlState),
    pub activation: Activation,
    pub foreign: Foreign,
    // Never read again, but dropping these would remove the globals' state.
    _fractional_scale_state: FractionalScaleManagerState,
    _cursor_shape_state: CursorShapeManagerState,
    _output_manager_state: OutputManagerState,
    _decoration_state: XdgDecorationState,
    _viewporter_state: ViewporterState,
    _dialog_state: XdgDialogState,
    _input_method_state: InputMethodManagerState,
    _virtual_keyboard_state: VirtualKeyboardManagerState,
    _security_context_state: SecurityContextState,

    pub seat: Seat<App>,
    pub keyboard: KeyboardHandle<App>,
    pub pointer: PointerHandle<App>,
    pub touch: TouchHandle<App>,
    pub recognizer: Recognizer<TouchSlot>,
    /// The same for swipes on a touchpad.
    pub touchpad: Recognizer<TouchSlot>,
    /// Runs out when fingers have been held back from the app for too long.
    pub hold_timer: Option<RegistrationToken>,
    pub touch_hold_timer: Option<RegistrationToken>,
    pub touchpad_hold_timer: Option<RegistrationToken>,
    pub cursor: Cursor,
    /// Marks the active one of two windows.
    pub active_line: Id,
    pub cursor_status: CursorImageStatus,
    /// Keys whose press was a shortcut, so the release is not sent to the app.
    pub suppressed_keys: Vec<smithay::input::keyboard::Keycode>,
    pub terminals: Terminals,
    /// Windows that are off screen are told to draw in a moment.
    hidden_frames_planned: bool,
    /// What gets the keys of a shortcut from the bar or a gesture.
    pub shortcut_target: Target,
    pub shortcut_label: ShortcutLabel,
}

impl App {
    /// Set up all Wayland state and start listening on a new socket.
    pub fn new(
        event_loop: &EventLoop<'static, App>,
        options: Options,
    ) -> Result<Self, Box<dyn Error>> {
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
            let access = app.limits.access(&stream);
            app.add_client(stream, Arc::new(ClientState::new(access)));
        })?;
        loop_handle.insert_source(
            Generic::new(display, Interest::READ, PollMode::Level),
            |_, display, app| {
                dispatch_clients(display, app)?;
                Ok(PostAction::Continue)
            },
        )?;

        let primary_selection_state = PrimarySelectionState::new::<App>(&dh);
        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&dh, "seat0");
        // An empty config makes xkbcommon read the usual XKB_DEFAULT_* variables.
        let keyboard = seat.add_keyboard(XkbConfig::default(), 400, 30)?;
        let pointer = seat.add_pointer();
        let touch = seat.add_touch();

        Screen::create_globals(&dh);
        OutputSettings::create_global(&dh);
        Capture::create_globals(&dh);
        Foreign::create_globals(&dh);
        text_input::create_global(&dh);
        pip_shell::create_global(&dh);
        bar::create_global(&dh);
        blur_shell::create_global(&dh);
        lock_keys::create_global(&dh);

        let config = Config::default();
        let colors = config.colors;
        let separator_width = config.separator_width;
        let mut app = Self {
            options,
            recognizer: Recognizer::new(config.gestures.clone()),
            touchpad: Recognizer::touchpad(config.gestures.clone()),
            hold_timer: None,
            touch_hold_timer: None,
            touchpad_hold_timer: None,
            config,
            limits: Limits::default(),
            wallpaper: Wallpaper::default(),
            config_file: None,
            color_file: None,
            color_text: String::new(),
            reload_planned: false,
            desktop_is_light: false,
            colors,
            focused_layer: None,
            keyboards: Keyboards::default(),
            typing_clients: HashMap::new(),
            modifiers_from: None,
            input_method: InputMethod::default(),
            text_fields: TextFields::default(),
            typing_help: TypingHelp::default(),
            touch_slots: HashMap::new(),
            touches: Touches::default(),
            toplevels: Toplevels::new(&dh),
            workspaces: Workspaces::new(&dh),
            screen: Screen::default(),
            output_settings: OutputSettings::default(),
            capture: Capture::default(),
            lock: Lock::new(&dh),
            idle: Idle::new(&dh, loop_handle.clone()),
            sleep: Sleep::default(),
            power: Power::default(),
            layer_shell_state: WlrLayerShellState::new_with_filter::<App, _>(&dh, |client| {
                may(client, Feature::Panels)
            }),
            loop_handle,
            loop_signal: event_loop.get_signal(),
            socket_name,
            clock: Clock::new(),
            backend: None,
            monitor: Monitor::blank(0, separator_width),
            parked: Vec::new(),
            mirrors: Vec::new(),
            next_monitor: 1,
            in_use: 0,
            tablet: 0,
            pointer_on: 0,
            pointer_corner: None,
            pressed_on: None,
            touchpad_on: 0,
            mirroring: false,
            away: Vec::new(),
            x11: X11::default(),
            overview_parts: OverviewParts::default(),
            labels: Labels::default(),
            problems: Problems::default(),
            unmapped: Vec::new(),
            popups: PopupManager::default(),
            popup_grab: None,
            compositor_state: CompositorState::new::<App>(&dh),
            xdg_shell_state: XdgShellState::new::<App>(&dh),
            xdg_surfaces: XdgSurfaces::default(),
            shm_state: ShmState::new::<App>(&dh, Vec::new()),
            dmabuf_state: DmabufState::new(),
            _data_control_states: (
                WlrDataControlState::new::<App, _>(&dh, Some(&primary_selection_state), |client| {
                    may(client, Feature::Clipboard)
                }),
                ExtDataControlState::new::<App, _>(&dh, Some(&primary_selection_state), |client| {
                    may(client, Feature::Clipboard)
                }),
            ),
            activation: Activation::new(&dh),
            foreign: Foreign::default(),
            _dialog_state: XdgDialogState::new::<App>(&dh),
            _fractional_scale_state: FractionalScaleManagerState::new::<App>(&dh),
            _cursor_shape_state: CursorShapeManagerState::new::<App>(&dh),
            data_device_state: DataDeviceState::new::<App>(&dh),
            primary_selection_state,
            _output_manager_state: OutputManagerState::new_with_xdg_output::<App>(&dh),
            _decoration_state: XdgDecorationState::new::<App>(&dh),
            _viewporter_state: ViewporterState::new::<App>(&dh),
            _input_method_state: InputMethodManagerState::new::<App, _>(&dh, |client| {
                may(client, Feature::InputMethod)
            }),
            _virtual_keyboard_state: VirtualKeyboardManagerState::new::<App, _>(&dh, |client| {
                may(client, Feature::Typing)
            }),
            _security_context_state: SecurityContextState::new::<App, _>(&dh, is_trusted),
            seat_state,
            seat,
            keyboard,
            pointer,
            touch,
            cursor: Cursor::new(),
            active_line: Id::new(),
            cursor_status: CursorImageStatus::default_named(),
            suppressed_keys: Vec::new(),
            terminals: Terminals::default(),
            hidden_frames_planned: false,
            shortcut_target: Target::default(),
            shortcut_label: ShortcutLabel::default(),
            display: dh,
        };
        app.set_timings();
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

    /// Hand the settings for animations to what moves on this screen.
    pub fn set_timings(&mut self) {
        let timing = |kind| self.config.animations.timing(kind);
        let timings = Timings {
            slide: timing(Kind::Slide),
            split: timing(Kind::Split),
            open: timing(Kind::WindowOpen),
            close: timing(Kind::WindowClose),
        };
        self.monitor.overview.timing = timing(Kind::Overview);
        self.monitor.strip.set_timings(timings);
    }

    pub fn now(&self) -> Duration {
        self.clock.now().into()
    }

    /// Update the size of a nested or headless screen.
    pub fn resize_output(&mut self, size: Size<i32, Physical>) {
        if let Some(output) = &self.monitor.output {
            let mode = Mode {
                size,
                refresh: 60_000,
            };
            output.change_current_state(Some(mode), None, None, None);
            output.set_preferred(mode);
            self.output_resized();
        }
    }

    pub fn output_resized(&mut self) {
        let size = self.output_size();
        if self.monitor.id == self.tablet {
            self.recognizer
                .set_screen(f64::from(size.w), f64::from(size.h));
        }
        self.place_monitors();
        if let Some(output) = &self.monitor.output {
            self.arrange_layers(&mut layer_map_for_output(output));
        }
        self.monitor.usable = self
            .unreserved_area(false)
            .unwrap_or_else(|| Rectangle::from_size(size));
        // They no longer fit where they were.
        self.monitor.panels.jump();
        self.resize_windows();
    }

    /// Fit all windows to the usable part of the screen. Those on the strip get
    /// their new size from `update_focus`.
    pub fn resize_windows(&mut self) {
        let screen = self.output_size();
        // The usable part gets wide while an on-screen keyboard shows, but that turns nothing.
        let stacked = self.config.vertical_split_in_portrait && screen.h > screen.w;
        if stacked != self.monitor.strip.is_stacked() {
            self.monitor.separator_drag = None;
        }
        self.monitor
            .strip
            .resize(self.monitor.usable.size.into(), stacked);
        if self.monitor.id == self.in_use {
            for window in self.unmapped.iter().filter(|w| is_configured(w)) {
                self.configure_new(window);
            }
        }
        self.monitor.needs_redraw = true;
    }

    /// Use this settings file and the color file next to it, now and whenever they change.
    pub fn watch_config(&mut self, path: PathBuf) {
        let color_path = colors::path(&path);
        if let Err(err) = self.watch_files(vec![path.clone(), color_path.clone()]) {
            warn!(%err, "changes to the settings are not noticed until the next start");
        }
        self.color_file = Some(ConfigFile::new(color_path));
        self.config_file = Some(ConfigFile::new(path));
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
        if self.reload_planned {
            return;
        }
        let timer = Timer::from_duration(SETTLING_TIME);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.reload_planned = false;
            app.reload_config();
            TimeoutAction::Drop
        });
        self.reload_planned = timer.is_ok();
    }

    /// Change something in the settings file, and use it.
    pub fn change_setting(&mut self, name: &str, value: &str) {
        let Some(path) = self.config_file.as_ref().map(ConfigFile::path) else {
            warn!("there is no settings file to change {name} in");
            return;
        };
        if let Err(err) = tapdraw::settings::set(path, name, value) {
            // tapwm shows on the screen what is wrong with the file.
            warn!(%err, "could not change {name}");
            return;
        }
        self.reload_config();
    }

    fn reload_config(&mut self) {
        let settings = changed(&mut self.config_file);
        let colors = changed(&mut self.color_file);
        let any = settings.is_some() || colors.is_some();
        if let Some(text) = settings {
            self.use_settings(&text);
        }
        if let Some(text) = colors {
            self.color_text = text;
        }
        if any {
            self.use_colors();
        }
    }

    pub fn desktop_theme_changed(&mut self, light: bool) {
        if self.desktop_is_light == light {
            return;
        }
        self.desktop_is_light = light;
        if self.config.theme == crate::colors::Theme::Auto {
            self.use_colors();
        }
    }

    fn use_colors(&mut self) {
        let (colors, problems) = Colors::resolve(
            self.config.theme,
            self.desktop_is_light,
            self.config.colors,
            self.config.light_colors,
            &self.color_text,
        );
        let path = self.color_file.as_ref().map(ConfigFile::path);
        for problem in problems {
            warn!(?path, "problem in colors: {problem}");
        }
        self.colors = colors;
        self.on_each(|app| {
            app.monitor.needs_redraw = true;
        });
    }

    fn use_settings(&mut self, text: &str) {
        let path = self.config_file.as_ref().map(|file| file.path().to_owned());
        let (config, mut problems) = Config::parse(text);
        problems.extend(self.wallpaper_problem(&config));
        for problem in &problems {
            warn!(?path, "problem in settings: {problem}");
        }
        if let Some(path) = &path {
            self.show_problems(path, problems);
        }
        info!(?path, "settings loaded");
        self.recognizer.set_gestures(config.gestures.clone());
        self.touchpad.set_gestures(config.gestures.clone());
        let before = std::mem::replace(&mut self.config, config);
        if self.config.when_unused != before.when_unused {
            self.plan_steps_anew();
        }
        if self.config.on_screen_keyboard_auto != before.on_screen_keyboard_auto {
            self.show_keys_as_newly_set(before.on_screen_keyboard_auto);
        }
        if !self.config.show_touches {
            self.touches.clear();
        }
        self.on_each(|app| {
            app.monitor.strip.set_gap(app.config.separator_width);
            app.set_timings();
            app.resize_windows();
            if let Some(output) = &app.monitor.output {
                app.arrange_layers(&mut layer_map_for_output(output));
            }
        });
        self.use_monitor_settings(&before);
        self.update_wallpaper();
        if let Some(Backend::Tty(tty)) = &mut self.backend {
            tty.configure_touchpads(&self.config.touchpad);
        }
        self.follow_tablet();
    }

    /// Tell all windows and panels on this screen how finely to draw.
    pub fn scale_changed(&self) {
        let new = self
            .unmapped
            .iter()
            .filter(|_| self.monitor.id == self.in_use);
        for window in self.windows_here().chain(new) {
            window.with_surfaces(|_, states| self.send_scale(states));
        }
        for (layer, _) in self.layers(&ABOVE).into_iter().chain(self.layers(&BELOW)) {
            layer.with_surfaces(|_, states| self.send_scale(states));
        }
        let pips = self.visible_pips().map(|pip| pip.surface);
        for surface in self.monitor.lock_screen.surface().into_iter().chain(pips) {
            with_surfaces_surface_tree(surface, |_, states| self.send_scale(states));
        }
    }

    pub fn send_scale(&self, states: &SurfaceData) {
        if let Some(output) = &self.monitor.output {
            let scale = output.current_scale().fractional_scale();
            with_fractional_scale(states, |fractional| fractional.set_preferred_scale(scale));
        }
    }

    /// Screen size in logical pixels.
    pub fn output_size(&self) -> Size<i32, Logical> {
        let Some(output) = &self.monitor.output else {
            return (1, 1).into();
        };
        let scale = output.current_scale().fractional_scale();
        output
            .current_mode()
            .map(|mode| self.monitor.rotation.current().transform_size(mode.size))
            .map(|size| size.to_f64().to_logical(scale).to_i32_round())
            .unwrap_or_else(|| (1, 1).into())
    }

    /// The part of the screen that belongs to a window.
    pub fn slot(&self, placed: &Placed<Window>) -> Rectangle<f64, Logical> {
        Rectangle::new(
            self.monitor.usable.loc.to_f64() + Point::from((placed.x, placed.y)),
            Size::from((placed.width, placed.height)).to_f64(),
        )
    }

    /// Where the window's surface sits on screen. A window may draw shadows
    /// outside its geometry, so this can be outside its slot.
    pub fn surface_origin(&self, placed: &Placed<Window>) -> Point<f64, Logical> {
        self.slot(placed).loc - placed.item.geometry().loc.to_f64()
    }

    /// The surface under a point on screen, and where that surface starts.
    pub fn surface_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        if self.lock.is_locked() {
            return self.lock_surface_under(point);
        }
        let window = |placed: Placed<Window>, kind| {
            let origin = self.surface_origin(&placed);
            let (surface, offset) = placed.item.surface_under(point - origin, kind)?;
            Some((surface, origin + offset.to_f64()))
        };
        if self.monitor.overview.is_open() {
            // Windows are pictures then, but panels work as usual.
            return self.layer_surface_under(&ABOVE, point);
        }
        if self.monitor.bar.has_room() {
            // So they are when a bar makes them small.
            return self.layer_surface_under(&ABOVE, point);
        }
        // Of the windows on the strip, menus may reach over the one next to theirs, but
        // nothing else does.
        let menu = || {
            self.monitor
                .strip
                .visible()
                .find_map(|placed| window(placed, WindowSurfaceType::POPUP))
        };
        let body = || {
            let kind = WindowSurfaceType::TOPLEVEL | WindowSurfaceType::SUBSURFACE;
            self.monitor
                .strip
                .visible()
                .filter(|placed| self.slot(placed).contains(point))
                .find_map(|placed| window(placed, kind))
        };
        self.layer_surface_under(&ABOVE, point)
            .or_else(|| self.pip_surface_under(point))
            .or_else(|| self.float_surface_under(point))
            .or_else(menu)
            .or_else(body)
            .or_else(|| self.layer_surface_under(&BELOW, point))
    }

    /// Find a window by its main surface, whether or not it is showing yet.
    pub fn window_for(&self, surface: &WlSurface) -> Option<&Window> {
        self.windows()
            .chain(&self.unmapped)
            .find(|w| w.wl_surface().as_deref() == Some(surface))
    }

    /// Show a window now that it has something to show.
    pub fn map_window(&mut self, window: Window) {
        self.unmapped.retain(|w| *w != window);
        self.enter_monitor(&window);
        self.report(&format!("Window opened: {}", title(&window)));
        self.place_new(window);
        self.leave_overview();
        self.monitor.needs_redraw = true;
    }

    /// Take a window off the screen.
    pub fn unmap_window(&mut self, window: &Window) {
        self.where_window_is(window, |app| {
            if app.take_window(window) {
                app.report("Window closed");
                if let Some(output) = &app.monitor.output {
                    window.output_leave(output);
                }
                app.monitor.needs_redraw = true;
            }
        });
    }

    /// Bring a window to the front.
    pub fn go_to(&mut self, window: &Window) {
        let now = self.now();
        self.where_window_is(window, |app| {
            if !app.go_to_float(window) {
                app.monitor.strip.focus(window, now);
            }
            app.use_this_monitor();
            app.monitor.needs_redraw = true;
        });
        self.focused_layer = None;
        // It may have been picked in the overview of another screen.
        self.on_each(Self::leave_overview);
    }

    pub fn close_window(&mut self, window: &Window) {
        let now = self.now();
        self.on_each(|app| app.monitor.overview.dismiss(window, now));
        if let Some(toplevel) = window.toplevel() {
            toplevel.send_close();
        }
        self.monitor.needs_redraw = true;
    }

    /// Every window with its place on the screen as the strip has it, except for those that
    /// float over the empty screen.
    fn slots(&self) -> Vec<(Window, Rectangle<f64, Logical>)> {
        let floats =
            (0..self.monitor.strip.pages().len()).flat_map(|page| self.floats_on_page(page));
        let floats = floats.filter_map(|(w, _)| Some((w.clone(), self.float_place(w)?)));
        let placed = self.monitor.strip.placed();
        floats
            .chain(placed.map(|p| (p.item.clone(), self.slot(&p))))
            .collect()
    }

    pub fn toggle_overview(&mut self) {
        if self.monitor.overview.is_open() {
            self.go_back_from_overview();
        } else {
            self.open_overview();
        }
    }

    /// Leave it for the window in the middle if the user moved there, or for where it was opened.
    pub fn go_back_from_overview(&mut self) {
        match self.monitor.overview.chosen().cloned() {
            Some(window) => self.go_to(&window),
            None => self.leave_overview(),
        }
    }

    fn open_overview(&mut self) {
        self.on_each(Self::leave_overview);
        self.dismiss_popups();
        self.monitor.separator_drag = None;
        self.monitor.strip.drag_cancel(self.now());
        let (slots, now) = (self.slots(), self.now());
        self.monitor.overview.open(slots.into_iter(), now);
        // It ends right away if there are no windows at all.
        self.arrange_overview(now);
        if self.monitor.overview.is_open() {
            self.report("Overview opened");
        }
        self.monitor.needs_redraw = true;
    }

    /// Fingers begin to pinch in to open the overview, or out to go back.
    pub fn begin_overview_pinch(&mut self, pinch: Pinch, from_touch: bool) {
        match pinch {
            Pinch::In if !self.monitor.overview.is_open() => self.open_overview(),
            Pinch::Out if self.monitor.overview.is_open() => {
                // Spreading the fingers over a window goes to that one.
                let target = from_touch.then(|| self.window_between_fingers()).flatten();
                match target {
                    Some(window) => self.go_to(&window),
                    None => self.go_back_from_overview(),
                }
            }
            _ => return,
        }
        self.monitor.overview.begin_pinch(pinch);
    }

    /// In the overview, the window of this screen in the middle of the fingers.
    fn window_between_fingers(&self) -> Option<Window> {
        let (mut sum, mut count) = (Point::<f64, Logical>::default(), 0);
        for touch in self.touch_slots.values() {
            if touch.owner == TouchOwner::Recognizer {
                sum += touch.pos;
                count += 1;
            }
        }
        if count == 0 {
            return None;
        }
        let middle = sum.downscale(f64::from(count));
        let window = self.monitor.overview.item_at(middle, self.now())?;
        (self.monitor_of(&window) == Some(self.monitor.id)).then_some(window)
    }

    /// The fingers lifted. If they did not get far `enough`, all goes back to how it was.
    pub fn end_overview_pinch(&mut self, enough: bool) {
        match (self.monitor.overview.end_pinch(self.now()), enough) {
            (Some(Pinch::In), false) => self.leave_overview(),
            (Some(Pinch::Out), false) => self.open_overview(),
            _ => {}
        }
    }

    /// Let the windows move back, with the focused one on screen.
    pub fn leave_overview(&mut self) {
        if !self.monitor.overview.is_open() {
            return;
        }
        self.monitor.strip.jump();
        let (slots, now) = (self.slots(), self.now());
        self.monitor.overview.leave(slots.into_iter(), now);
        self.report("Overview closed");
        self.monitor.needs_redraw = true;
    }

    /// Whether another window that shares the screen with this one is below it.
    pub fn is_above_another(&self, window: &Window) -> bool {
        self.monitors()
            .any(|monitor| monitor.strip.is_above_another(window))
    }

    fn arrange_overview(&mut self, now: Duration) {
        if !self.monitor.overview.is_showing() {
            return;
        }
        let groups = self.overview_groups();
        self.overview_parts.prepare(&groups);
        self.monitor.overview.arrange(&groups, now);
    }

    /// The windows of this screen for the overview, by screenful, with their places in it.
    pub fn overview_pages(&self) -> Vec<Vec<(Window, Rectangle<f64, Logical>)>> {
        self.monitor
            .strip
            .pages()
            .iter()
            .enumerate()
            .map(|(index, page)| {
                let floats = self.floats_on_page(index).map(|(w, at)| (w.clone(), at));
                let windows = page.iter().map(|p| {
                    let size = Size::from((p.width, p.height)).to_f64();
                    (p.item.clone(), Rectangle::new((p.x, p.y).into(), size))
                });
                floats.chain(windows).collect()
            })
            .collect()
    }

    /// What the overview shows: the windows of this screen, and those of the others in a part
    /// at the side where that screen is.
    fn overview_groups(&mut self) -> Vec<Group<Window>> {
        let here = self.monitor.id;
        let place = |app: &Self| Rectangle::new(app.origin().to_i32_round(), app.output_size());
        let from = place(self);
        let ids = self.monitor_ids().into_iter().filter(|id| *id != here);
        let others: Vec<_> = ids
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|id| {
                self.on(id, |app| {
                    let side = Side::between(from, place(app));
                    let current = app.monitor.strip.focused_page();
                    let size = app.monitor.usable.size.to_f64();
                    (id, side, app.overview_pages(), size, current)
                })
            })
            .collect();
        let sides: Vec<_> = others.iter().map(|(_, side, ..)| *side).collect();
        let (area, zones) = overview::divide(self.monitor.usable.to_f64(), &sides);
        let mut groups = vec![Group {
            monitor: here,
            pages: self.overview_pages(),
            size: self.monitor.usable.size.to_f64(),
            area,
            header: 0.0,
            footer: self.config.overview.room_in_row(),
            current: self.monitor.strip.focused_page(),
        }];
        for ((monitor, _, pages, size, current), area) in others.into_iter().zip(zones) {
            groups.push(Group {
                monitor,
                pages,
                size,
                area,
                header: self.name_room(),
                footer: self.config.overview.room(),
                current,
            });
        }
        groups
    }

    /// The screenful that a window is on, whether or not it floats.
    pub fn page_with(&self, window: &Window) -> Option<usize> {
        let mut pages = 0..self.monitor.strip.page_count();
        self.monitor.strip.page_of(window).or_else(|| {
            pages.find(|page| self.floats_on_page(*page).any(|(float, _)| float == window))
        })
    }

    pub fn move_focus(&mut self, step: isize) {
        let now = self.now();
        self.monitor.strip.move_focus(step, now);
        if self.monitor.overview.is_open() && self.monitor.strip.focused().is_none() {
            // It only shows windows.
            self.monitor.strip.move_focus(-1, now);
        }
        self.monitor.needs_redraw = true;
    }

    /// Close any open menu.
    pub fn dismiss_popups(&mut self) {
        if let Some(mut grab) = self.popup_grab.take() {
            if !grab.has_ended() {
                grab.ungrab(PopupUngrabStrategy::All);
            }
            self.redraw_all();
        }
    }

    /// Tell the windows on this screen their sizes, and which is the active one.
    fn update_windows(&mut self) {
        let in_use = self.monitor.id == self.in_use;
        let focused = self.focused_window().filter(|_| in_use).cloned();
        for window in self.monitor.floats.windows() {
            window.set_activated(Some(window) == focused.as_ref());
        }
        // This also tells them whether they are active.
        self.resize_floats();
        for placed in self.monitor.strip.placed() {
            let window = placed.item;
            window.set_activated(Some(window) == focused.as_ref());
            // While the separator moves, let slow apps finish one size before
            // asking for the next.
            if self.monitor.separator_drag.is_none() || has_caught_up(window) {
                set_size(window, (placed.width, placed.height).into());
            }
            if let Some(toplevel) = window.toplevel() {
                toplevel.send_pending_configure();
            }
        }
    }

    /// Give the keyboard to the focused window of the screen in use.
    fn update_focus(&mut self) {
        let focused = self.focused_window().cloned();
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
        // Home stays there when the strip leaves it, but keys are for the window then.
        let is_on_empty = self.monitor.strip.focused_page() == self.monitor.strip.empty_page();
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
                if self.monitor.overview.is_open() {
                    return None;
                }
                let window = || focused.and_then(|w| w.wl_surface().map(|s| s.into_owned()));
                let list = || self.list_of_apps().map(|layer| layer.wl_surface().clone());
                self.focused_pip().cloned().or_else(window).or_else(list)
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
        if self.keyboard.current_focus() != surface {
            let keyboard = self.keyboard.clone();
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
        let _pass = tap_profile::pass();
        self.popups.cleanup();
        self.on_each(|app| {
            if let Some(output) = &app.monitor.output {
                layer_map_for_output(output).cleanup();
            }
            app.update_usable_area();
            app.update_windows();
            app.update_pips();
        });
        self.update_focus();
        self.update_toplevels();
        self.update_workspaces();
        self.update_shortcut_target();
        self.on_each(Self::update_bar);
        let stale = |app: &mut Self| app.monitor.needs_redraw && !app.monitor.strip.is_dragging();
        if self.cursor.visible && self.on(self.pointer_on, stale) == Some(true) {
            self.refresh_pointer_focus();
        }
        self.update_lock();
        self.update_idle();
        self.update_output_settings();
        self.on_each(Self::draw_if_needed);
        self.draw_mirrors();
        self.update_sleep();
        self.take_pictures();
        self.activation.end_batch();
        let _span = tap_profile::span("send");
        if let Err(err) = self.display.flush_clients() {
            warn!(%err, "could not flush clients");
        }
    }

    /// Whether the next frame of this screen will differ even if nothing else happens.
    pub fn is_moving(&self) -> bool {
        self.monitor.strip.is_moving()
            || self.floats_are_moving()
            || self.pips_are_moving()
            || self.monitor.overview.is_moving()
            || self.monitor.panels.is_moving(&self.config.animations)
            || self.monitor.bar.is_moving()
            || self.monitor.drift.is_moving()
            || self.monitor.rotation.is_fading()
            || (self.monitor.id == self.tablet
                && (self.touches.is_fading() || self.shortcut_label.is_fading()))
    }

    fn draw_if_needed(&mut self) {
        if self.monitor.frame_pending || !(self.monitor.needs_redraw || self.is_moving()) {
            return;
        }
        let now = self.now();
        self.update_panels(now);
        self.fade_rotation(now);
        if self.monitor.strip.waiting_for().all(has_caught_up) {
            self.monitor.strip.stop_waiting(now);
        }
        self.monitor.strip.tick(now);
        self.tick_bar(now);
        self.tick_drift(now);
        self.tick_floats(now);
        self.tick_pips(now);
        if self.monitor.id == self.tablet {
            self.touches.tick(now);
            self.shortcut_label.tick(now);
        }
        // Taken out so the backend can borrow the rest of the state.
        let Some(mut backend) = self.backend.take() else {
            return;
        };
        self.monitor.needs_redraw = false;
        if self.monitor.id == self.tablet {
            for mirror in &mut self.mirrors {
                mirror.needs_redraw = true;
            }
        }
        self.arrange_overview(now);
        self.update_labels();
        self.update_problems();
        let drawn = backend.draw(self);
        self.backend = Some(backend);
        match drawn {
            Ok(true) => {
                self.monitor.lock_screen.drawn = self.lock.is_covered();
                self.capture.drawn(self.monitor.id);
                self.send_visible_frames();
            }
            Ok(false) => {}
            Err(err) => {
                warn!(%err, "could not draw a frame");
                self.monitor.needs_redraw = true;
                self.wait_one_frame(self.monitor.id);
            }
        }
    }

    /// Hold off drawing for one refresh, for when the display will not tell us.
    pub fn wait_one_frame(&mut self, id: MonitorId) {
        let refresh = self
            .output_of(id)
            .and_then(|o| o.current_mode())
            .map_or(60_000, |mode| mode.refresh.max(1_000));
        let frame = Duration::from_secs_f64(1_000.0 / f64::from(refresh));
        let timer =
            self.loop_handle
                .insert_source(Timer::from_duration(frame), move |_, _, app| {
                    app.set_frame_pending(id, false);
                    TimeoutAction::Drop
                });
        self.set_frame_pending(id, timer.is_ok());
    }

    /// Tell windows on screen that it is time to draw their next frame.
    fn send_visible_frames(&self) {
        let Some(output) = &self.monitor.output else {
            return;
        };
        let now = self.now();
        if self.lock.is_covered() {
            self.send_lock_frames(output, now);
            return;
        }
        for placed in self
            .monitor
            .strip
            .placed()
            .filter(|p| self.shows_on_strip(p.item))
        {
            placed
                .item
                .send_frame(output, now, None, |_, _| Some(output.clone()));
        }
        for float in self.visible_floats() {
            let window = float.window;
            window.send_frame(output, now, None, |_, _| Some(output.clone()));
        }
        for pip in self.visible_pips() {
            let menus = PopupManager::popups_for_surface(pip.surface);
            let menus: Vec<_> = menus.map(|(popup, _)| popup.wl_surface().clone()).collect();
            for surface in menus.iter().chain([pip.surface]) {
                let on_screen = |_: &WlSurface, _: &SurfaceData| Some(output.clone());
                send_frames_surface_tree(surface, output, now, None, on_screen);
            }
        }
        for (layer, _) in self.layers(&ABOVE).into_iter().chain(self.layers(&BELOW)) {
            layer.send_frame(output, now, None, |_, _| Some(output.clone()));
        }
        let has_pointer = self.pointer_on == self.monitor.id;
        if let (CursorImageStatus::Surface(surface), true) = (&self.cursor_status, has_pointer) {
            send_frames_surface_tree(surface, output, now, None, |_, _| Some(output.clone()));
        }
    }

    /// Whether any of this window on the strip can be seen on this screen.
    fn shows_on_strip(&self, window: &Window) -> bool {
        let mut on_screen = self
            .monitor
            .strip
            .visible()
            .chain(self.monitor.strip.drawn());
        // Small windows leave room for some of the next ones.
        self.monitor.overview.is_showing()
            || self.monitor.bar.has_room()
            || self.monitor.bar.shows(window)
            || on_screen.any(|placed| placed.item == window)
    }

    /// Whether this screen, or a recording, changes when a window of this screen draws.
    pub fn shows_window(&self, window: &Window) -> bool {
        self.capture.records(window)
            || (!self.lock.is_covered()
                && (self.monitor.floats.contains(window) || self.shows_on_strip(window)))
    }

    /// Something has drawn. If it cannot be seen, let it do so again after a while.
    pub fn plan_hidden_frames(&mut self) {
        if self.hidden_frames_planned {
            return;
        }
        let timer = Timer::from_duration(HIDDEN_FRAME_INTERVAL);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.hidden_frames_planned = false;
            app.on_each(|app| app.send_hidden_frames());
            TimeoutAction::Drop
        });
        self.hidden_frames_planned = timer.is_ok();
    }

    fn send_hidden_frames(&self) {
        let Some(output) = &self.monitor.output else {
            return;
        };
        let now = self.now();
        for window in self.windows_here() {
            window.send_frame(output, now, Some(Duration::ZERO), |_, _| None);
        }
        for pip in self.visible_pips() {
            let throttle = Some(Duration::ZERO);
            send_frames_surface_tree(pip.surface, output, now, throttle, |_, _| None);
        }
    }

    /// Start a program as a client of this compositor.
    pub fn spawn(&self, command: &str) {
        match self.start(command, Purpose::Other) {
            Ok((child, _)) => wait_for(child),
            Err(err) => warn!(command, %err, "could not start program"),
        }
    }

    fn run_in_background(&self, command: &mut Command) {
        match command.spawn() {
            Ok(child) => wait_for(child),
            Err(err) => warn!(?command, %err, "could not start program"),
        }
    }

    /// Note that something happened, in the log and to the command that the
    /// settings file has for it.
    pub fn report(&self, event: &str) {
        info!("{event}");
        if self.config.event_command.is_empty() {
            return;
        }
        let command = &self.config.event_command;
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
    let _span = tap_profile::span("apps");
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

fn set_size(window: &Window, size: Size<i32, Logical>) {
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
    pub access: Access,
}

impl ClientState {
    pub fn new(access: Access) -> Self {
        Self {
            access,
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

/// The text of a settings file, if it changed since the last call.
fn changed(file: &mut Option<ConfigFile>) -> Option<String> {
    let file = file.as_mut()?;
    match file.poll()? {
        Ok(text) => Some(text),
        Err(err) => {
            warn!(path = ?file.path(), %err, "could not read settings");
            None
        }
    }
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
