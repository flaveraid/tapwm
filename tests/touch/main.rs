//! Runs the whole compositor in memory with real Wayland clients and pretend
//! fingers, then checks what is on screen and what the clients were told.

use std::{
    collections::HashMap,
    net::Shutdown,
    os::{
        fd::AsFd,
        unix::net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use smithay::{
    backend::input::{Axis, AxisSource, ButtonState, KeyState, TouchSlot},
    input::{
        keyboard::{
            GrabStartData as KeyboardGrabStartData, KeyboardGrab, KeyboardInnerHandle, Keycode,
            ModifiersState,
        },
        pointer::{AxisFrame, RelativeMotionEvent},
        SeatHandler,
    },
    output::Scale,
    reexports::calloop::EventLoop,
    utils::{Serial, SERIAL_COUNTER},
    wayland::seat::WaylandFocus,
};
use tapwm::{
    backend::{self, Backend},
    config::{ActionKind, Command, Config},
    input::Shortcut,
    limits::{Access, Feature, Limits},
    monitors::MonitorId,
    overview_buttons::{Button, Shown},
    shortcuts::{Outcome, Target},
    state::ClientState as Connected,
    App, Options,
};
use wayland_client::{
    delegate_noop, event_created_child,
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_region, wl_registry,
        wl_seat, wl_shm, wl_shm_pool, wl_surface, wl_touch,
    },
    Connection, Dispatch, QueueHandle, WEnum,
};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1,
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, ExtSessionLockV1},
};
use wayland_protocols::ext::workspace::v1::client::{
    ext_workspace_group_handle_v1::ExtWorkspaceGroupHandleV1,
    ext_workspace_handle_v1::{self, ExtWorkspaceHandleV1},
    ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1},
};
use wayland_protocols::wp::security_context::v1::client::{
    wp_security_context_manager_v1::WpSecurityContextManagerV1,
    wp_security_context_v1::WpSecurityContextV1,
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ContentHint, ContentPurpose, ZwpTextInputV3},
};
use wayland_protocols::xdg::activation::v1::client::{
    xdg_activation_token_v1::{self, XdgActivationTokenV1},
    xdg_activation_v1::XdgActivationV1,
};
use wayland_protocols::xdg::dialog::v1::client::{
    xdg_dialog_v1::XdgDialogV1, xdg_wm_dialog_v1::XdgWmDialogV1,
};
use wayland_protocols::xdg::foreign::zv1::client::{
    zxdg_imported_v1::ZxdgImportedV1, zxdg_importer_v1::ZxdgImporterV1,
};
use wayland_protocols::xdg::foreign::zv2::client::{
    zxdg_exported_v2::{self, ZxdgExportedV2},
    zxdg_exporter_v2::ZxdgExporterV2,
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::ExtDataControlSourceV1,
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_keyboard_grab_v2::{self, ZwpInputMethodKeyboardGrabV2},
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    zwp_input_method_v2::{self, ZwpInputMethodV2},
    zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use wayland_protocols::ext::{
    image_capture_source::v1::client::{
        ext_image_capture_source_v1::ExtImageCaptureSourceV1,
        ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
        ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options as Recording},
        ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
    },
};
use wayland_protocols_wlr::output_management::v1::client::{
    zwlr_output_configuration_head_v1::ZwlrOutputConfigurationHeadV1,
    zwlr_output_configuration_v1::{self, ZwlrOutputConfigurationV1},
    zwlr_output_head_v1::{self, ZwlrOutputHeadV1},
    zwlr_output_manager_v1::{self, ZwlrOutputManagerV1},
    zwlr_output_mode_v1::ZwlrOutputModeV1,
};
use wayland_protocols_wlr::output_power_management::v1::client::{
    zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1,
    zwlr_output_power_v1::{self, ZwlrOutputPowerV1},
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

#[path = "../../tap-shell/tests/pretend/mod.rs"]
mod pretend;

/// Generated from the same description as the side of the compositor.
mod pip {
    #![allow(missing_docs, non_camel_case_types, non_upper_case_globals)]
    #![allow(unused, unsafe_code, clippy::all)]

    use wayland_client::{self, protocol::*};
    use wayland_protocols::xdg::shell::client::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        use wayland_protocols::xdg::shell::client::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/xx-pip-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/xx-pip-v1.xml");
}
use pip::{
    xx_pip_shell_v1::XxPipShellV1,
    xx_pip_v1::{self, ResizeEdge, XxPipV1},
};

const WIDTH: i32 = 600;
const HEIGHT: i32 = 400;

const RED: u32 = 0x00ff_0000;
const GREEN: u32 = 0x0000_ff00;
const BLUE: u32 = 0x0000_00ff;
/// What tapwm shows where nothing else draws.
const BACKGROUND: u32 = 0x1e1e1e;

// ---- A minimal Wayland client ----

/// As Linux counts keys.
const ENTER: u32 = 28;

type Task = Box<dyn FnOnce(&mut ClientState, &QueueHandle<ClientState>) + Send>;

#[derive(Default)]
struct Log {
    /// Something for the client to do.
    task: Option<Task>,
    events: Vec<String>,
    size: (i32, i32),
    focused: bool,
    modifiers: u32,
    /// Keys as "modifiers +code" when pressed or "-code" when let go.
    keys: Vec<String>,
    /// Open windows as a taskbar sees them: title, and whether it is active.
    windows: Vec<(ZwlrForeignToplevelHandleV1, String, bool)>,
    /// A lock screen should unlock.
    unlock: bool,
    /// A window for the taskbar to switch to.
    switch_to: Option<String>,
}

#[derive(Clone, Copy)]
enum Kind {
    Window,
    /// A window of the app with this ID.
    Of(&'static str),
    /// A window with a text field.
    Writer,
    /// The same, but it says when the text field is tapped.
    AskingWriter,
    /// A window that chooses its own size.
    Dialog(Dialog),
    /// A picture-in-picture window, 200 by 100 pixels unless it is told otherwise.
    Pip,
    /// Shows 100 by 30 pixels of suggestions for a text field, and takes its keys. It has
    /// no use for Enter, so it types that itself.
    InputMethod,
    /// A panel that shows workspaces.
    Indicators,
    /// 100 pixels high at the bottom, keeps the keyboard to itself.
    Launcher,
    /// Takes room at the bottom, as an on-screen keyboard does.
    Keys,
    /// 40 pixels high at the top, windows make room for it.
    Panel,
    /// 100 pixels high at the top, and does not show itself, only what is behind it. That is
    /// blurred from 100 to 500 pixels from the left.
    Glass,
    /// The same, but takes a while to draw.
    SlowPanel,
    /// Fills the screen, below everything.
    Wallpaper,
    /// 100 pixels high at the bottom, between the wallpaper and the windows.
    Widget,
    /// Like the wallpaper, but takes no touches, and its right half is green.
    Picture,
    /// No surface, only lists windows.
    Taskbar,
    /// Locks the screen.
    Locker,
    /// No surface, does what desktop shells ask of a compositor.
    Shell,
}

/// What a dialog says about itself.
#[derive(Clone, Copy, PartialEq)]
enum Dialog {
    /// 200 by 100 pixels, and it cannot be resized.
    Fixed,
    /// 200 by 100 pixels, and marked as a dialog.
    Modal,
    /// 200 by 100 pixels, with nothing but the name of its app.
    Named,
    /// The same as `Fixed`, but it asks to be moved when a finger moves on it.
    TitleBar,
    /// 500 by 390 pixels. It belongs to the window of another program.
    Portal,
}

/// Lets `Dialog::Portal` belong to the window that was exported last.
static EXPORTED: Mutex<String> = Mutex::new(String::new());

impl Log {
    fn note_key(&mut self, key: u32, pressed: bool) {
        let entry = format!(
            "{} {}{key}",
            self.modifiers,
            if pressed { '+' } else { '-' }
        );
        self.keys.push(entry);
    }
}

struct Client {
    log: Arc<Mutex<Log>>,
    stop: Arc<AtomicBool>,
    stream: UnixStream,
    thread: Option<JoinHandle<()>>,
}

struct ClientState {
    color: u32,
    log: Arc<Mutex<Log>>,
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    layer_shell: Option<ZwlrLayerShellV1>,
    toplevels: Option<ZwlrForeignToplevelManagerV1>,
    seat: Option<wl_seat::WlSeat>,
    /// The first one is the tablet's.
    outputs: Vec<wl_output::WlOutput>,
    lock_manager: Option<ExtSessionLockManagerV1>,
    lock: Option<ExtSessionLockV1>,
    lock_surfaces: Vec<(ExtSessionLockSurfaceV1, wl_surface::WlSurface)>,
    kind: Kind,
    dialogs: Option<XdgWmDialogV1>,
    activation: Option<XdgActivationV1>,
    exporter: Option<ZxdgExporterV2>,
    toplevel: Option<xdg_toplevel::XdgToplevel>,
    pip_shell: Option<XxPipShellV1>,
    pip: Option<XxPipV1>,
    /// Of the last finger that landed.
    touch_serial: u32,
    importer: Option<ZxdgImporterV1>,
    surface: Option<wl_surface::WlSurface>,
    layer: Option<ZwlrLayerSurfaceV1>,
    effects: Option<ExtBackgroundEffectManagerV1>,
    shell: Shell,
}

/// What `Kind::Shell` uses.
#[derive(Default)]
struct Shell {
    power: Option<ZwlrOutputPowerManagerV1>,
    settings: Option<ZwlrOutputManagerV1>,
    head: Option<ZwlrOutputHeadV1>,
    serial: u32,
    clipboard: Option<ExtDataControlManagerV1>,
    screenshots: Option<ZwlrScreencopyManagerV1>,
    /// Only take pictures when something changed.
    wait: bool,
    picture: Option<std::fs::File>,
    recorder: Option<ExtImageCopyCaptureManagerV1>,
    sources: Option<ExtOutputImageCaptureSourceManagerV1>,
    recording: Option<ExtImageCopyCaptureSessionV1>,
    /// What the recording is written to, as wide as the screen.
    buffer: Option<(wl_buffer::WlBuffer, std::fs::File)>,
    workspaces: Option<ExtWorkspaceManagerV1>,
    text: Option<ZwpTextInputV3>,
    input_method: Option<ZwpInputMethodV2>,
    grab: Option<ZwpInputMethodKeyboardGrabV2>,
    keyboard: Option<ZwpVirtualKeyboardV1>,
    /// Name of each workspace and whether it is active.
    indicators: Vec<(ExtWorkspaceHandleV1, String, bool)>,
}

impl Client {
    fn start(app: &App, color: u32) -> Self {
        Self::start_as(app, color, Kind::Window)
    }

    fn start_as(app: &App, color: u32, kind: Kind) -> Self {
        Self::connect(&runtime_dir().join(&app.socket_name), color, kind)
    }

    fn connect(socket: &Path, color: u32, kind: Kind) -> Self {
        let stream = UnixStream::connect(socket).unwrap();
        let log = Arc::new(Mutex::new(Log::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (log, stop) = (log.clone(), stop.clone());
            let stream = stream.try_clone().unwrap();
            std::thread::spawn(move || run_client(stream, kind, color, log, stop))
        };
        Self {
            log,
            stop,
            stream,
            thread: Some(thread),
        }
    }

    fn events(&self) -> Vec<String> {
        self.log.lock().unwrap().events.clone()
    }

    fn size(&self) -> (i32, i32) {
        self.log.lock().unwrap().size
    }

    /// Windows seen by a taskbar.
    fn windows(&self) -> Vec<(String, bool)> {
        let log = self.log.lock().unwrap();
        log.windows.iter().map(|w| (w.1.clone(), w.2)).collect()
    }

    fn run(&self, task: impl FnOnce(&mut ClientState, &QueueHandle<ClientState>) + Send + 'static) {
        self.log.lock().unwrap().task = Some(Box::new(task));
    }

    fn focused(&self) -> bool {
        self.log.lock().unwrap().focused
    }

    /// Drop the connection without any goodbye, as a crashing app would.
    fn kill(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // The client may be waiting for a reply that only comes once this
        // thread runs the compositor again, so wake it by cutting the line.
        let _ = self.stream.shutdown(Shutdown::Both);
        self.thread.take().map(JoinHandle::join);
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn run_client(
    stream: UnixStream,
    kind: Kind,
    color: u32,
    log: Arc<Mutex<Log>>,
    stop: Arc<AtomicBool>,
) {
    let conn = Connection::from_socket(stream).unwrap();
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut state = ClientState {
        color,
        log,
        compositor: None,
        shm: None,
        wm_base: None,
        layer_shell: None,
        toplevels: None,
        seat: None,
        outputs: Vec::new(),
        lock_manager: None,
        lock: None,
        lock_surfaces: Vec::new(),
        kind,
        dialogs: None,
        activation: None,
        exporter: None,
        toplevel: None,
        pip_shell: None,
        pip: None,
        touch_serial: 0,
        importer: None,
        surface: None,
        layer: None,
        effects: None,
        shell: Shell::default(),
    };
    queue.roundtrip(&mut state).unwrap();
    let surface = state.compositor.as_ref().unwrap().create_surface(&qh, ());
    if let Kind::Taskbar | Kind::Shell | Kind::Indicators = kind {
        // Binding the globals is all it takes.
    } else if let Kind::Locker = kind {
        let lock = state.lock_manager.as_ref().unwrap().lock(&qh, ());
        let surfaces = std::iter::once(surface.clone()).chain(std::iter::repeat_with(|| {
            let compositor = state.compositor.as_ref().unwrap();
            compositor.create_surface(&qh, ())
        }));
        for (output, surface) in state.outputs.iter().zip(surfaces) {
            let lock_surface = lock.get_lock_surface(&surface, output, &qh, ());
            state.lock_surfaces.push((lock_surface, surface));
        }
        state.lock = Some(lock);
    } else if let Kind::Pip = kind {
        let wm_base = state.wm_base.as_ref().unwrap();
        // Another one, so that there is something to mix it up with.
        let other = state.compositor.as_ref().unwrap().create_surface(&qh, ());
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        wm_base.get_xdg_surface(&other, &qh, ());
        let pip = state.pip_shell.as_ref().unwrap().get_pip(&xdg, &qh, ());
        pip.set_app_id("org.example.Video".into());
        state.pip = Some(pip);
    } else if let Kind::InputMethod = kind {
        state.log.lock().unwrap().size = (100, 30);
    } else if let Kind::Window | Kind::Of(_) | Kind::Writer | Kind::AskingWriter | Kind::Dialog(_) =
        kind
    {
        let wm_base = state.wm_base.as_ref().unwrap();
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg.get_toplevel(&qh, ());
        toplevel.set_title(format!("{color:06x}"));
        toplevel.set_app_id("org.example.App".into());
        match kind {
            Kind::Of(app_id) => toplevel.set_app_id(app_id.into()),
            Kind::Dialog(Dialog::Fixed | Dialog::TitleBar) => {
                toplevel.set_min_size(200, 100);
                toplevel.set_max_size(200, 100);
            }
            Kind::Dialog(Dialog::Modal) => {
                let dialogs = state.dialogs.as_ref().unwrap();
                dialogs.get_xdg_dialog(&toplevel, &qh, ()).set_modal();
            }
            Kind::Dialog(Dialog::Portal) => {
                let handle = EXPORTED.lock().unwrap().clone();
                let importer = state.importer.as_ref().unwrap();
                let parent = importer.import(handle, &qh, ());
                parent.set_parent_of(&surface);
            }
            _ => {}
        }
        state.toplevel = Some(toplevel);
    } else {
        let (layer, edge, height) = match kind {
            Kind::Wallpaper | Kind::Picture => (Layer::Background, Anchor::Top | Anchor::Bottom, 0),
            Kind::Widget => (Layer::Bottom, Anchor::Bottom, 100),
            Kind::Launcher => (Layer::Overlay, Anchor::Bottom, 100),
            Kind::Keys => (Layer::Top, Anchor::Bottom, 120),
            Kind::Glass => (Layer::Top, Anchor::Top, 100),
            _ => (Layer::Top, Anchor::Top, 40),
        };
        let shell = state.layer_shell.as_ref().unwrap();
        let layer = shell.get_layer_surface(&surface, None, layer, "test".into(), &qh, ());
        layer.set_anchor(edge | Anchor::Left | Anchor::Right);
        layer.set_size(0, height);
        match kind {
            Kind::Launcher => layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive),
            Kind::Wallpaper | Kind::Widget | Kind::Glass => layer.set_exclusive_zone(-1),
            Kind::Picture => {
                layer.set_exclusive_zone(-1);
                let region = state.compositor.as_ref().unwrap().create_region(&qh, ());
                surface.set_input_region(Some(&region));
            }
            _ => layer.set_exclusive_zone(height as i32),
        }
        state.layer = Some(layer);
        if let Kind::Glass = kind {
            let effects = state.effects.as_ref().unwrap();
            let effect = effects.get_background_effect(&surface, &qh, ());
            let region = state.compositor.as_ref().unwrap().create_region(&qh, ());
            region.add(100, -20, 400, 500);
            effect.set_blur_region(Some(&region));
        }
    }
    if !matches!(kind, Kind::Locker | Kind::InputMethod) {
        surface.commit();
    }
    state.surface = Some(surface);
    while !stop.load(Ordering::SeqCst) {
        let task = state.log.lock().unwrap().task.take();
        if let Some(task) = task {
            task(&mut state, &qh);
        }
        {
            let mut log = state.log.lock().unwrap();
            if let Some(title) = log.switch_to.take() {
                let window = log.windows.iter().find(|w| w.1 == title).unwrap();
                window.0.activate(state.seat.as_ref().unwrap());
            }
            if std::mem::take(&mut log.unlock) {
                state.lock.take().unwrap().unlock_and_destroy();
            }
        }
        if queue.roundtrip(&mut state).is_err() {
            let mut log = state.log.lock().unwrap();
            log.events.push("disconnected".into());
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for ClientState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name, interface, ..
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "wl_compositor" => state.compositor = Some(registry.bind(name, 4, qh, ())),
            "wl_shm" => state.shm = Some(registry.bind(name, 1, qh, ())),
            "xdg_wm_base" => state.wm_base = Some(registry.bind(name, 1, qh, ())),
            "xdg_wm_dialog_v1" => state.dialogs = Some(registry.bind(name, 1, qh, ())),
            "xx_pip_shell_v1" => state.pip_shell = Some(registry.bind(name, 1, qh, ())),
            "xdg_activation_v1" => state.activation = Some(registry.bind(name, 1, qh, ())),
            "zxdg_exporter_v2" => state.exporter = Some(registry.bind(name, 1, qh, ())),
            "zxdg_importer_v1" => state.importer = Some(registry.bind(name, 1, qh, ())),
            "zwlr_layer_shell_v1" => state.layer_shell = Some(registry.bind(name, 1, qh, ())),
            "ext_background_effect_manager_v1" if matches!(state.kind, Kind::Glass) => {
                state.effects = Some(registry.bind(name, 1, qh, ()));
            }
            "wl_output" => state.outputs.push(registry.bind(name, 1, qh, ())),
            "ext_session_lock_manager_v1" => {
                state.lock_manager = Some(registry.bind(name, 1, qh, ()));
            }
            "wl_seat" => {
                state.seat = Some(registry.bind(name, 5, qh, ()));
            }
            "zwlr_foreign_toplevel_manager_v1" if matches!(state.kind, Kind::Taskbar) => {
                state.toplevels = Some(registry.bind(name, 3, qh, ()));
            }
            "ext_workspace_manager_v1" if matches!(state.kind, Kind::Indicators) => {
                state.shell.workspaces = Some(registry.bind(name, 1, qh, ()));
            }
            "zwp_text_input_manager_v3"
                if matches!(state.kind, Kind::Writer | Kind::AskingWriter) =>
            {
                let version = match state.kind {
                    Kind::AskingWriter => 2,
                    _ => 1,
                };
                let manager: ZwpTextInputManagerV3 = registry.bind(name, version, qh, ());
                let seat = state.seat.as_ref().unwrap();
                state.shell.text = Some(manager.get_text_input(seat, qh, ()));
            }
            "zwp_input_method_manager_v2" if matches!(state.kind, Kind::InputMethod) => {
                let manager: ZwpInputMethodManagerV2 = registry.bind(name, 1, qh, ());
                let seat = state.seat.as_ref().unwrap();
                state.shell.input_method = Some(manager.get_input_method(seat, qh, ()));
            }
            "zwp_virtual_keyboard_manager_v1" if matches!(state.kind, Kind::InputMethod) => {
                let manager: ZwpVirtualKeyboardManagerV1 = registry.bind(name, 1, qh, ());
                let seat = state.seat.as_ref().unwrap();
                state.shell.keyboard = Some(manager.create_virtual_keyboard(seat, qh, ()));
            }
            _ if !matches!(state.kind, Kind::Shell) => {}
            "zwlr_output_power_manager_v1" => {
                state.shell.power = Some(registry.bind(name, 1, qh, ()));
            }
            "zwlr_output_manager_v1" => {
                state.shell.settings = Some(registry.bind(name, 1, qh, ()));
            }
            "ext_data_control_manager_v1" => {
                state.shell.clipboard = Some(registry.bind(name, 1, qh, ()));
            }
            "zwlr_screencopy_manager_v1" => {
                state.shell.screenshots = Some(registry.bind(name, 2, qh, ()));
            }
            "ext_image_copy_capture_manager_v1" => {
                state.shell.recorder = Some(registry.bind(name, 1, qh, ()));
            }
            "ext_output_image_capture_source_manager_v1" => {
                state.shell.sources = Some(registry.bind(name, 1, qh, ()));
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for ClientState {
    fn event(
        state: &mut Self,
        xdg: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let xdg_surface::Event::Configure { serial } = event else {
            return;
        };
        xdg.ack_configure(serial);
        state.draw(qh);
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer.ack_configure(serial);
                state.log.lock().unwrap().size = (width as i32, height as i32);
                if let Kind::SlowPanel = state.kind {
                    std::thread::sleep(Duration::from_millis(100));
                }
                state.draw(qh);
            }
            zwlr_layer_surface_v1::Event::Closed => {
                state.log.lock().unwrap().events.push("closed".into());
                layer.destroy();
                state.surface.take().unwrap().destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let entry = match event {
            ext_session_lock_v1::Event::Locked => "locked",
            _ => "finished",
        };
        state.log.lock().unwrap().events.push(entry.into());
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        surface: &ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            surface.ack_configure(serial);
            state.log.lock().unwrap().size = (width as i32, height as i32);
            let mut surfaces = state.lock_surfaces.iter();
            state.surface = surfaces.find(|s| s.0 == *surface).map(|s| s.1.clone());
            state.draw(qh);
        }
    }
}

impl ClientState {
    fn draw(&self, qh: &QueueHandle<Self>) {
        let state = self;
        let (w, h) = state.log.lock().unwrap().size;
        let file = tempfile::tempfile().unwrap();
        // The renderer for tests can only fade what has an alpha channel.
        let color = match state.kind {
            Kind::Glass => 0,
            _ => state.color | 0xff00_0000,
        };
        let is_green = |at: i32| matches!(state.kind, Kind::Picture) && at % w >= w / 2;
        let pixels: Vec<u8> = (0..w * h)
            .flat_map(|at| {
                if is_green(at) {
                    GREEN | 0xff00_0000
                } else {
                    color
                }
                .to_le_bytes()
            })
            .collect();
        std::io::Write::write_all(&mut &file, &pixels).unwrap();
        let pool = state
            .shm
            .as_ref()
            .unwrap()
            .create_pool(file.as_fd(), w * h * 4, qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, ());
        let surface = state.surface.as_ref().unwrap();
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, w, h);
        surface.commit();
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut log = state.log.lock().unwrap();
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                log.size = match state.kind {
                    Kind::Dialog(kind) if (width, height) == (0, 0) => match kind {
                        Dialog::Portal => (500, 390),
                        _ => (200, 100),
                    },
                    _ => (width, height),
                };
            }
            xdg_toplevel::Event::Close => log.events.push("close".into()),
            _ => {}
        }
    }
}

impl Dispatch<XxPipV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        pip: &XxPipV1,
        event: xx_pip_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xx_pip_v1::Event::ConfigureSize { width, height } => {
                state.log.lock().unwrap().size = match (width, height) {
                    (0, 0) => (200, 100),
                    size => size,
                };
            }
            xx_pip_v1::Event::ConfigureBounds { width, height } => {
                state.note(format!("at most {width}x{height}"));
            }
            xx_pip_v1::Event::Closed => {
                state.note("closed".into());
                pip.destroy();
            }
        }
    }
}

impl Dispatch<XdgActivationTokenV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        request: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            state.note(format!("token {token}"));
            request.destroy();
        }
    }
}

delegate_noop!(ClientState: XdgActivationV1);

impl Dispatch<wl_seat::WlSeat, ()> for ClientState {
    fn event(
        _: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(_),
        } = event
        {
            seat.get_touch(qh, ());
            seat.get_keyboard(qh, ());
        }
    }
}

impl Dispatch<wl_touch::WlTouch, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_touch::WlTouch,
        event: wl_touch::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_touch::Event::Down { serial, .. } = event {
            state.touch_serial = serial;
        }
        let title_bar = matches!(state.kind, Kind::Dialog(Dialog::TitleBar));
        if let (true, wl_touch::Event::Motion { .. }) = (title_bar, &event) {
            let (seat, toplevel) = (state.seat.as_ref(), state.toplevel.as_ref());
            toplevel.unwrap()._move(seat.unwrap(), state.touch_serial);
        }
        let entry = match event {
            wl_touch::Event::Down { id, x, y, .. } => format!("down {id} {x} {y}"),
            wl_touch::Event::Up { id, .. } => format!("up {id}"),
            wl_touch::Event::Motion { id, x, y, .. } => format!("motion {id} {x} {y}"),
            wl_touch::Event::Cancel => "cancel".into(),
            _ => return,
        };
        state.log.lock().unwrap().events.push(entry);
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter { .. } => state.log.lock().unwrap().focused = true,
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                ..
            } => {
                state.log.lock().unwrap().modifiers = mods_depressed | mods_latched | mods_locked;
            }
            wl_keyboard::Event::Key {
                key, state: way, ..
            } => {
                let mut log = state.log.lock().unwrap();
                let pressed = way == WEnum::Value(wl_keyboard::KeyState::Pressed);
                log.note_key(key, pressed);
            }
            wl_keyboard::Event::Leave { .. } => state.log.lock().unwrap().focused = false,
            _ => {}
        }
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            let window = (toplevel, String::new(), false);
            state.log.lock().unwrap().windows.push(window);
        }
    }

    event_created_child!(ClientState, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Event;
        let mut log = state.log.lock().unwrap();
        let index = log.windows.iter().position(|w| w.0 == *handle).unwrap();
        match event {
            Event::Title { title } => log.windows[index].1 = title,
            Event::State { state } => log.windows[index].2 = !state.is_empty(),
            Event::Closed => {
                log.windows.remove(index);
                handle.destroy();
            }
            _ => {}
        }
    }
}

impl ClientState {
    fn note(&self, event: String) {
        self.log.lock().unwrap().events.push(event);
    }
}

fn write_at(text: &ZwpTextInputV3, x: i32, y: i32) {
    text.set_cursor_rectangle(x, y, 2, 20);
    text.commit();
}

impl Dispatch<ZwpTextInputV3, ()> for ClientState {
    fn event(
        state: &mut Self,
        text: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_text_input_v3::Event;
        match event {
            Event::Enter { .. } => {
                text.enable();
                write_at(text, 50, 60);
            }
            Event::DeleteSurroundingText { before_length, .. } => {
                state.note(format!("delete {before_length}"));
            }
            Event::CommitString { text } => state.note(format!("insert {text:?}")),
            Event::Done { serial } => state.note(format!("done {serial}")),
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for ClientState {
    fn event(
        state: &mut Self,
        input_method: &ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let zwp_input_method_v2::Event::Deactivate = event {
            if let Some(grab) = state.shell.grab.take() {
                grab.release();
            }
        }
        if let zwp_input_method_v2::Event::Activate = event {
            state.shell.grab = Some(input_method.grab_keyboard(qh, ()));
            let surface = state.compositor.as_ref().unwrap().create_surface(qh, ());
            input_method.get_input_popup_surface(&surface, qh, ());
            state.surface = Some(surface);
            state.draw(qh);
        }
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwpInputMethodKeyboardGrabV2,
        event: zwp_input_method_keyboard_grab_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_input_method_keyboard_grab_v2::Event;
        let keyboard = state.shell.keyboard.as_ref().unwrap();
        match event {
            Event::Keymap { format, fd, size } => {
                state.note("keymap".into());
                keyboard.keymap(format.into(), fd.as_fd(), size);
            }
            Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                state.log.lock().unwrap().modifiers = mods_depressed;
                keyboard.modifiers(mods_depressed, mods_latched, mods_locked, group);
            }
            Event::Key {
                time,
                key,
                state: way,
                ..
            } => {
                let pressed = way == WEnum::Value(wl_keyboard::KeyState::Pressed);
                state.log.lock().unwrap().note_key(key, pressed);
                if key == ENTER {
                    keyboard.key(time, key, pressed.into());
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrOutputPowerV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwlrOutputPowerV1,
        event: zwlr_output_power_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_output_power_v1::Event::Mode {
            mode: WEnum::Value(mode),
        } = event
        {
            state.note(format!("screen {mode:?}"));
        }
    }
}

impl Dispatch<ZwlrOutputManagerV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwlrOutputManagerV1,
        event: zwlr_output_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_output_manager_v1::Event::Head { head } => state.shell.head = Some(head),
            zwlr_output_manager_v1::Event::Done { serial } => state.shell.serial = serial,
            _ => {}
        }
    }

    event_created_child!(ClientState, ZwlrOutputManagerV1, [
        zwlr_output_manager_v1::EVT_HEAD_OPCODE => (ZwlrOutputHeadV1, ()),
    ]);
}

impl Dispatch<ZwlrOutputHeadV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwlrOutputHeadV1,
        event: zwlr_output_head_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_output_head_v1::Event::Scale { scale } => state.note(format!("scale {scale}")),
            zwlr_output_head_v1::Event::Transform {
                transform: WEnum::Value(transform),
            } => state.note(format!("{transform:?}")),
            _ => {}
        }
    }

    event_created_child!(ClientState, ZwlrOutputHeadV1, [
        zwlr_output_head_v1::EVT_MODE_OPCODE => (ZwlrOutputModeV1, ()),
    ]);
}

impl Dispatch<ZwlrOutputConfigurationV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwlrOutputConfigurationV1,
        event: zwlr_output_configuration_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.note(format!("{event:?}"));
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &ExtDataControlDeviceV1,
        _: ext_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(ClientState, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event {
            state.note(format!("copied {mime_type}"));
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        frame: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format: WEnum::Value(format),
                width,
                height,
                stride,
            } => {
                let file = tempfile::tempfile().unwrap();
                let bytes = (stride * height) as i32;
                file.set_len(bytes as u64).unwrap();
                let shm = state.shm.as_ref().unwrap();
                let pool = shm.create_pool(file.as_fd(), bytes, qh, ());
                let (w, h) = (width as i32, height as i32);
                let buffer = pool.create_buffer(0, w, h, stride as i32, format, qh, ());
                if state.shell.wait {
                    frame.copy_with_damage(&buffer);
                } else {
                    frame.copy(&buffer);
                }
                state.shell.picture = Some(file);
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                let mut pixel = [0; 4];
                let file = state.shell.picture.take().unwrap();
                std::os::unix::fs::FileExt::read_exact_at(&file, &mut pixel, 0).unwrap();
                let color = u32::from_le_bytes(pixel) & 0x00ff_ffff;
                state.note(format!("picture {color:06x}"));
            }
            zwlr_screencopy_frame_v1::Event::Failed => state.note("no picture".into()),
            zwlr_screencopy_frame_v1::Event::Damage {
                x,
                y,
                width,
                height,
            } => state.note(format!("changed {x},{y} {width}x{height}")),
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let ext_image_copy_capture_session_v1::Event::BufferSize { width, height } = event {
            let (w, h) = (width as i32, height as i32);
            let file = tempfile::tempfile().unwrap();
            file.set_len((w * h * 4) as u64).unwrap();
            let shm = state.shm.as_ref().unwrap();
            let pool = shm.create_pool(file.as_fd(), w * h * 4, qh, ());
            let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, qh, ());
            state.shell.buffer = Some((buffer, file));
            state.note(format!("recording {w}x{h}"));
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        frame: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;
        match event {
            Event::Damage {
                x,
                y,
                width,
                height,
            } => state.note(format!("changed {x},{y} {width}x{height}")),
            Event::Ready => {
                frame.destroy();
                state.note("recorded".into());
            }
            Event::Failed { reason } => state.note(format!("failed {reason:?}")),
            _ => {}
        }
    }
}

impl Dispatch<ExtWorkspaceManagerV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ExtWorkspaceManagerV1,
        event: ext_workspace_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_workspace_manager_v1::Event;
        match event {
            Event::Workspace { workspace } => {
                state.shell.indicators.push((workspace, "?".into(), false));
            }
            Event::Done => {
                let shown = state.shell.indicators.iter().map(|(_, name, active)| {
                    let mark = if *active { "*" } else { "" };
                    format!("{name}{mark}")
                });
                state.note(shown.collect::<Vec<_>>().join(" "));
            }
            _ => {}
        }
    }

    event_created_child!(ClientState, ExtWorkspaceManagerV1, [
        ext_workspace_manager_v1::EVT_WORKSPACE_GROUP_OPCODE => (ExtWorkspaceGroupHandleV1, ()),
        ext_workspace_manager_v1::EVT_WORKSPACE_OPCODE => (ExtWorkspaceHandleV1, ()),
    ]);
}

impl Dispatch<ExtWorkspaceHandleV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        handle: &ExtWorkspaceHandleV1,
        event: ext_workspace_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_workspace_handle_v1::{Event, State};
        let indicators = &mut state.shell.indicators;
        let index = indicators.iter().position(|w| w.0 == *handle).unwrap();
        match event {
            Event::Name { name } => indicators[index].1 = name,
            Event::State {
                state: WEnum::Value(state),
            } => indicators[index].2 = state.contains(State::Active),
            Event::Removed => {
                indicators.remove(index);
                handle.destroy();
            }
            _ => {}
        }
    }
}

delegate_noop!(ClientState: ignore ExtWorkspaceGroupHandleV1);
delegate_noop!(ClientState: ZwlrOutputPowerManagerV1);
delegate_noop!(ClientState: ZwlrOutputConfigurationHeadV1);
delegate_noop!(ClientState: ignore ZwlrOutputModeV1);
delegate_noop!(ClientState: ExtDataControlManagerV1);
delegate_noop!(ClientState: ignore ExtDataControlSourceV1);
delegate_noop!(ClientState: ZwlrScreencopyManagerV1);
delegate_noop!(ClientState: ExtImageCopyCaptureManagerV1);
delegate_noop!(ClientState: ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(ClientState: ignore ExtImageCaptureSourceV1);
delegate_noop!(ClientState: ZwlrLayerShellV1);
delegate_noop!(ClientState: ZwpTextInputManagerV3);
delegate_noop!(ClientState: ZwpInputMethodManagerV2);
delegate_noop!(ClientState: ignore ZwpInputPopupSurfaceV2);
delegate_noop!(ClientState: ZwpVirtualKeyboardManagerV1);
delegate_noop!(ClientState: ZwpVirtualKeyboardV1);
delegate_noop!(ClientState: ExtSessionLockManagerV1);
delegate_noop!(ClientState: ignore wl_output::WlOutput);
delegate_noop!(ClientState: ignore ExtBackgroundEffectManagerV1);
delegate_noop!(ClientState: ExtBackgroundEffectSurfaceV1);
delegate_noop!(ClientState: ignore wl_region::WlRegion);
delegate_noop!(ClientState: wl_compositor::WlCompositor);
impl Dispatch<ZxdgExportedV2, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            *EXPORTED.lock().unwrap() = handle;
        }
    }
}

delegate_noop!(ClientState: XxPipShellV1);
delegate_noop!(ClientState: XdgWmDialogV1);
delegate_noop!(ClientState: XdgDialogV1);
delegate_noop!(ClientState: ZxdgExporterV2);
delegate_noop!(ClientState: ZxdgImporterV1);
delegate_noop!(ClientState: ignore ZxdgImportedV1);
delegate_noop!(ClientState: wl_shm_pool::WlShmPool);
delegate_noop!(ClientState: ignore wl_shm::WlShm);
delegate_noop!(ClientState: ignore wl_surface::WlSurface);
delegate_noop!(ClientState: ignore wl_buffer::WlBuffer);
impl Dispatch<wl_callback::WlCallback, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.note("frame".into());
    }
}
delegate_noop!(ClientState: ignore xdg_wm_base::XdgWmBase);

// ---- Driving the compositor ----

fn runtime_dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap().keep();
        std::env::set_var("XDG_RUNTIME_DIR", &dir);
        dir
    })
    .clone()
}

struct Rig {
    event_loop: EventLoop<'static, App>,
    app: App,
    time: Duration,
}

impl Rig {
    fn new(scale: i32) -> Self {
        runtime_dir();
        let event_loop = EventLoop::try_new().unwrap();
        let options = Options {
            scale: Some(scale),
            ..Options::default()
        };
        let mut app = App::new(&event_loop, options).unwrap();
        backend::headless::init(&mut app, (WIDTH, HEIGHT)).unwrap();
        // The tests say which lock program they want.
        app.lock.fallback.clear();
        Self {
            event_loop,
            app,
            time: Duration::from_secs(1),
        }
    }

    fn step(&mut self) {
        self.event_loop
            .dispatch(Duration::from_millis(5), &mut self.app)
            .unwrap();
        self.app.after_dispatch();
    }

    /// Run until `done` holds, or fail after a few seconds.
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for: {what}");
            self.step();
        }
    }

    /// Let programs end their animations, however long these take here.
    fn until_still(&mut self) {
        let mut last = (Instant::now(), self.pixels());
        self.until("a still picture", |rig| {
            let now = rig.pixels();
            if now != last.1 {
                last = (Instant::now(), now);
            }
            last.0.elapsed() > Duration::from_millis(200)
        });
    }

    /// Give clients time to receive anything already sent, and let animations end.
    fn settle(&mut self) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(100) || self.app.is_moving() {
            assert!(start.elapsed() < Duration::from_secs(5), "it never settles");
            self.step();
        }
    }

    /// Use these settings for animations. All that are left out are off.
    fn animate(&mut self, settings: &str) {
        use std::fmt::Write;
        let mut text = String::new();
        for name in [
            "slide",
            "split",
            "window-open",
            "window-close",
            "overview",
            "panel-open",
            "panel-close",
            "on-screen-keyboard",
            "rotation",
        ] {
            let table = format!("[animations.{name}]");
            match settings.split_once(&table) {
                Some((_, rest)) => {
                    let own = rest.split('[').next().unwrap();
                    writeln!(text, "{table}\n{own}").unwrap();
                }
                None => writeln!(text, "{table}\nenabled = false").unwrap(),
            }
        }
        let (config, problems) = Config::parse(&text);
        assert_eq!(problems, Vec::<String>::new());
        self.app.config.animations = config.animations;
        self.app.set_timings();
    }

    fn open(&mut self, color: u32) -> Client {
        let client = Client::start(&self.app, color);
        self.until("window to fill the screen", |rig| {
            rig.colors() == [color] && !rig.app.monitor.strip.is_moving()
        });
        client
    }

    /// Distinct colours along the middle row, left to right.
    fn colors(&mut self) -> Vec<u32> {
        let mut row = self.row();
        row.dedup();
        row
    }

    fn color_at(&mut self, x: i32, y: i32) -> u32 {
        self.row_at(y)[x as usize]
    }

    fn row(&mut self) -> Vec<u32> {
        self.row_at(HEIGHT / 2)
    }

    /// Whether every pixel has this colour.
    fn all(&mut self, color: u32) -> bool {
        self.pixels().iter().all(|c| *c == color)
    }

    fn row_at(&mut self, y: i32) -> Vec<u32> {
        let start = (y * WIDTH) as usize;
        self.pixels()[start..start + WIDTH as usize].to_vec()
    }

    /// The whole screen of the tablet, row by row.
    fn pixels(&mut self) -> Vec<u32> {
        self.pixels_of(self.app.tablet)
    }

    fn pixels_of(&mut self, monitor: MonitorId) -> Vec<u32> {
        let Some(Backend::Headless(screen)) = &mut self.app.backend else {
            panic!("not headless");
        };
        let pixels = screen.pixels(monitor).unwrap();
        pixels
            .chunks_exact(4)
            .map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0]))
            .collect()
    }

    fn down(&mut self, finger: u32, x: f64, y: f64) {
        self.app.touch_down(slot(finger), (x, y).into(), self.time);
        self.frame();
    }

    fn motion(&mut self, finger: u32, x: f64, y: f64) {
        self.app
            .touch_motion(slot(finger), (x, y).into(), self.time);
        self.frame();
    }

    fn up(&mut self, finger: u32) {
        self.app.touch_up(slot(finger), self.time);
        self.frame();
    }

    fn frame(&mut self) {
        self.app.touch_frame();
        self.time += Duration::from_millis(3);
        self.step();
    }

    fn command(&mut self, command: Command) {
        self.app.run_shortcut(Shortcut::Command(command));
    }

    /// Put three fingers down and slide them by `dx`, leaving them there.
    fn three_finger_drag(&mut self, dx: f64) {
        for i in 0..3 {
            self.down(i, 250.0 + 50.0 * f64::from(i), 200.0);
        }
        for step in 1..=20 {
            for i in 0..3 {
                let x = 250.0 + 50.0 * f64::from(i) + dx * f64::from(step) / 20.0;
                self.motion(i, x, 200.0);
            }
        }
    }

    fn three_finger_swipe_up(&mut self) {
        for i in 0..3 {
            self.down(i, 250.0 + 50.0 * f64::from(i), 300.0);
        }
        for step in 1..=10 {
            for i in 0..3 {
                let y = 300.0 - 20.0 * f64::from(step);
                self.motion(i, 250.0 + 50.0 * f64::from(i), y);
            }
        }
        self.lift();
    }

    /// Swipe with this many fingers from near the middle of the screen.
    fn swipe(&mut self, fingers: u32, (dx, dy): (f64, f64)) {
        let place = |i: u32, part: f64| {
            let x = 225.0 + 50.0 * f64::from(i) + dx * part;
            (x, 200.0 - dy / 2.0 + dy * part)
        };
        for i in 0..fingers {
            let (x, y) = place(i, 0.0);
            self.down(i, x, y);
        }
        for step in 1..=10 {
            for i in 0..fingers {
                let (x, y) = place(i, f64::from(step) / 10.0);
                self.motion(i, x, y);
            }
        }
        for i in 0..fingers {
            self.up(i);
        }
    }

    fn lift(&mut self) {
        for i in 0..3 {
            self.up(i);
        }
    }
}

fn slot(finger: u32) -> TouchSlot {
    Some(finger).into()
}

mod display;
mod keyboards;
mod security;
mod shell;
mod strip;
mod windows;

/// Run the real tapboard, 200 pixels high.
fn start_tapboard(rig: &mut Rig) -> tapboard::config::Config {
    start_tapboard_watching(rig, None)
}

fn start_tapboard_watching(
    rig: &mut Rig,
    watch: Option<tapboard::config::Watch>,
) -> tapboard::config::Config {
    let before = rig.app.monitor.usable.size.h;
    let config = tapboard::config::Config {
        height: 200,
        theme: tapboard::config::Theme::Dark,
        ..Default::default()
    };
    let stream = UnixStream::connect(runtime_dir().join(&rig.app.socket_name)).unwrap();
    let for_thread = config.clone();
    std::thread::spawn(move || {
        let connection = Connection::from_socket(stream).unwrap();
        // It ends with an error when the test does.
        let _ = tapboard::run(&connection, for_thread, watch);
    });
    rig.until("tapboard", |rig| {
        rig.app.monitor.usable.size.h == before - 200
    });
    rig.until("tapboard to draw", shows_tapboard);
    config
}

/// Whether its dark background is at the bottom of the screen.
fn shows_tapboard(rig: &mut Rig) -> bool {
    let [blue, green, red, _] = tapboard::config::Config::default().colors.background();
    rig.color_at(300, 398) == u32::from_be_bytes([0, red, green, blue])
}

/// Where a key is on the screen.
fn key(config: &tapboard::config::Config, name: &str) -> (f64, f64) {
    let key = config.layouts[0].letters.find(name).unwrap();
    let size = tapboard::layout::Size {
        width: f64::from(WIDTH),
        height: 200.0,
        strip: 0.0,
        side_margin: f64::from(config.side_margin),
        half: f64::from(config.split_width),
    };
    let (x, y) = key.area(size).center();
    (x, y + f64::from(HEIGHT) - 200.0)
}

fn lock(rig: &mut Rig) -> Client {
    let locker = Client::start_as(&rig.app, BLUE, Kind::Locker);
    rig.until("the lock", |_| locker.events() == ["locked"]);
    locker
}

fn unlock(client: &Client) {
    client.log.lock().unwrap().unlock = true;
}

/// Not a test. The next one runs this as a program.
#[test]
#[ignore = "run by another test"]
fn tapboard_as_a_program() {
    let config = tapboard::config::Config {
        height: 200,
        ..Default::default()
    };
    let _ = tapboard::run(&Connection::connect_to_env().unwrap(), config, None);
}

/// The setting for it.
fn own_tapboard() -> String {
    let tests = std::env::current_exe().unwrap();
    let tests = tests.display();
    format!("on-screen-keyboard = '{tests} --ignored --exact tapboard_as_a_program'")
}

/// Wait for a button in the overview, and tap it. With a wide font, some of one beside the screen
/// can show as well, so this takes one whose middle does.
fn tap_button(rig: &mut Rig, wanted: Button) {
    let middle = |shown: &Shown| shown.place.loc + shown.place.size.downscale(2.0).to_point();
    let mut place = None;
    rig.until("the button", |rig| {
        let shown = rig.app.overview_buttons().into_iter();
        let mut places = shown
            .filter(|shown| shown.button == wanted && shown.clip.contains(middle(shown)))
            .map(|shown| (shown.place, middle(&shown)));
        place = places.next();
        place.is_some() && !rig.app.monitor.overview.is_moving()
    });
    let (place, middle) = place.unwrap();
    // It is there to see, in the color of the frame.
    let edge = (middle.x as i32, place.loc.y as i32 + 3);
    rig.until("its picture", |rig| {
        rig.color_at(edge.0, edge.1) == 0xe5e5e5
    });
    rig.tap((middle.x, middle.y));
    rig.settle();
}

fn keys(client: &Client) -> Vec<String> {
    client.log.lock().unwrap().keys.clone()
}

/// How much of each colour there is in a pixel, from 0 to 100.
fn mix(pixel: u32) -> [u32; 3] {
    [pixel >> 16, pixel >> 8, pixel].map(|part| (part & 0xff) * 100 / 0xff)
}

/// Open a dialog and wait until it is in the middle of the screen.
fn open_dialog(rig: &mut Rig, color: u32, kind: Dialog) -> Client {
    let dialog = Client::start_as(&rig.app, color, Kind::Dialog(kind));
    rig.until("the dialog", |rig| {
        rig.color_at(300, 200) == color && dialog.focused() && !rig.app.is_moving()
    });
    dialog
}

/// The columns from the first to the last pixel of a colour, and the rows. All are -1 if it
/// is not there.
fn place_of(rig: &mut Rig, color: u32) -> [i32; 4] {
    let pixels = rig.pixels();
    let at = pixels.iter().enumerate().filter(|(_, c)| **c == color);
    let at: Vec<_> = at
        .map(|(i, _)| (i as i32 % WIDTH, i as i32 / WIDTH))
        .collect();
    [
        at.iter().map(|p| p.0).min().unwrap_or(-1),
        at.iter().map(|p| p.0).max().unwrap_or(-1),
        at.iter().map(|p| p.1).min().unwrap_or(-1),
        at.iter().map(|p| p.1).max().unwrap_or(-1),
    ]
}

/// Unlike the tablet's screen, so that they cannot be mixed up.
const MONITOR: (i32, i32) = (900, 300);

impl Rig {
    /// Plug in a monitor, which goes to the right of the tablet.
    fn plug(&mut self, name: &str) -> MonitorId {
        backend::headless::connect(&mut self.app, name, MONITOR).unwrap()
    }

    /// Distinct colours along the middle row of a monitor, left to right.
    fn colors_of(&mut self, monitor: MonitorId) -> Vec<u32> {
        let start = (MONITOR.1 / 2 * MONITOR.0) as usize;
        let mut row = self.pixels_of(monitor)[start..start + MONITOR.0 as usize].to_vec();
        row.dedup();
        row
    }

    fn mouse_by(&mut self, x: f64, y: f64) {
        self.app.move_pointer(&RelativeMotionEvent {
            delta: (x, y).into(),
            delta_unaccel: (x, y).into(),
            utime: 0,
        });
        self.step();
    }

    /// Move the mouse to a place, counted from the corner of the tablet's screen.
    fn mouse_to(&mut self, x: f64, y: f64) {
        let way = smithay::utils::Point::from((x, y)) - self.app.pointer.current_location();
        for _ in 0..10 {
            self.mouse_by(way.x / 10.0, way.y / 10.0);
        }
    }

    fn mouse_button(&mut self, state: ButtonState) {
        self.button(0x110, state);
    }

    fn button(&mut self, button: u32, state: ButtonState) {
        self.app.pointer_button(button, state, 0);
        self.step();
    }

    fn tap(&mut self, (x, y): (f64, f64)) {
        self.down(0, x, y);
        self.up(0);
    }
}

/// Stands in for systemd-logind.
struct Logind(Arc<Mutex<Vec<String>>>);

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Logind {
    fn inhibit(&self, what: &str, _who: &str, _why: &str, mode: &str) -> zbus::zvariant::OwnedFd {
        self.0.lock().unwrap().push(format!("{mode} {what}"));
        let file = std::fs::File::open("/dev/null").unwrap();
        std::os::fd::OwnedFd::from(file).into()
    }

    fn suspend(&self, may_ask: bool) {
        self.0.lock().unwrap().push(format!("suspend {may_ask}"));
    }

    fn power_off(&self, may_ask: bool) {
        self.0.lock().unwrap().push(format!("power off {may_ask}"));
    }

    fn can_suspend(&self) -> &str {
        "yes"
    }

    fn can_reboot(&self) -> &str {
        "challenge"
    }

    fn can_power_off(&self) -> &str {
        "yes"
    }

    #[zbus(property)]
    fn lid_closed(&self) -> bool {
        false
    }
}

impl Logind {
    /// It stays for as long as the connection.
    fn start(bus: &pretend::Bus) -> (Arc<Mutex<Vec<String>>>, zbus::blocking::Connection) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let connection = zbus::blocking::connection::Builder::address(bus.address.as_str())
            .unwrap()
            .serve_at("/org/freedesktop/login1", Self(calls.clone()))
            .unwrap()
            .name("org.freedesktop.login1")
            .unwrap()
            .build()
            .unwrap();
        (calls, connection)
    }
}

impl Rig {
    fn wait(&mut self, time: Duration) {
        let start = Instant::now();
        while start.elapsed() < time {
            self.step();
        }
    }

    fn open_app_and_terminal(&mut self, dir: &Path) -> (Client, Client) {
        let apps = dir.join("applications");
        std::fs::create_dir(&apps).unwrap();
        let entry = "[Desktop Entry]\nName=Term\nCategories=System;TerminalEmulator;\n";
        std::fs::write(apps.join("org.example.Term.desktop"), entry).unwrap();
        self.app.terminals.library = tapdraw::Library::of(vec![dir.into()]);
        let app = self.open(RED);
        let terminal = Client::start_as(&self.app, GREEN, Kind::Of("org.example.Term"));
        self.until("the terminal", |_| terminal.focused());
        self.until("what it is", |rig| {
            matches!(
                rig.app.shortcut_target,
                Target::App {
                    is_terminal: true,
                    ..
                }
            )
        });
        (app, terminal)
    }

    fn press_power_button(&mut self) {
        self.app.power_button(true);
        self.app.power_button(false);
        self.settle();
    }
}

/// The lock screen of tap-shell, with "ab" as the password. Returns the passwords that it had
/// checked.
fn start_tap_lock(rig: &Rig) -> (JoinHandle<bool>, Arc<Mutex<Vec<String>>>) {
    use tap_lock::checker::{serve, Checker};
    let tried = Arc::new(Mutex::new(Vec::new()));
    let log = tried.clone();
    let start = move || {
        let log = log.clone();
        let (own, other) = UnixStream::pair()?;
        std::thread::spawn(move || {
            serve(other, |password, _| {
                let password = String::from_utf8_lossy(password).into_owned();
                log.lock().unwrap().push(password.clone());
                password == "ab"
            })
        });
        Ok(own)
    };
    let stream = UnixStream::connect(runtime_dir().join(&rig.app.socket_name)).unwrap();
    let thread = std::thread::spawn(move || {
        let connection = Connection::from_socket(stream).unwrap();
        let checker = Checker::new(Box::new(start)).unwrap();
        tap_lock::run(&connection, None, checker).is_ok()
    });
    (thread, tried)
}

/// Opens the overview, and goes back from there.
fn swipe_from_the_left(rig: &mut Rig) {
    rig.down(0, 5.0, 200.0);
    for step in 1..=20 {
        rig.motion(0, 5.0 + 10.0 * f64::from(step), 200.0);
    }
    rig.up(0);
}

/// Open the overview and wait for the windows to be in place.
fn open_overview(rig: &mut Rig) {
    swipe_from_the_left(rig);
    assert!(rig.app.monitor.overview.is_open());
    rig.until("the overview", |rig| !rig.app.monitor.overview.is_moving());
    rig.settle();
}
