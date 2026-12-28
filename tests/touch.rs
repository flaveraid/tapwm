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
    config::{Command, Config},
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

#[path = "../tap-shell/tests/pretend/mod.rs"]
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
delegate_noop!(ClientState: ignore wl_callback::WlCallback);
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
            rig.colors() == [color] && !rig.app.strip.is_moving()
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

#[test]
fn windows_fill_the_screen_and_take_focus() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    assert_eq!(red.log.lock().unwrap().size, (WIDTH, HEIGHT));
    rig.until("focus", |_| red.focused());
    let green = rig.open(GREEN);
    rig.until("focus to move", |_| green.focused() && !red.focused());
}

#[test]
fn scale_halves_the_size_apps_see() {
    let mut rig = Rig::new(2);
    let red = Client::start(&rig.app, RED);
    rig.until("window to fill the screen", |rig| {
        // Upscaling blends the outermost pixels, so look just inside them.
        let row = rig.row();
        row[2..WIDTH as usize - 2].iter().all(|c| *c == RED)
    });
    assert_eq!(red.log.lock().unwrap().size, (WIDTH / 2, HEIGHT / 2));
}

#[test]
fn one_finger_reaches_the_app() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.down(0, 120.0, 80.0);
    rig.motion(0, 130.0, 90.0);
    rig.up(0);
    rig.until("the touch", |_| red.events().len() >= 3);
    assert_eq!(red.events(), ["down 0 120 80", "motion 0 130 90", "up 0"]);
}

#[test]
fn three_finger_swipe_changes_window() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);

    rig.three_finger_drag(300.0);
    rig.until("both windows to show", |rig| {
        let colors = rig.colors();
        colors.first() == Some(&RED) && colors.last() == Some(&GREEN) && colors.len() == 3
    });
    rig.lift();
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.until("focus to move", |_| red.focused() && !green.focused());
}

#[test]
fn touchpad_swipe_changes_window() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);

    rig.app.touchpad_begin(3, true, rig.time);
    for _ in 0..20 {
        rig.time += Duration::from_millis(5);
        rig.app.touchpad_motion((15.0, 0.0).into(), rig.time);
    }
    rig.until("both windows to show", |rig| {
        let colors = rig.colors();
        colors.first() == Some(&RED) && colors.last() == Some(&GREEN)
    });
    rig.app.touchpad_end(false, rig.time);
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.until("focus to move", |_| red.focused() && !green.focused());

    // Scrolling now goes to the window that moved under the pointer.
    rig.app.refresh_pointer_focus();
    let under = rig.app.pointer.current_focus();
    let shown = rig.app.strip.focused().and_then(|w| w.wl_surface());
    assert!(under.is_some());
    assert_eq!(under, shown.map(|surface| surface.into_owned()));
}

#[test]
fn app_is_told_its_touches_were_taken() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.three_finger_drag(300.0);
    rig.lift();
    rig.settle();

    let events = green.events();
    let cancel = events
        .iter()
        .position(|e| e == "cancel")
        .expect("no cancel was sent");
    let downs = events.iter().filter(|e| e.starts_with("down")).count();
    assert_eq!(downs, 2, "the third finger must not reach the app");
    assert!(
        events[cancel..].iter().all(|e| e == "cancel"),
        "app saw touches after the cancel: {events:?}"
    );

    // The next ordinary tap works as usual, on the window now showing.
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.down(0, 10.0, 10.0);
    rig.up(0);
    rig.settle();
    assert_eq!(_red.events(), ["down 0 10 10", "up 0"]);
}

#[test]
fn short_swipe_springs_back() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.three_finger_drag(40.0);
    rig.time += Duration::from_millis(500);
    rig.lift();
    rig.until("the green window", |rig| rig.colors() == [GREEN]);
    assert!(green.focused());
}

#[test]
fn slow_swipe_with_a_finger_dropping_out_keeps_hold() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);

    for i in 0..3 {
        rig.down(i, 200.0 + 50.0 * f64::from(i), 200.0);
    }
    // 100 pixels in two seconds. The middle finger is lost a third of the way
    // through and comes back a little later.
    for step in 1..=20 {
        rig.time += Duration::from_millis(100);
        for i in 0..3 {
            let x = 200.0 + 50.0 * f64::from(i) + 5.0 * f64::from(step);
            match (i, step) {
                (1, 7) => rig.up(1),
                (1, 8..=9) => {}
                (1, 10) => rig.down(1, x, 200.0),
                _ => rig.motion(i, x, 200.0),
            }
        }
        assert!(
            step < 5 || rig.app.strip.is_dragging(),
            "lost hold of the window at step {step}"
        );
    }
    rig.time += Duration::from_millis(500);
    rig.lift();
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.until("focus to move", |_| red.focused() && !green.focused());
}

#[test]
fn background_program_draws_behind_the_windows() {
    let mut rig = Rig::new(1);
    let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
    rig.until("the wallpaper", |rig| rig.colors() == [BLUE]);
    let _red = rig.open(RED);
    let _green = rig.open(GREEN);
    // Past the last window.
    rig.three_finger_drag(-300.0);
    rig.until("the wallpaper at the end", |rig| {
        rig.colors() == [GREEN, BLUE]
    });
}

#[test]
fn the_wallpaper_moves_a_little_with_the_windows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "").unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path.clone());
    let picture = Client::start_as(&rig.app, BLUE, Kind::Picture);
    // Where its left half ends.
    let half = |rig: &mut Rig| {
        let row = rig.row_at(200);
        row.iter().filter(|color| **color == BLUE).count() as i32
    };
    // It is a quarter wider than the screen.
    let wide = WIDTH * 5 / 4;
    rig.until("the picture", |rig| half(rig) == wide / 2);
    assert_eq!(picture.size(), (wide, HEIGHT));

    let _red = rig.open(RED);
    let _white = rig.open(0xff_ffff);
    rig.three_finger_drag(-300.0);
    rig.lift();
    rig.until("the empty page", |rig| {
        rig.row_at(200).iter().all(|c| [BLUE, GREEN].contains(c))
    });
    rig.settle();
    let moved = half(&mut rig);
    assert!((wide / 2 - 100..wide / 2 - 40).contains(&moved), "{moved}");
    // It does not cost anything once it is there.
    assert!(!rig.app.is_moving());

    // It stays there behind the lock screen, which makes it darker.
    let (thread, _) = start_tap_lock(&rig);
    rig.until("the lock screen", |rig| {
        rig.app.lock.is_covered() && rig.color_at(5, 200) != BLUE
    });
    let row = rig.row_at(100);
    let is_blue = |color: &u32| (color & 0xff) > (color >> 8 & 0xff);
    assert!(is_blue(&row[moved as usize - 5]) && !is_blue(&row[moved as usize + 5]));
    drop(thread);
}

#[test]
fn the_wallpaper_can_stay_where_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "moving-wallpaper = false").unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path.clone());
    let picture = Client::start_as(&rig.app, BLUE, Kind::Picture);
    let whole = |rig: &mut Rig| {
        let row = rig.row_at(200);
        let middle = WIDTH as usize / 2;
        picture.size() == (WIDTH, HEIGHT) && row[middle - 1] == BLUE && row[middle] == GREEN
    };
    rig.until("the picture", whole);

    std::fs::write(&path, "moving-wallpaper = true").unwrap();
    rig.until("a wider one", |_| picture.size().0 > WIDTH);
    std::fs::write(&path, "moving-wallpaper = false").unwrap();
    rig.until("the picture as before", whole);

    // What takes touches stays within reach.
    std::fs::write(&path, "moving-wallpaper = true").unwrap();
    rig.until("a wider one again", |_| picture.size().0 > WIDTH);
    let files = Client::start_as(&rig.app, RED, Kind::Wallpaper);
    rig.until("the files on the desktop", |rig| rig.all(RED));
    assert_eq!(files.size(), (WIDTH, HEIGHT));
}

/// Settings where the gestures under test leave a file behind.
fn config_file(dir: &Path, name: &str, gesture: &str) -> PathBuf {
    let path = dir.join("config.toml");
    let made = dir.join(name);
    std::fs::write(
        &path,
        format!("[[gesture]]\n{gesture}\nrun = 'touch {}'", made.display()),
    )
    .unwrap();
    path
}

#[test]
fn edge_swipe_runs_a_command_and_changes_apply_live() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let gesture = "fingers = 1\nswipe = 'right'\nedge = 'left'";
    rig.app
        .watch_config(config_file(dir.path(), "first", gesture));
    let swipe = |rig: &mut Rig| {
        rig.down(0, 5.0, 200.0);
        for x in 1..=20 {
            rig.motion(0, 5.0 + 10.0 * f64::from(x), 200.0);
        }
        rig.up(0);
    };
    swipe(&mut rig);
    rig.until("the command to run", |_| dir.path().join("first").exists());

    // Longer name, and time for the clock of a coarse file system to move on.
    std::thread::sleep(Duration::from_millis(20));
    config_file(dir.path(), "second", gesture);
    rig.until("the changed command to run", |rig| {
        swipe(rig);
        dir.path().join("second").exists()
    });
    assert_eq!(
        red.events(),
        Vec::<String>::new(),
        "gestures leaked to the app"
    );
}

#[test]
fn a_mistake_in_the_settings_shows_until_it_is_tapped_or_fixed() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("config.toml");
    let fine = "[colors]\nbackground = '#101112'\n";
    std::fs::write(&settings, format!("{fine}{fine}")).unwrap();
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.app.watch_config(settings.clone());
    let shows = |rig: &mut Rig| rig.pixels().contains(&0xffffff);
    rig.until("the message", shows);

    // A tap hides it, and is not for the window below.
    rig.tap((f64::from(WIDTH) / 2.0, 40.0));
    rig.until("the message to go", |rig| rig.all(RED));
    rig.settle();
    assert_eq!(red.events(), Vec::<String>::new());

    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&settings, format!("{fine}no-such-setting = 1\n")).unwrap();
    rig.until("the next message", shows);
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&settings, fine).unwrap();
    rig.until("the message to go again", |rig| rig.all(RED));
    rig.tap((f64::from(WIDTH) / 2.0, 40.0));
    rig.until("the tap", |_| !red.events().is_empty());
}

#[test]
fn a_color_file_changes_the_colors_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("config.toml");
    std::fs::write(&settings, "[colors]\nbackground = '#101112'").unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(settings.clone());
    rig.until("the color from the settings", |rig| rig.all(0x101112));

    let colors = dir.path().join("colors.toml");
    let all = "[colors]\nbackground = '#201112'\nline = '#301112'\nhandle = '#401112'\n\
               frame = '#501112'";
    std::fs::write(&colors, all).unwrap();
    rig.until("the color from the color file", |rig| rig.all(0x201112));

    let _red = rig.open(RED);
    let _green = rig.open(GREEN);
    rig.three_finger_swipe_up();
    let shows = |color| move |rig: &mut Rig| rig.pixels().contains(&color);
    rig.until("the line", shows(0x301112));
    rig.until("the handle", shows(0x401112));
    std::fs::write(&colors, all.replace("line = '#30", "line = '#36")).unwrap();
    rig.until("another line", |rig| {
        let pixels = rig.pixels();
        pixels.contains(&0x361112) && !pixels.contains(&0x301112)
    });

    open_overview(&mut rig);
    rig.until("the frame", shows(0x501112));
    std::fs::write(&colors, all.replace("frame = '#50", "frame = '#56")).unwrap();
    rig.until("another frame", |rig| {
        let pixels = rig.pixels();
        pixels.contains(&0x561112) && !pixels.contains(&0x501112)
    });
}

#[test]
fn events_are_reported_to_a_command() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let log = dir.path().join("log");
    let command = format!("echo \"$TAPWM_EVENT\" >> {}", log.display());
    std::fs::write(&path, format!("event-command = '{command}'")).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    let _red = rig.open(RED);
    rig.three_finger_swipe_up();
    let seen = |text: &str| {
        let log = std::fs::read_to_string(&log).unwrap_or_default();
        log.lines().any(|line| line == text)
    };
    rig.until("the reports", |_| {
        seen("Window opened: ff0000") && seen("3 fingers, swipe up: split")
    });
}

#[test]
fn tap_at_an_edge_still_reaches_the_app() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.down(0, 300.0, 395.0);
    rig.settle();
    assert_eq!(red.events(), Vec::<String>::new());
    rig.up(0);
    rig.until("the tap", |_| red.events() == ["down 0 300 395", "up 0"]);

    // Press and hold arrives without waiting for the finger to lift.
    rig.down(0, 200.0, 395.0);
    rig.until("the press", |_| red.events().len() == 3);
    rig.up(0);
    rig.until("the release", |_| red.events().len() == 4);
}

#[test]
fn three_finger_swipe_down_opens_the_overview_and_goes_back() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.swipe(3, (0.0, 200.0));
    assert!(rig.app.overview.is_open());
    rig.until("the overview", |rig| !rig.app.overview.is_moving());
    // Swiping up a window there closes it. The same swipe does not.
    rig.swipe(3, (0.0, 200.0));
    assert!(!rig.app.overview.is_open());
    rig.until("the green window", |rig| rig.all(GREEN) && green.focused());
    for client in [&red, &green] {
        assert!(!client.events().contains(&"close".into()));
    }
}

#[test]
fn three_fingers_on_a_touchpad_go_through_the_overview() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let _green = rig.open(GREEN);
    let _blue = rig.open(BLUE);
    let swipe = |rig: &mut Rig, (x, y): (f64, f64)| {
        for _ in 0..20 {
            rig.time += Duration::from_millis(5);
            let step = (x / 20.0, y / 20.0);
            rig.app.touchpad_motion(step.into(), rig.time);
        }
    };
    let rest = |rig: &mut Rig| {
        rig.time += Duration::from_millis(200);
        rig.app.touchpad_end(false, rig.time);
        rig.until("the overview", |rig| !rig.app.overview.is_moving());
    };

    // Down and on to the side, past two windows.
    rig.app.touchpad_begin(3, true, rig.time);
    swipe(&mut rig, (0.0, 100.0));
    assert!(rig.app.overview.is_open());
    swipe(&mut rig, (430.0, 0.0));
    rest(&mut rig);
    assert!(rig.app.overview.is_open());
    assert_eq!(rig.app.overview.position(), Some(0.0));
    assert_eq!(middle_of(&mut rig, RED).0.round(), 300.0);
    assert!(!red.focused());

    // A swipe of its own does the same.
    rig.app.touchpad_begin(3, true, rig.time);
    swipe(&mut rig, (-430.0, 0.0));
    rest(&mut rig);
    assert_eq!(rig.app.overview.position(), Some(2.0));
    rig.app.touchpad_begin(3, true, rig.time);
    swipe(&mut rig, (430.0, 0.0));
    rest(&mut rig);

    // On the screen, the row stays below the fingers.
    for i in 0..3 {
        rig.down(i, 300.0 + 40.0 * f64::from(i), 200.0);
    }
    for step in 1..=20 {
        for i in 0..3 {
            let x = 300.0 + 40.0 * f64::from(i) - 5.0 * f64::from(step);
            rig.motion(i, x, 200.0);
        }
    }
    let way = rig.app.overview.position().unwrap() * rig.app.overview.pitch();
    assert!((85.0..=100.0).contains(&way), "{way}");
    (0..3).for_each(|i| rig.up(i));
    rig.until("the overview", |rig| !rig.app.overview.is_moving());
    assert_eq!(rig.app.overview.position(), Some(1.0));
    rig.app.touchpad_begin(3, true, rig.time);
    swipe(&mut rig, (200.0, 0.0));
    rest(&mut rig);

    // Swiping down again goes to the window in the middle.
    rig.app.touchpad_begin(3, true, rig.time);
    swipe(&mut rig, (0.0, 100.0));
    rig.app.touchpad_end(false, rig.time);
    rig.until("the red window", |rig| rig.all(RED) && red.focused());
}

#[test]
fn four_finger_pinches_open_the_overview_and_go_to_a_window() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    // Fingers this far from a place, as a hand would be.
    let hand = |rig: &mut Rig, (x, y): (f64, f64), reach: f64, land: bool| {
        for (i, (dx, dy)) in (0..).zip([(-0.7, 0.7), (-0.5, -0.8), (0.3, -0.9), (0.9, -0.2)]) {
            let at = (x + dx * reach, y + dy * reach);
            if land {
                rig.down(i, at.0, at.1);
            } else {
                rig.motion(i, at.0, at.1);
            }
        }
    };
    let pinch = |rig: &mut Rig, at: (f64, f64), from: f64, to: f64| {
        hand(rig, at, from, true);
        for step in 1..=20 {
            let reach = from + (to - from) * f64::from(step) / 20.0;
            hand(rig, at, reach, false);
        }
    };
    let lift = |rig: &mut Rig| (0..4).for_each(|i| rig.up(i));
    let middle = (300.0, 200.0);

    // Not far enough: the window gets smaller, and goes back.
    pinch(&mut rig, middle, 160.0, 125.0);
    rig.until("a smaller window", |rig| rig.color_at(2, 200) != GREEN);
    assert_eq!(rig.color_at(300, 200), GREEN);
    lift(&mut rig);
    assert!(!rig.app.overview.is_open());
    rig.until("the window", |rig| rig.all(GREEN) && green.focused());

    pinch(&mut rig, middle, 160.0, 50.0);
    lift(&mut rig);
    assert!(rig.app.overview.is_open());
    rig.until("the overview", |rig| !rig.app.overview.is_moving());
    // Pinching in once more changes nothing.
    pinch(&mut rig, middle, 160.0, 50.0);
    lift(&mut rig);
    assert!(rig.app.overview.is_open());

    // Spreading goes to the window under the fingers.
    let at = middle_of(&mut rig, RED);
    pinch(&mut rig, at, 40.0, 130.0);
    lift(&mut rig);
    rig.until("the red window", |rig| {
        rig.all(RED) && red.focused() && !rig.app.overview.is_showing()
    });
    // Without the overview, it does nothing.
    pinch(&mut rig, middle, 40.0, 150.0);
    lift(&mut rig);
    rig.settle();
    assert!(rig.all(RED));

    // The same on a touchpad.
    for (zoom, open) in [(0.4, true), (2.5, false)] {
        rig.app.touchpad_begin(4, true, rig.time);
        rig.app.touchpad_pinch((1.0 + zoom) / 2.0, rig.time);
        rig.app.touchpad_pinch(zoom, rig.time);
        rig.app.touchpad_end(false, rig.time);
        assert_eq!(rig.app.overview.is_open(), open);
        rig.settle();
    }
    rig.until("the red window", |rig| rig.all(RED));
    let events = [red.events(), green.events()].concat();
    assert!(!events.contains(&"close".to_string()));
}

#[test]
fn four_finger_swipes_move_the_window_to_the_monitor() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    // Nothing happens without one.
    rig.swipe(4, (200.0, 0.0));
    rig.settle();
    assert_eq!(rig.colors(), [GREEN]);

    let monitor = rig.plug("A");
    rig.until("the monitor", |rig| rig.colors_of(monitor) == [BACKGROUND]);
    rig.swipe(4, (200.0, 0.0));
    rig.until("the window to move", |rig| {
        rig.colors_of(monitor) == [GREEN] && rig.colors() == [RED] && green.focused()
    });
    // On the touchscreen, it is always the window on the tablet that goes.
    rig.swipe(4, (-200.0, 0.0));
    rig.until("the other to move", |rig| {
        rig.colors_of(monitor) == [RED] && rig.colors() == [BACKGROUND] && red.focused()
    });
    // On a touchpad, it is the one in use.
    rig.app.touchpad_begin(4, true, rig.time);
    rig.app.touchpad_motion((-100.0, 0.0).into(), rig.time);
    rig.app.touchpad_end(false, rig.time);
    rig.until("the window to come back", |rig| {
        rig.colors() == [RED] && rig.colors_of(monitor) == [GREEN] && red.focused()
    });
}

#[test]
fn launcher_draws_on_top_takes_the_keyboard_and_closes_when_tapping_outside() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let launcher = Client::start_as(&rig.app, BLUE, Kind::Launcher);
    rig.until("the launcher", |rig| {
        rig.color_at(300, 350) == BLUE && launcher.focused() && !red.focused()
    });
    assert_eq!(rig.color_at(300, 200), RED);

    rig.down(0, 300.0, 350.0);
    rig.up(0);
    rig.until("the tap", |_| {
        launcher.events() == ["down 0 300 50", "up 0"]
    });

    rig.down(0, 300.0, 100.0);
    rig.up(0);
    rig.until("the launcher to close", |rig| {
        rig.color_at(300, 350) == RED && red.focused()
    });
    assert_eq!(
        red.events(),
        Vec::<String>::new(),
        "the tap should only dismiss"
    );
}

#[test]
fn windows_make_room_for_a_panel() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let mut panel = Client::start_as(&rig.app, BLUE, Kind::Panel);
    rig.until("the window to shrink", |rig| {
        rig.color_at(300, 20) == BLUE && red.log.lock().unwrap().size == (WIDTH, HEIGHT - 40)
    });
    rig.down(0, 100.0, 140.0);
    rig.up(0);
    rig.until("the tap", |_| red.events() == ["down 0 100 100", "up 0"]);
    panel.kill();
    rig.until("the window to grow back", |rig| {
        rig.color_at(300, 20) == RED && red.log.lock().unwrap().size == (WIDTH, HEIGHT)
    });
}

#[test]
fn closed_window_slides_away_without_leaving_a_hole() {
    // The left neighbour comes in, or for the first window the right one.
    for first in [false, true] {
        let mut rig = Rig::new(1);
        rig.animate("[animations.slide]");
        let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
        let red = rig.open(RED);
        let green = rig.open(GREEN);
        rig.settle();
        let (mut closed, order) = if first {
            rig.app.move_focus(-1);
            rig.settle();
            (red, [RED, GREEN])
        } else {
            (green, [RED, GREEN])
        };
        // As abrupt as it gets: the app is gone at once.
        closed.kill();
        let mut both = 0;
        rig.until("the other window", |rig| {
            let mut colors = rig.colors();
            // The line between two windows shows what is behind it.
            colors.retain(|color| *color != BLUE);
            let half = rig.row().iter().filter(|c| **c == BLUE).count();
            assert!(half <= 4, "{half} pixels of wallpaper, first: {first}");
            both += usize::from(colors == order);
            rig.app.strip.items().count() == 1 && !rig.app.strip.is_moving()
        });
        assert!(both > 3, "only {both} frames with both windows");
    }
}

#[test]
fn closing_one_of_two_leaves_no_hole() {
    for close_left in [false, true] {
        let mut rig = Rig::new(1);
        rig.animate("[animations.split]");
        let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
        let mut red = rig.open(RED);
        let mut green = rig.open(GREEN);
        rig.three_finger_swipe_up();
        rig.until("the split", |_| {
            red.size().0 == 299 && green.size().0 == 299
        });
        rig.settle();
        let left = if close_left { &mut green } else { &mut red };
        let left_size = left.log.clone();
        if close_left { &mut red } else { &mut green }.kill();
        rig.until("the whole screen", |rig| {
            let hole = rig.row().iter().filter(|c| **c == BLUE).count();
            assert!(hole <= 4, "{hole} pixels of wallpaper");
            rig.colors().len() == 1 && left_size.lock().unwrap().size.0 == WIDTH
        });
    }
}

#[test]
fn app_crash_during_a_swipe_is_survived() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let mut green = rig.open(GREEN);
    let blue = rig.open(BLUE);

    // Kill the window being dragged into view, mid-swipe.
    rig.three_finger_drag(300.0);
    rig.settle();
    green.kill();
    rig.settle();
    rig.lift();
    rig.until("a surviving window", |rig| {
        let colors = rig.colors();
        !rig.app.strip.is_settling() && (colors == [RED] || colors == [BLUE])
    });
    assert_eq!(rig.app.strip.items().count(), 2);
    assert!(red.focused() || blue.focused());
}

#[test]
fn closing_every_window_leaves_an_empty_screen() {
    let mut rig = Rig::new(1);
    let mut red = rig.open(RED);
    red.kill();
    rig.until("the window to go", |rig| {
        rig.app.strip.items().next().is_none()
    });
    rig.settle();
    rig.until("it to slide away", |rig| !rig.colors().contains(&RED));
    rig.three_finger_drag(300.0);
    rig.lift();
    rig.open(GREEN);
}

#[test]
fn two_windows_share_the_screen_and_the_separator_resizes_them() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.three_finger_swipe_up();
    // A line of 2 pixels between them, and the handle in the middle of that.
    rig.until("half the screen each", |_| {
        red.size() == (299, HEIGHT) && green.size() == (299, HEIGHT)
    });
    rig.settle();
    assert_eq!((rig.color_at(298, 9), rig.color_at(301, 9)), (RED, GREEN));
    let gap = rig.color_at(300, 9);
    let handle = rig.color_at(300, 200);
    assert!(![RED, GREEN, handle].contains(&gap));
    assert!(![RED, GREEN].contains(&handle));

    // Grab it slightly off centre. It must not jump.
    rig.down(0, 310.0, 200.0);
    for step in 1..=10 {
        rig.motion(0, 310.0 + 10.0 * f64::from(step), 200.0);
    }
    rig.up(0);
    rig.settle();
    assert_eq!((rig.color_at(398, 9), rig.color_at(401, 9)), (RED, GREEN));
    assert_eq!((red.size().0, green.size().0), (399, 199));
    assert_eq!(red.events(), Vec::<String>::new(), "it saw the drag");

    // Away from the handle, touches this close belong to the app.
    rig.down(0, 385.0, 50.0);
    rig.up(0);
    rig.until("the tap", |_| red.events().len() == 2);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "separator-width = 20").unwrap();
    rig.app.watch_config(path);
    rig.until("a wider line", |_| red.size().0 + green.size().0 == 580);
}

#[test]
fn touching_a_shared_window_gives_it_focus() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.three_finger_swipe_up();
    rig.until("the split", |_| {
        red.size().0 == 299 && green.size().0 == 299
    });
    rig.settle();
    let before = red.events().len();
    rig.down(0, 100.0, 50.0);
    rig.up(0);
    rig.until("focus to move", |_| red.focused() && !green.focused());
    rig.until("the tap", |_| {
        red.events()[before..] == ["down 0 100 50", "up 0"]
    });

    // Swiping up again keeps that window on screen.
    rig.three_finger_swipe_up();
    rig.until("the whole screen", |rig| rig.colors() == [RED]);
    assert_eq!(red.size(), (WIDTH, HEIGHT));
}

#[test]
fn a_line_marks_the_active_one_of_two_windows() {
    const LINE: u32 = 0x401112;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let settings = format!("[colors]\nhandle = '#{LINE:06x}'");
    std::fs::write(&path, &settings).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path.clone());
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.settle();
    assert!(!rig.pixels().contains(&LINE), "one window needs no mark");

    rig.three_finger_swipe_up();
    rig.until("the split", |_| {
        red.size().0 == 299 && green.size().0 == 299
    });
    rig.settle();
    let marked = |rig: &mut Rig| {
        let (first, second) = (rig.row_at(0), rig.row_at(1));
        assert_eq!(first, second);
        assert!(!rig.row_at(2).contains(&LINE));
        let place = |x: &usize| first[*x] == LINE;
        (0..first.len()).filter(place).collect::<Vec<_>>()
    };
    assert!(green.focused());
    assert_eq!(marked(&mut rig), Vec::from_iter(301..600));
    rig.down(0, 100.0, 50.0);
    rig.up(0);
    rig.until("focus to move", |_| red.focused());
    rig.settle();
    assert_eq!(marked(&mut rig), Vec::from_iter(0..299));

    // A dialog in front has the keyboard instead.
    let dialog = open_dialog(&mut rig, BLUE, Dialog::Fixed);
    rig.settle();
    assert_eq!(marked(&mut rig), Vec::<usize>::new());
    drop(dialog);
    rig.until("the mark to come back", |rig| rig.row_at(0)[100] == LINE);

    std::fs::write(&path, format!("active-line-width = 0\n{settings}")).unwrap();
    rig.until("no line", |rig| !rig.row_at(0).contains(&LINE));
}

#[test]
fn a_portrait_screen_is_split_vertically() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.three_finger_swipe_up();
    rig.until("the split", |_| red.size() == (299, HEIGHT));
    let sizes = || (red.size(), green.size());
    rig.app.tablet_turned("left-up");
    rig.until("one above the other", |_| {
        sizes() == ((HEIGHT, 299), (HEIGHT, 299))
    });
    rig.settle();
    // From the top down, a little left of the middle. The line between them is above the one
    // that marks the active window.
    let column = rig.row_at(HEIGHT / 2 + 60);
    assert!(column[..299].iter().all(|color| *color == RED));
    assert!(column[303..].iter().all(|color| *color == GREEN));
    let (line, mark) = (column[300], column[301]);
    assert!(![RED, GREEN, mark].contains(&line) && ![RED, GREEN].contains(&mark));
    // The handle lies on its side.
    assert_eq!(rig.color_at(298, 200 - 30), mark);

    // It is dragged down, from slightly off its centre.
    rig.down(0, 170.0, 305.0);
    for step in 1..=10 {
        rig.motion(0, 170.0, 305.0 + 10.0 * f64::from(step));
    }
    rig.up(0);
    rig.until("the new sizes", |_| {
        sizes() == ((HEIGHT, 399), (HEIGHT, 199))
    });
    assert_eq!(red.events(), Vec::<String>::new(), "it saw the drag");
    rig.settle();
    rig.down(0, 100.0, 50.0);
    rig.up(0);
    rig.until("the tap", |_| red.events() == ["down 0 100 50", "up 0"]);
    assert!(red.focused());
    let before = green.events().len();
    rig.down(0, 100.0, 451.0);
    rig.up(0);
    rig.until("the other tap", |_| {
        green.events()[before..] == ["down 0 100 50", "up 0"]
    });
    assert!(green.focused());

    // An on-screen keyboard leaves a part that is wide, but the screen is not.
    rig.app.usable.size.h = 300;
    rig.app.resize_windows();
    assert!(rig.app.strip.is_stacked());

    rig.app.tablet_turned("normal");
    rig.until("side by side again", |_| {
        sizes() == ((399, HEIGHT), (199, HEIGHT))
    });
}

#[test]
fn the_vertical_split_can_be_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "").unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path.clone());
    let red = rig.open(RED);
    let _green = rig.open(GREEN);
    rig.three_finger_swipe_up();
    rig.app.tablet_turned("left-up");
    rig.until("one above the other", |_| red.size() == (HEIGHT, 299));
    std::fs::write(&path, "vertical-split-in-portrait = false").unwrap();
    rig.until("side by side", |_| red.size() == (199, WIDTH));
}

#[test]
fn stacked_windows_slide_apart_without_a_hole() {
    let mut rig = Rig::new(1);
    rig.animate("[animations.split]\nduration = 400");
    let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.app.tablet_turned("left-up");
    rig.until("the turned screen", |_| green.size() == (HEIGHT, WIDTH));
    rig.settle();
    for wanted in [299, WIDTH] {
        rig.command(Command::Split);
        let mut places = Vec::new();
        rig.until("the new places", |rig| {
            let column = rig.row_at(9);
            let hole = column.iter().filter(|c| mix(**c)[2] > 25).count();
            // One line between them and one that marks the active window.
            assert!(hole <= 4, "{hole} pixels of wallpaper");
            places.push(column.iter().filter(|c| **c == RED).count());
            let sizes = (red.size().1, green.size().1) == (wanted, wanted);
            sizes && !rig.app.is_moving()
        });
        let between = |red: &usize| (50..250).contains(red);
        assert!(places.iter().filter(|p| between(p)).count() > 3);
        assert_eq!(*places.last().unwrap(), if wanted == 299 { 299 } else { 0 });
    }
}

#[test]
fn separator_drag_ends_when_more_fingers_land() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let _green = rig.open(GREEN);
    rig.three_finger_swipe_up();
    rig.until("the split", |_| red.size().0 == 299);
    rig.settle();
    rig.down(0, 300.0, 200.0);
    assert!(rig.app.separator_drag.is_some());
    rig.down(1, 100.0, 200.0);
    rig.down(2, 500.0, 200.0);
    assert!(rig.app.separator_drag.is_none());
    for i in 0..3 {
        rig.up(i);
    }
    rig.settle();
    assert_eq!(red.size().0, 299);
}

#[test]
fn panels_can_list_and_switch_windows() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let taskbar = Client::start_as(&rig.app, 0, Kind::Taskbar);
    let window = |color: u32, active| (format!("{color:06x}"), active);
    rig.until("the open window", |_| {
        taskbar.windows() == [window(RED, true)]
    });
    let mut green = rig.open(GREEN);
    rig.until("the new window", |_| {
        taskbar.windows() == [window(RED, false), window(GREEN, true)]
    });
    taskbar.log.lock().unwrap().switch_to = Some(format!("{RED:06x}"));
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.until("focus", |_| {
        red.focused() && taskbar.windows() == [window(RED, true), window(GREEN, false)]
    });
    green.kill();
    rig.until("the window to go", |_| {
        taskbar.windows() == [window(RED, true)]
    });
}

/// Have an app ask for a token to bring a window to the front, because of the last touch that
/// it got.
fn ask_for_token(rig: &mut Rig, client: &Client) -> String {
    let before = client.events().len();
    client.run(|state, qh| {
        let activation = state.activation.as_ref().unwrap();
        let request = activation.get_activation_token(qh, ());
        request.set_serial(state.touch_serial, state.seat.as_ref().unwrap());
        request.set_surface(state.surface.as_ref().unwrap());
        request.commit();
    });
    let mut token = None;
    rig.until("a token", |_| {
        let events = client.events();
        let mut new = events[before..].iter();
        token = new.find_map(|event| event.strip_prefix("token ").map(str::to_owned));
        token.is_some()
    });
    token.unwrap()
}

/// Have an app bring its window to the front with a token.
fn come_to_the_front(rig: &mut Rig, client: &Client, token: String) {
    client.run(|state, _| {
        let activation = state.activation.as_ref().unwrap();
        activation.activate(token, state.surface.as_ref().unwrap());
    });
    rig.settle();
}

fn tap_at(rig: &mut Rig, client: &Client, x: f64, y: f64) {
    let before = client.events().len();
    rig.down(0, x, y);
    rig.up(0);
    rig.until("the tap", |_| {
        client.events()[before..].contains(&"up 0".into())
    });
}

#[test]
fn a_window_cannot_come_back_with_a_touch_from_before_it_was_left() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    tap_at(&mut rig, &green, 300.0, 200.0);
    rig.command(Command::FocusLeft);
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.until("focus", |_| red.focused());
    // Like the console of Proxmox in Firefox, it does not give up.
    for _ in 0..2 {
        let token = ask_for_token(&mut rig, &green);
        come_to_the_front(&mut rig, &green, token);
        assert_eq!(rig.colors(), [RED]);
        assert!(red.focused());
    }

    // Nor does it close the overview, where no window has the keyboard.
    rig.command(Command::FocusRight);
    rig.until("the green window", |rig| rig.colors() == [GREEN]);
    tap_at(&mut rig, &green, 300.0, 200.0);
    open_overview(&mut rig);
    let token = ask_for_token(&mut rig, &green);
    come_to_the_front(&mut rig, &green, token);
    assert!(rig.app.overview.is_open());
}

#[test]
fn a_touch_can_bring_another_window_to_the_front() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let blue = rig.open(BLUE);

    // A panel, which does not take the keyboard.
    let panel = Client::start_as(&rig.app, 0x00ff_ffff, Kind::Panel);
    rig.until("the panel", |_| blue.size() == (WIDTH, HEIGHT - 40));
    tap_at(&mut rig, &panel, 300.0, 20.0);
    let token = ask_for_token(&mut rig, &panel);
    come_to_the_front(&mut rig, &red, token);
    assert_eq!(rig.colors(), [RED]);

    // The touch that gives a window the keyboard counts as well.
    rig.three_finger_swipe_up();
    rig.until("the split", |_| red.size().0 == 299);
    rig.settle();
    let (other, x) = if red.focused() {
        (&green, 500.0)
    } else {
        (&red, 100.0)
    };
    tap_at(&mut rig, other, x, 200.0);
    rig.until("focus to move", |_| other.focused());
    let token = ask_for_token(&mut rig, other);
    // The keyboard may go elsewhere before the token is used.
    rig.command(Command::FocusLeft);
    rig.settle();
    come_to_the_front(&mut rig, &blue, token);
    assert!(blue.focused());
}

/// Run the real tapboard, 200 pixels high.
fn start_tapboard(rig: &mut Rig) -> tapboard::config::Config {
    start_tapboard_watching(rig, None)
}

fn start_tapboard_watching(
    rig: &mut Rig,
    watch: Option<tapboard::config::Watch>,
) -> tapboard::config::Config {
    let before = rig.app.usable.size.h;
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
    rig.until("tapboard", |rig| rig.app.usable.size.h == before - 200);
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

#[test]
fn tapboard_takes_new_colors_while_it_shows() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("config.toml");
    let mut rig = Rig::new(1);
    let watch = tapboard::config::Watch::new(&settings);
    start_tapboard_watching(&mut rig, Some(watch));
    // It is dark, so the light ones make no difference.
    let text = "[colors]\nbackground = '#201112'\n[light-colors]\nbackground = '#ffffff'";
    std::fs::write(dir.path().join("colors.toml"), text).unwrap();
    rig.until("the new color", |rig| rig.color_at(300, 398) == 0x201112);
}

#[test]
fn tapboard_types_into_the_focused_window() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.until("focus", |_| red.focused());
    let config = start_tapboard(&mut rig);
    let tap = |rig: &mut Rig, name| {
        let (x, y) = key(&config, name);
        rig.down(0, x, y);
        rig.up(0);
    };
    for name in ["shift", "a", "1", "space"] {
        tap(&mut rig, name);
    }
    let codes = || red.log.lock().unwrap().keys.clone();
    let typed = ["1 +30", "0 -30", "0 +2", "0 -2", "0 +57", "0 -57"];
    rig.until("the typing", |_| codes().len() == typed.len());
    // The modifiers are noted as they were when the key arrived.
    let got = codes();
    assert_eq!(got[0], typed[0]);
    assert_eq!(got[2..], typed[2..]);

    // Four keys at once are typing, not a gesture.
    for (finger, name) in ["a", "f", "j", "l"].into_iter().enumerate() {
        let (x, y) = key(&config, name);
        rig.down(finger as u32, x, y);
    }
    for finger in 0..4 {
        rig.up(finger);
    }
    rig.until("all four", |_| codes().len() == typed.len() + 8);
    assert_eq!(red.events(), Vec::<String>::new());
    assert!(red.focused());

    // The hide key closes it.
    tap(&mut rig, "hide");
    rig.until("the space back", |rig| rig.app.usable.size.h == HEIGHT);
}

#[test]
fn holding_a_key_of_tapboard_offers_other_characters() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.until("focus", |_| red.focused());
    let config = start_tapboard(&mut rig);
    assert_eq!(config.layouts[0].letters.find("q").unwrap().more, ['%']);
    let [blue, green, red_part, _] = config.colors.active;
    let lit = u32::from_be_bytes([0, red_part, green, blue]);
    let (x, y) = key(&config, "q");
    // The rows are 38 pixels high, and the character itself is in the middle.
    let on_menu = |rig: &mut Rig| rig.color_at(x as i32 - 10, y as i32 - 38 - 10) == lit;
    rig.settle();
    assert!(!on_menu(&mut rig));
    rig.down(0, x, y);
    rig.until("the menu", on_menu);
    assert_eq!(keys(&red), Vec::<String>::new());
    rig.up(0);
    rig.until("the character", |_| keys(&red) == ["1 +6", "1 -6"]);
    rig.until("the menu to go", |rig| !on_menu(rig));

    // Sliding down is the way out.
    red.log.lock().unwrap().keys.clear();
    rig.down(0, x, y);
    rig.until("the menu", on_menu);
    rig.motion(0, x, y + 80.0);
    rig.until("nothing to be chosen", |rig| !on_menu(rig));
    rig.up(0);
    rig.down(0, x, y);
    rig.up(0);
    rig.until("the letter", |_| keys(&red) == ["0 +16", "0 -16"]);
}

#[test]
fn sliding_on_space_of_tapboard_moves_the_cursor() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.until("focus", |_| red.focused());
    let config = start_tapboard(&mut rig);
    let (x, y) = key(&config, "space");
    rig.down(0, x, y);
    rig.motion(0, x - 20.0, y);
    // Beyond the key as well.
    rig.motion(0, x - 20.0 - 12.0 * 9.0, y - 30.0);
    rig.up(0);
    let left = ["0 +105", "0 -105"];
    rig.until("the arrows", |_| keys(&red).len() == 20);
    assert_eq!(keys(&red), left.repeat(10));
    rig.down(0, x, y);
    rig.up(0);
    rig.until("a space", |_| keys(&red)[20..] == ["0 +57", "0 -57"]);
}

#[test]
fn caps_lock_of_the_physical_keyboard_is_not_for_tapboard() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.until("focus", |_| red.focused());
    let config = start_tapboard(&mut rig);
    let tap = |rig: &mut Rig, name| {
        let (x, y) = key(&config, name);
        rig.down(0, x, y);
        rig.up(0);
    };
    let physical = |rig: &mut Rig, code| {
        for state in [KeyState::Pressed, KeyState::Released] {
            rig.app.key(Keycode::new(code), state, 0);
        }
    };
    let modifiers = |client: &Client| client.log.lock().unwrap().modifiers;
    const CAPS_LOCK: u32 = 2;
    physical(&mut rig, 66);
    rig.until("Caps Lock", |_| modifiers(&red) == CAPS_LOCK);
    tap(&mut rig, "a");
    rig.until("the typing", |_| keys(&red).ends_with(&["0 -30".into()]));
    assert!(keys(&red).ends_with(&["0 +30".into(), "0 -30".into()]));

    // Going to another window and back brings it along.
    let green = Client::start(&rig.app, GREEN);
    rig.until("focus", |_| green.focused());
    drop(green);
    rig.until("focus", |_| red.focused() && modifiers(&red) == CAPS_LOCK);
    red.log.lock().unwrap().keys.clear();
    tap(&mut rig, "a");
    rig.until("the typing", |_| keys(&red) == ["0 +30", "0 -30"]);

    // It still works on the keyboard that it is on.
    red.log.lock().unwrap().keys.clear();
    physical(&mut rig, 38);
    rig.until("the physical key", |_| keys(&red) == ["2 +30", "2 -30"]);
}

#[test]
fn caps_lock_does_not_outlast_the_keyboard() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.until("focus", |_| red.focused());
    rig.app.keyboard_added("cover".into());
    rig.app.check_keyboards();
    let modifiers = |client: &Client| client.log.lock().unwrap().modifiers;
    let physical = |rig: &mut Rig, code| {
        for state in [KeyState::Pressed, KeyState::Released] {
            rig.app.key(Keycode::new(code), state, 0);
        }
    };
    physical(&mut rig, 66);
    rig.until("Caps Lock", |_| modifiers(&red) == 2);
    rig.app.keyboard_removed("cover");
    rig.until("Caps Lock to go", |_| modifiers(&red) == 0);
    assert_eq!(rig.app.keyboard.led_state().caps, Some(false));

    // It works as before when the keyboard is back.
    rig.app.keyboard_added("cover".into());
    physical(&mut rig, 38);
    rig.until("a", |_| keys(&red).ends_with(&["0 -30".into()]));
    physical(&mut rig, 66);
    rig.until("Caps Lock", |_| modifiers(&red) == 2);
    assert_eq!(rig.app.keyboard.led_state().caps, Some(true));
}

#[test]
fn shift_goes_away_with_tapboard() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.until("focus", |_| red.focused());
    let config = start_tapboard(&mut rig);
    let modifiers = |client: &Client| client.log.lock().unwrap().modifiers;
    for name in ["shift", "hide"] {
        let (x, y) = key(&config, name);
        rig.down(0, x, y);
        rig.up(0);
        if name == "shift" {
            rig.until("Shift", |_| modifiers(&red) == 1);
        }
    }
    rig.until("the space back", |rig| rig.app.usable.size.h == HEIGHT);
    rig.until("Shift to go", |_| modifiers(&red) == 0);
}

#[test]
fn split_tapboard_leaves_the_window_between_its_halves() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.until("focus", |_| red.focused());
    let config = start_tapboard(&mut rig);
    let whole = rig.color_at(300, 398);
    let (x, y) = key(&config, "split");
    rig.down(0, x, y);
    rig.up(0);
    rig.until("the window between the halves", |rig| {
        rig.app.usable.size.h == HEIGHT && rig.color_at(300, 398) == RED
    });
    assert_eq!(
        (rig.color_at(200, 398), rig.color_at(400, 398)),
        (whole, whole)
    );

    // Touches there are for the window.
    assert_eq!(red.events(), Vec::<String>::new());
    rig.down(0, 300.0, 350.0);
    rig.up(0);
    rig.until("the touch", |_| !red.events().is_empty());

    // The key is elsewhere now.
    let size = tapboard::layout::Size {
        width: f64::from(WIDTH),
        height: 200.0,
        strip: 0.0,
        side_margin: f64::from(config.side_margin),
        half: f64::from(config.split_width),
    };
    let split = config.layouts[0].split_letters.find("split").unwrap();
    let (x, y) = split.area(size).center();
    rig.down(0, x, y + f64::from(HEIGHT) - 200.0);
    rig.up(0);
    rig.until("the whole keyboard", |rig| {
        rig.app.usable.size.h == HEIGHT - 200 && rig.color_at(300, 398) == whole
    });
}

#[test]
fn tapboard_keys_work_as_shortcuts() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.until("focus", |_| green.focused());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let made = dir.path().join("made");
    std::fs::write(&path, format!("terminal = 'touch {}'", made.display())).unwrap();
    rig.app.watch_config(path);
    let config = start_tapboard(&mut rig);
    let tap = |rig: &mut Rig, name| {
        let (x, y) = key(&config, name);
        rig.down(0, x, y);
        rig.up(0);
    };
    for name in ["super", "enter"] {
        tap(&mut rig, name);
    }
    rig.until("the terminal", |_| made.exists());
    for name in ["super", "left"] {
        tap(&mut rig, name);
    }
    rig.until("the other window", |_| red.focused());
    // Without Super, the same key is for the app.
    tap(&mut rig, "enter");
    let codes = |client: &Client| client.log.lock().unwrap().keys.clone();
    rig.until("the typing", |_| codes(&red).len() == 2);
    assert_eq!(codes(&red), ["0 +28", "0 -28"]);
    assert_eq!(codes(&green), Vec::<String>::new());
}

impl Rig {
    /// An app and a terminal, which has a file that says so.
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
}

#[test]
fn gestures_send_shortcuts_that_suit_the_app() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let gesture = |movement: &str, keys: &str| {
        format!("[[gesture]]\nfingers = 2\n{movement}\nregion = 'r'\nshortcut = '{keys}'\n")
    };
    let settings = [
        "[[region]]\nname = 'r'\nx = 40\ny = 20\nwidth = 60\nheight = 60\n".to_string(),
        gesture("tap = true", "Paste"),
        gesture("swipe = 'up'", "Undo"),
        gesture("swipe = 'down'", "F5"),
    ];
    let path = dir.path().join("config.toml");
    std::fs::write(&path, settings.concat()).unwrap();
    rig.app.watch_config(path);
    let (app, terminal) = rig.open_app_and_terminal(dir.path());
    let typed = |client: &Client| std::mem::take(&mut client.log.lock().unwrap().keys);
    let send = |rig: &mut Rig, client: &Client, dy: f64| {
        for finger in 0..2 {
            rig.down(finger, 350.0 + 40.0 * f64::from(finger), 200.0);
        }
        for step in 1..=10 {
            for finger in 0..2 {
                let y = 200.0 + dy * f64::from(step) / 10.0;
                rig.motion(finger, 350.0 + 40.0 * f64::from(finger), y);
            }
        }
        for finger in 0..2 {
            rig.up(finger);
        }
        rig.settle();
        typed(client)
    };
    let paste_in_terminal = ["0 +29", "4 +42", "5 +47", "5 -47", "5 -42", "4 -29"];
    assert_eq!(send(&mut rig, &terminal, 0.0), paste_in_terminal);
    // Ctrl+Z would stop what runs there.
    assert_eq!(send(&mut rig, &terminal, -100.0), Vec::<String>::new());
    let reload = ["0 +63", "0 -63"];
    assert_eq!(send(&mut rig, &terminal, 100.0), reload);

    rig.command(Command::FocusLeft);
    rig.until("the app", |_| app.focused());
    rig.settle();
    let paste = ["0 +29", "4 +47", "4 -47", "4 -29"];
    assert_eq!(send(&mut rig, &app, 0.0), paste);
    let undo = ["0 +29", "4 +44", "4 -44", "4 -29"];
    assert_eq!(send(&mut rig, &app, -100.0), undo);
    assert_eq!(send(&mut rig, &app, 100.0), reload);
    // No finger got through.
    assert_eq!(app.events(), Vec::<String>::new());
    assert_eq!(terminal.events(), Vec::<String>::new());

    // The keys can be one of tapwm's own.
    rig.command(Command::Shortcut("Super+Right".into()));
    rig.until("the terminal", |_| terminal.focused());

    let _shield = lock(&mut rig);
    typed(&terminal);
    rig.command(Command::Shortcut("Paste".into()));
    rig.settle();
    assert_eq!(typed(&terminal), Vec::<String>::new());
}

/// The box around everything that has another color than the window: left, top, right, bottom.
fn box_of_others(rig: &mut Rig, color: u32) -> Option<(i32, i32, i32, i32)> {
    let pixels = rig.pixels().into_iter().enumerate();
    let others = pixels.filter(|(_, pixel)| *pixel != color);
    others
        .map(|(at, _)| (at as i32 % WIDTH, at as i32 / WIDTH))
        .map(|(x, y)| (x, y, x, y))
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
}

#[test]
fn a_label_at_the_fingers_says_which_shortcut_was_sent() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let gesture = |movement: &str, keys: &str| {
        format!("[[gesture]]\nfingers = 2\n{movement}\nregion = 'r'\nshortcut = '{keys}'\n")
    };
    let settings = [
        "[[region]]\nname = 'r'\nx = 40\ny = 0\nwidth = 60\nheight = 100\n".to_string(),
        gesture("tap = true", "Copy"),
        gesture("swipe = 'down'", "Undo"),
        "[[gesture]]\nfingers = 3\nswipe = 'up'\nshortcut = 'F5'\n".to_string(),
    ];
    let path = dir.path().join("config.toml");
    std::fs::write(&path, settings.concat()).unwrap();
    rig.app.watch_config(path);
    let (_app, terminal) = rig.open_app_and_terminal(dir.path());
    rig.settle();
    let tap = |rig: &mut Rig, x: f64, y: f64| {
        for finger in 0..2 {
            rig.down(finger, x - 20.0 + 40.0 * f64::from(finger), y);
        }
        for finger in 0..2 {
            rig.up(finger);
        }
    };
    let shown = |rig: &mut Rig| {
        rig.until("the label", |rig| box_of_others(rig, GREEN).is_some());
        box_of_others(rig, GREEN).unwrap()
    };

    tap(&mut rig, 400.0, 250.0);
    let (left, top, right, bottom) = shown(&mut rig);
    assert!(((left + right) / 2 - 400).abs() <= 2, "{left} to {right}");
    assert!(top > 100 && bottom < 220, "{top} to {bottom}");
    let lit = (0xe5e5e5, bottom - 3);
    assert_eq!(rig.color_at(400, lit.1), lit.0);
    // Nothing is drawn while it stays, and then it goes away by itself.
    assert!(!rig.app.is_moving());
    rig.until("the label to go", |rig| rig.all(GREEN));

    // It stays on the screen.
    tap(&mut rig, f64::from(WIDTH) - 25.0, 10.0);
    let (_, top, right, _) = shown(&mut rig);
    assert!(top >= 12 && right < WIDTH - 12, "{top}, {right}");

    // It is there where a swipe ends, in another color if nothing was sent. The one before it
    // goes at once.
    for finger in 0..2 {
        rig.down(finger, 380.0 + 40.0 * f64::from(finger), 150.0);
    }
    for step in 1..=10 {
        for finger in 0..2 {
            let y = 150.0 + 15.0 * f64::from(step);
            rig.motion(finger, 380.0 + 40.0 * f64::from(finger), y);
        }
    }
    terminal.log.lock().unwrap().keys.clear();
    for finger in 0..2 {
        rig.up(finger);
    }
    rig.step();
    let (_, top, _, bottom) = shown(&mut rig);
    assert!(top > 150 && bottom < 270, "{top} to {bottom}");
    assert_eq!(rig.color_at(400, bottom - 3), 0x4c4c4c);
    assert_eq!(terminal.log.lock().unwrap().keys, Vec::<String>::new());

    // The lock screen does not show it.
    let locker = lock(&mut rig);
    assert!(rig.all(BLUE));
    unlock(&locker);
    rig.until("the window", |rig| rig.all(GREEN));

    // On a touchpad, there are no fingers to show it at.
    rig.app.touchpad_begin(3, true, rig.time);
    for _ in 0..10 {
        rig.app.touchpad_motion((0.0, -30.0).into(), rig.time);
    }
    rig.app.touchpad_end(false, rig.time);
    rig.until("the keys", |_| terminal.log.lock().unwrap().keys.len() == 2);
    rig.settle();
    assert!(rig.all(GREEN));
}

#[test]
fn a_label_says_if_no_app_gets_the_keys() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    rig.settle();
    let mut send = |keys: &str| {
        rig.settle();
        rig.app.send_shortcut(keys)
    };
    let sent = |keys: &str| Outcome::Sent(keys.parse().unwrap());
    assert_eq!(send("Copy"), sent("Ctrl+C"));
    assert_eq!(send("F5"), sent("F5"));
    assert_eq!(send("Ctrl+ß"), Outcome::NoKey);
    // This one opens the overview, where nothing gets keys, but it still works there.
    assert_eq!(send("Super+Tab"), sent("Super+Tab"));
    assert_eq!(send("F5"), Outcome::NoApp);
    assert_eq!(send("Copy"), Outcome::NoApp);
    assert_eq!(send("Super+Tab"), sent("Super+Tab"));
}

#[test]
fn nothing_shows_through_while_tapboard_comes_and_goes() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    // Its first commit reserves space without drawing anything.
    let _keyboard = Client::start_as(&rig.app, GREEN, Kind::SlowPanel);
    let check = |rig: &mut Rig| {
        for y in [20, 60, 250, 390] {
            assert_ne!(rig.color_at(300, y), BACKGROUND, "hole at {y}");
        }
    };
    rig.until("the panel", |rig| {
        check(rig);
        rig.color_at(300, 20) == GREEN
    });
    rig.settle();

    let config = start_tapboard(&mut rig);
    rig.settle();
    let (x, y) = key(&config, "hide");
    rig.down(0, x, y);
    rig.up(0);
    rig.until("the window behind it", |rig| {
        check(rig);
        rig.color_at(300, 390) == RED
    });
}

#[test]
fn typing_leaves_the_launcher_open() {
    let mut rig = Rig::new(1);
    let config = start_tapboard(&mut rig);
    let launcher = Client::start_as(&rig.app, BLUE, Kind::Launcher);
    rig.until("the launcher", |_| launcher.focused());
    let (x, y) = key(&config, "q");
    rig.down(0, x, y);
    rig.up(0);
    rig.until("the typing", |_| {
        launcher.log.lock().unwrap().keys.len() == 2
    });
    assert!(launcher.focused());
    assert_eq!(launcher.events(), Vec::<String>::new());
}

#[test]
fn on_screen_keyboard_runs_while_the_physical_one_is_away() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let pid_file = dir.path().join("pid");
    let command = format!("echo $$ > {}; sleep 100; true", pid_file.display());
    let text = format!("on-screen-keyboard = '{command}'\non-screen-keyboard-auto = true");
    std::fs::write(&path, text).unwrap();
    let running = || {
        let pid = std::fs::read_to_string(&pid_file).unwrap_or_default();
        !pid.trim().is_empty() && Path::new("/proc").join(pid.trim()).exists()
    };

    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.keyboard_added("cover".into());
    rig.app.check_keyboards();
    rig.settle();
    assert!(!pid_file.exists());

    // Reconnecting straight away changes nothing.
    rig.app.keyboard_removed("cover");
    rig.app.keyboard_added("cover".into());
    std::thread::sleep(Duration::from_millis(600));
    rig.settle();
    assert!(!pid_file.exists());

    rig.app.keyboard_removed("cover");
    rig.until("the on-screen keyboard", |_| running());
    rig.app.keyboard_added("cover".into());
    rig.until("it to stop", |_| !running());
    rig.app.keyboard_folded(true);
    rig.until("the on-screen keyboard when folded", |_| running());
    rig.app.toggle_on_screen_keyboard();
    rig.until("it to stop", |_| !running());
}

/// Longer than the on-screen keyboard takes to follow a text field.
fn wait(rig: &mut Rig) {
    std::thread::sleep(Duration::from_millis(600));
    rig.settle();
}

fn tap(rig: &mut Rig) {
    rig.down(0, 300.0, 100.0);
    rig.up(0);
}

/// Say that there is a text field to type in, or none any more.
fn turn(client: &Client, on: bool) {
    client.run(move |state, _| {
        let text = state.shell.text.as_ref().unwrap();
        if on {
            text.enable();
        } else {
            text.disable();
        }
        text.commit();
    });
}

#[test]
fn on_screen_keyboard_comes_with_text_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, own_tapboard()).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path.clone());
    rig.app.keyboard_added("cover".into());
    rig.app.check_keyboards();

    // This has a text field from the start, but there is a keyboard.
    let writer = Client::start_as(&rig.app, RED, Kind::Writer);
    rig.until("focus", |_| writer.focused());
    tap(&mut rig);
    wait(&mut rig);
    assert!(!rig.app.is_on_screen_keyboard_wanted());

    // Taking the keyboard off while there is a text field is not tapping that.
    rig.app.keyboard_removed("cover");
    wait(&mut rig);
    assert!(rig.all(RED));
    tap(&mut rig);
    rig.until("the keyboard", shows_tapboard);
    // Folding it as well changes nothing.
    rig.app.keyboard_folded(true);
    wait(&mut rig);
    assert!(shows_tapboard(&mut rig));
    turn(&writer, false);
    rig.until("it to go", |rig| rig.all(RED));

    // The app chose the field by itself.
    turn(&writer, true);
    wait(&mut rig);
    assert!(rig.all(RED));
    // Dragging over it is not tapping it.
    rig.down(0, 300.0, 100.0);
    rig.motion(0, 300.0, 200.0);
    rig.up(0);
    wait(&mut rig);
    assert!(rig.all(RED));
    // Some apps say nothing new when the field is tapped that is in use already.
    tap(&mut rig);
    rig.until("the keyboard after a tap", shows_tapboard);

    // Another window has no text field, and the gesture works without one.
    let green = rig.open(GREEN);
    rig.until("the keyboard to go", |rig| {
        green.focused() && rig.all(GREEN)
    });
    tap(&mut rig);
    wait(&mut rig);
    assert!(rig.all(GREEN));
    rig.app.toggle_on_screen_keyboard();
    rig.until("the keyboard by hand", shows_tapboard);
    tap(&mut rig);
    wait(&mut rig);
    assert!(shows_tapboard(&mut rig));
    rig.app.toggle_on_screen_keyboard();
    rig.until("it to go by hand", |rig| rig.all(GREEN));

    // A new setting counts at once.
    let set = |value: &str| {
        let text = format!("{}\non-screen-keyboard-auto = {value}", own_tapboard());
        std::fs::write(&path, text).unwrap();
    };
    set("'auto'");
    rig.until("the keyboard for good", shows_tapboard);
    set("'never'");
    rig.until("it to go for good", |rig| rig.all(GREEN));
}

#[test]
fn on_screen_keyboard_can_follow_the_focus() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let text = format!("{}\non-screen-keyboard-auto = 'focus'", own_tapboard());
    std::fs::write(&path, text).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.keyboard_folded(true);
    rig.app.check_keyboards();

    // Nobody touched the screen.
    let writer = Client::start_as(&rig.app, RED, Kind::Writer);
    rig.until("the keyboard", shows_tapboard);
    turn(&writer, false);
    rig.until("it to go", |rig| rig.all(RED));
    turn(&writer, true);
    rig.until("the keyboard again", shows_tapboard);

    // Once it is closed by hand, the app has to be tapped or choose another field.
    rig.app.toggle_on_screen_keyboard();
    rig.until("it to go by hand", |rig| rig.all(RED));
    turn(&writer, true);
    wait(&mut rig);
    assert!(rig.all(RED));
    tap(&mut rig);
    rig.until("the keyboard after a tap", shows_tapboard);
}

#[test]
fn apps_can_say_that_a_text_field_was_tapped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, own_tapboard()).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.keyboard_folded(true);
    rig.app.check_keyboards();
    let ask = |client: &Client| {
        client.run(|state, _| state.shell.text.as_ref().unwrap().show_input_panel());
    };

    let writer = Client::start_as(&rig.app, RED, Kind::AskingWriter);
    rig.until("focus", |_| writer.focused());
    ask(&writer);
    wait(&mut rig);
    assert!(rig.all(RED), "nobody touched it");
    tap(&mut rig);
    turn(&writer, false);
    turn(&writer, true);
    wait(&mut rig);
    assert!(rig.all(RED), "something else was tapped");
    tap(&mut rig);
    ask(&writer);
    rig.until("the keyboard", shows_tapboard);
    turn(&writer, false);
    rig.until("it to go", |rig| rig.all(RED));
}

#[test]
fn cover_that_reconnects_after_sleep_may_be_folded_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let (gone, back) = (dir.path().join("gone"), dir.path().join("back"));
    let text = format!(
        "lock-on-sleep = false
        on-screen-keyboard-auto = false
        keyboard-detached = 'touch {}'
        keyboard-attached = 'touch {}'",
        gone.display(),
        back.display()
    );
    std::fs::write(&path, text).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.keyboard_added("cover".into());
    rig.app.check_keyboards();
    rig.until("the first command", |_| back.exists());
    std::fs::remove_file(&back).unwrap();
    let wake_up = |rig: &mut Rig| {
        // Closing the cover counts as folding it, and it says no more after waking.
        rig.app.keyboard_folded(true);
        rig.app.lid_moved(true);
        std::thread::sleep(Duration::from_millis(600));
        rig.settle();
        rig.app.lid_moved(false);
        rig.app.cover_removed();
        rig.app.keyboard_removed("cover");
        rig.app.keyboard_added("cover".into());
        std::thread::sleep(Duration::from_millis(600));
        rig.settle();
    };
    // Nothing happens until someone does something, and then not if it is on the cover.
    wake_up(&mut rig);
    rig.app.keyboard_used("cover");
    rig.app.check_keyboards();
    rig.down(0, 300.0, 200.0);
    rig.up(0);
    rig.settle();
    assert!(!gone.exists() && !back.exists());
    for proof in ["letter", "touchpad", "unfolded"] {
        wake_up(&mut rig);
        assert!(!gone.exists(), "{proof}");
        rig.down(0, 300.0, 200.0);
        rig.up(0);
        rig.until("the detached command", |_| gone.exists());
        std::thread::sleep(Duration::from_millis(600));
        rig.settle();
        assert!(!back.exists(), "{proof}");
        match proof {
            "letter" => rig.app.keyboard_used("cover"),
            "touchpad" => rig.app.cover_in_use(),
            _ => rig.app.keyboard_folded(false),
        }
        rig.until(proof, |_| back.exists());
        std::fs::remove_file(&gone).unwrap();
        std::fs::remove_file(&back).unwrap();
    }
    // It says so by itself.
    wake_up(&mut rig);
    rig.app.keyboard_folded(true);
    rig.until("the folded cover", |_| gone.exists());
}

#[test]
fn keyboard_that_is_not_there_does_not_hide_a_detached_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let (gone, back) = (dir.path().join("gone"), dir.path().join("back"));
    let text = format!(
        "on-screen-keyboard-auto = false
        keyboard-detached = 'touch {}'
        keyboard-attached = 'touch {}'",
        gone.display(),
        back.display()
    );
    std::fs::write(&path, text).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.keyboard_added("built-in".into());
    rig.app.keyboard_added("cover".into());
    rig.app.check_keyboards();
    rig.app.keyboard_removed("cover");
    rig.until("the detached command", |_| gone.exists());
    // It turns out to be real after all.
    std::fs::remove_file(&back).ok();
    rig.app.keyboard_used("built-in");
    rig.until("the attached command", |_| back.exists());

    // Folding it back, and then taking it off, are both noticed.
    for change in ["fold", "remove"] {
        std::fs::remove_file(&gone).unwrap();
        match change {
            "fold" => rig.app.keyboard_folded(true),
            _ => rig.app.keyboard_removed("built-in"),
        }
        rig.until(change, |_| gone.exists());
    }
}

#[test]
fn launcher_may_leave_its_layer_and_come_back() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let launcher = Client::start_as(&rig.app, BLUE, Kind::Launcher);
    rig.until("the launcher", |rig| rig.color_at(300, 350) == BLUE);
    launcher.run(|state, _| {
        state.layer.take().unwrap().destroy();
        let surface = state.surface.as_ref().unwrap();
        surface.attach(None, 0, 0);
        surface.commit();
    });
    rig.until("the launcher to go", |rig| rig.all(RED));
    launcher.run(|state, qh| {
        let surface = state.surface.as_ref().unwrap();
        let shell = state.layer_shell.as_ref().unwrap();
        let layer = shell.get_layer_surface(surface, None, Layer::Top, "test".into(), qh, ());
        // No size, so it has to come out as large as the screen.
        layer.set_anchor(Anchor::all());
        surface.commit();
    });
    rig.until("the launcher to return", |rig| rig.all(BLUE));
    assert_eq!(launcher.events(), Vec::<String>::new());
}

#[test]
fn first_touch_only_turns_the_screen_on() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    shell.run(|state, qh| {
        let power = state.shell.power.as_ref().unwrap();
        let switch = power.get_output_power(&state.outputs[0], qh, ());
        switch.set_mode(zwlr_output_power_v1::Mode::Off);
    });
    rig.until("the screen to go off", |rig| {
        shell
            .events()
            .ends_with(&["screen On".into(), "screen Off".into()])
            && rig.all(BACKGROUND)
    });
    rig.down(0, 300.0, 200.0);
    rig.up(0);
    rig.until("the screen to go on", |rig| {
        shell.events().last().unwrap() == "screen On" && rig.all(RED)
    });
    rig.down(0, 100.0, 100.0);
    rig.up(0);
    rig.until("the second touch", |_| red.events().len() >= 2);
    assert_eq!(red.events(), ["down 0 100 100", "up 0"]);
}

#[test]
fn display_settings_can_change_scale_and_rotation() {
    use wl_output::Transform;
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    rig.until("the scale", |_| shell.events() == ["scale 1", "Normal"]);
    let configure = |scale: f64, transform: Transform| {
        shell.run(move |state, qh| {
            let settings = state.shell.settings.as_ref().unwrap();
            let configuration = settings.create_configuration(state.shell.serial, qh, ());
            let head = configuration.enable_head(state.shell.head.as_ref().unwrap(), qh, ());
            head.set_scale(scale);
            head.set_transform(transform);
            configuration.apply();
        });
    };
    configure(2.0, Transform::Normal);
    rig.until("the new scale", |rig| {
        // Drawing without a graphics chip blurs the edges of enlarged windows.
        red.size() == (WIDTH / 2, HEIGHT / 2)
            && rig.color_at(300, 200) == RED
            && shell.events().len() == 5
    });
    assert!(shell.events().contains(&"scale 2".into()));
    assert!(shell.events().contains(&"Succeeded".into()));
    for (scale, transform) in [(1.0, Transform::Flipped), (100.0, Transform::Normal)] {
        let before = shell.events().len();
        configure(scale, transform);
        rig.until("the refusal", |_| shell.events().len() > before);
        assert_eq!(shell.events().last().unwrap(), "Failed");
    }
    assert_eq!(red.size(), (WIDTH / 2, HEIGHT / 2));
    configure(2.0, Transform::_90);
    rig.until("the turned window", |rig| {
        red.size() == (HEIGHT / 2, WIDTH / 2)
            && rig.color_at(300, 200) == RED
            && shell.events().contains(&"_90".into())
    });
}

#[test]
fn screen_turns_with_the_tablet() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let panel = Client::start_as(&rig.app, GREEN, Kind::Panel);
    rig.until("the panel", |rig| rig.color_at(300, 0) == GREEN);

    // The left side is up now, so the panel goes there.
    rig.app.tablet_turned("left-up");
    rig.until("the turned screen", |rig| {
        rig.colors() == [GREEN, RED] && red.size() == (HEIGHT, WIDTH - 40)
    });
    assert_eq!(panel.size().0, HEIGHT);
    assert_eq!(rig.row().iter().filter(|c| **c == GREEN).count(), 40);
    // What is the top left corner now was the bottom left one.
    let corner = |rig: &Rig| rig.app.from_panel(|size| (0.0, f64::from(size.h)).into());
    assert_eq!(corner(&rig), (0.0, 0.0).into());

    rig.app.tablet_turned("undefined");
    rig.settle();
    assert_eq!(rig.colors(), [GREEN, RED]);
    rig.app.tablet_turned("right-up");
    rig.until("the other way round", |rig| rig.colors() == [RED, GREEN]);
    rig.app.tablet_turned("bottom-up");
    rig.until("upside down", |rig| {
        rig.color_at(300, HEIGHT - 1) == GREEN && rig.colors() == [RED]
    });
    assert_eq!(corner(&rig), (f64::from(WIDTH), 0.0).into());
    assert_eq!(red.size(), (WIDTH, HEIGHT - 40));
}

#[test]
fn screen_turns_only_without_a_keyboard_and_unless_it_is_locked() {
    let turned = |rig: &Rig| rig.app.output_size() == (HEIGHT, WIDTH).into();
    let mut rig = Rig::new(1);
    rig.app.config.on_screen_keyboard.clear();
    rig.app.keyboard_added("cover".into());
    rig.app.check_keyboards();
    rig.app.tablet_turned("left-up");
    assert!(!turned(&rig));
    rig.app.keyboard_removed("cover");
    rig.until("the keyboard to be gone", |rig| turned(rig));
    rig.app.keyboard_added("cover".into());
    rig.until("the keyboard to be back", |rig| !turned(rig));

    // Turned by hand, it stays that way.
    rig.command(Command::Rotate);
    assert!(turned(&rig));
    rig.app.keyboard_removed("cover");
    rig.settle();
    rig.app.tablet_turned("normal");
    assert!(turned(&rig));
    rig.command(Command::RotationLock);
    assert!(!turned(&rig));
    rig.command(Command::RotationLock);
    rig.app.tablet_turned("left-up");
    assert!(!turned(&rig));
}

#[test]
fn everything_fits_a_screen_that_turns_meanwhile() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    // In the middle of a swipe.
    rig.three_finger_drag(200.0);
    rig.app.tablet_turned("left-up");
    rig.until("the swipe to be over", |rig| rig.all(GREEN));
    rig.lift();
    assert_eq!(green.size(), (HEIGHT, WIDTH));

    // In the overview.
    rig.command(Command::Overview);
    rig.until("both small windows", |rig| {
        let pixels = rig.pixels();
        [RED, GREEN].iter().all(|c| pixels.contains(c))
    });
    rig.app.tablet_turned("normal");
    rig.command(Command::Overview);
    rig.until("the window to fill the screen", |rig| rig.all(GREEN));
    assert_eq!(
        (red.size(), green.size()),
        ((WIDTH, HEIGHT), (WIDTH, HEIGHT))
    );

    // On the lock screen.
    let locker = lock(&mut rig);
    rig.app.tablet_turned("right-up");
    rig.until("the lock screen to fit", |rig| {
        locker.size() == (HEIGHT, WIDTH) && rig.all(BLUE)
    });
}

#[test]
fn screenshots_show_what_is_on_the_screen() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    let take = |rig: &mut Rig| {
        let before = shell.events().len();
        shell.run(|state, qh| {
            let screenshots = state.shell.screenshots.as_ref().unwrap();
            screenshots.capture_output(0, &state.outputs[0], qh, ());
        });
        rig.until("the picture", |_| shell.events().len() > before);
        shell.events().last().unwrap().clone()
    };
    rig.settle();
    assert_eq!(take(&mut rig), "picture ff0000");
    let locker = lock(&mut rig);
    assert_eq!(take(&mut rig), "no picture");
    unlock(&locker);
    rig.until("the window", |rig| {
        !rig.app.lock.is_locked() && rig.all(RED)
    });
    assert_eq!(take(&mut rig), "picture ff0000");
}

/// Give a client another color.
fn repaint(client: &Client, color: u32) {
    client.run(move |state, qh| {
        state.color = color;
        state.draw(qh);
    });
}

/// What a client noted about pictures. It also hears about the display settings.
fn picture_events(client: &Client) -> Vec<String> {
    let kinds = ["asked", "changed", "picture", "record", "failed"];
    let about_pictures = |event: &String| kinds.iter().any(|kind| event.starts_with(kind));
    client.events().into_iter().filter(about_pictures).collect()
}

/// A program that records the screen into one buffer.
struct Recorder(Client);

impl Recorder {
    /// Bigger than any color.
    const UNTOUCHED: u32 = 0x7700_0000;

    fn start(rig: &mut Rig) -> Self {
        Self::start_on(rig, 0)
    }

    /// Record a screen, which has to be as large as the tablet's.
    fn start_on(rig: &mut Rig, screen: usize) -> Self {
        let client = Client::start_as(&rig.app, 0, Kind::Shell);
        client.run(move |state, qh| {
            let sources = state.shell.sources.as_ref().unwrap();
            let source = sources.create_source(&state.outputs[screen], qh, ());
            let recorder = state.shell.recorder.as_ref().unwrap();
            let session = recorder.create_session(&source, Recording::empty(), qh, ());
            state.shell.recording = Some(session);
        });
        rig.until("the size of the recording", |_| {
            !picture_events(&client).is_empty()
        });
        assert_eq!(
            picture_events(&client),
            [format!("recording {WIDTH}x{HEIGHT}")]
        );
        Self(client)
    }

    /// Ask for the next picture, in a buffer that is out of date in one place.
    fn ask(&self, (x, y, w, h): (i32, i32, i32, i32)) {
        self.0.log.lock().unwrap().events.clear();
        self.0.run(move |state, qh| {
            let (buffer, file) = state.shell.buffer.as_ref().unwrap();
            let pixels = Self::UNTOUCHED
                .to_le_bytes()
                .repeat((WIDTH * HEIGHT) as usize);
            std::os::unix::fs::FileExt::write_all_at(file, &pixels, 0).unwrap();
            let session = state.shell.recording.as_ref().unwrap();
            let frame = session.create_frame(qh, ());
            frame.attach_buffer(buffer);
            if w > 0 {
                frame.damage_buffer(x, y, w, h);
            }
            frame.capture();
            state.note("asked".into());
        });
    }

    /// What changed in the picture, once it is there.
    fn changed(&self, rig: &mut Rig) -> Vec<String> {
        let mut events = Vec::new();
        rig.until("the next picture", |_| {
            events = picture_events(&self.0);
            events.last().is_some_and(|last| last == "recorded")
        });
        events[1..events.len() - 1].to_vec()
    }

    fn pixels(&self, rig: &mut Rig) -> Vec<u32> {
        let pixels = Arc::new(Mutex::new(Vec::new()));
        let result = pixels.clone();
        self.0.run(move |state, _| {
            let (_, file) = state.shell.buffer.as_ref().unwrap();
            let mut bytes = vec![0; (WIDTH * HEIGHT * 4) as usize];
            std::os::unix::fs::FileExt::read_exact_at(file, &mut bytes, 0).unwrap();
            *result.lock().unwrap() = bytes
                .chunks_exact(4)
                .map(|p| u32::from_le_bytes(p.try_into().unwrap()))
                .map(|p| {
                    if p == Self::UNTOUCHED {
                        p
                    } else {
                        p & 0x00ff_ffff
                    }
                })
                .collect();
        });
        rig.until("the recorder", |_| !pixels.lock().unwrap().is_empty());
        let pixels = pixels.lock().unwrap().clone();
        pixels
    }
}

const ALL: (i32, i32, i32, i32) = (0, 0, WIDTH, HEIGHT);
const UP_TO_DATE: (i32, i32, i32, i32) = (0, 0, 0, 0);

#[test]
fn recordings_only_get_what_changed() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let panel = Client::start_as(&rig.app, GREEN, Kind::Panel);
    rig.until("the panel", |rig| rig.color_at(300, 20) == GREEN);
    rig.settle();

    // The first picture comes at once.
    let recorder = Recorder::start(&mut rig);
    recorder.ask(ALL);
    assert_eq!(recorder.changed(&mut rig), ["changed 0,0 600x400"]);
    assert_eq!(recorder.pixels(&mut rig), rig.pixels());

    // The next one waits for a change, not just for another frame.
    recorder.ask(UP_TO_DATE);
    rig.settle();
    rig.app.needs_redraw = true;
    rig.settle();
    assert_eq!(picture_events(&recorder.0), ["asked"]);
    repaint(&panel, BLUE);
    assert_eq!(recorder.changed(&mut rig), ["changed 0,0 600x40"]);
    let pixels = recorder.pixels(&mut rig);
    let (top, rest) = pixels.split_at((WIDTH * 40) as usize);
    assert!(top.iter().all(|color| *color == BLUE));
    assert!(rest.iter().all(|color| *color == Recorder::UNTOUCHED));

    // A program with several buffers says what the next one has missed.
    repaint(&panel, GREEN);
    rig.settle();
    recorder.ask((10, 100, 20, 30));
    assert_eq!(recorder.changed(&mut rig), ["changed 0,0 600x40"]);
    let pixels = recorder.pixels(&mut rig);
    let at = |x: i32, y: i32| pixels[(y * WIDTH + x) as usize];
    assert_eq!((at(0, 0), at(599, 39)), (GREEN, GREEN));
    assert_eq!((at(10, 100), at(29, 129)), (RED, RED));
    for (x, y) in [(9, 100), (10, 99), (30, 129), (29, 130)] {
        assert_eq!(at(x, y), Recorder::UNTOUCHED);
    }
}

#[test]
fn recordings_of_two_screens_are_kept_apart() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let monitor = backend::headless::connect(&mut rig.app, "A", (WIDTH, HEIGHT)).unwrap();
    rig.command(Command::NextMonitor);
    let green = Client::start(&rig.app, GREEN);
    let has_only = |pixels: Vec<u32>, color: u32| pixels.iter().all(|c| *c == color);
    rig.until("the window on the monitor", |rig| {
        has_only(rig.pixels_of(monitor), GREEN)
    });
    rig.settle();

    let (tablet, other) = (Recorder::start(&mut rig), Recorder::start_on(&mut rig, 1));
    for (recorder, color) in [(&tablet, RED), (&other, GREEN)] {
        recorder.ask(ALL);
        assert_eq!(recorder.changed(&mut rig), ["changed 0,0 600x400"]);
        assert!(has_only(recorder.pixels(&mut rig), color));
        recorder.ask(UP_TO_DATE);
    }
    // A change on one is nothing new for the other.
    repaint(&green, BLUE);
    assert_eq!(other.changed(&mut rig), ["changed 0,0 600x400"]);
    assert!(has_only(other.pixels(&mut rig), BLUE));
    rig.settle();
    assert_eq!(picture_events(&tablet.0), ["asked"]);
    repaint(&red, GREEN);
    assert_eq!(tablet.changed(&mut rig), ["changed 0,0 600x400"]);
    assert!(has_only(tablet.pixels(&mut rig), GREEN));

    // Older programs ask for both in the same way.
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    let ask = |screen: usize| {
        shell.log.lock().unwrap().events.clear();
        shell.run(move |state, qh| {
            state.shell.wait = true;
            let screenshots = state.shell.screenshots.as_ref().unwrap();
            screenshots.capture_output(0, &state.outputs[screen], qh, ());
            state.note("asked".into());
        });
    };
    for (screen, picture) in [(0, "picture 00ff00"), (1, "picture 0000ff")] {
        ask(screen);
        rig.until("the picture", |_| {
            picture_events(&shell).last().is_some_and(|e| e == picture)
        });
    }
    ask(0);
    rig.settle();
    assert_eq!(picture_events(&shell), ["asked"]);

    // One of a screen that is unplugged ends.
    other.ask(UP_TO_DATE);
    backend::headless::disconnect(&mut rig.app, monitor);
    rig.until("the end", |_| picture_events(&other.0).len() > 1);
    assert!(!picture_events(&other.0).contains(&"recorded".to_string()));
}

#[test]
fn recordings_follow_a_turned_screen() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let panel = Client::start_as(&rig.app, GREEN, Kind::Panel);
    rig.until("the panel", |rig| rig.color_at(300, 20) == GREEN);
    rig.settle();
    let recorder = Recorder::start(&mut rig);
    for side_up in ["right-up", "bottom-up", "left-up"] {
        rig.app.tablet_turned(side_up);
        repaint(&panel, GREEN);
        rig.settle();
        recorder.ask(ALL);
        assert_eq!(recorder.changed(&mut rig), ["changed 0,0 600x400"]);
        assert_eq!(recorder.pixels(&mut rig), rig.pixels(), "{side_up}");

        recorder.ask(UP_TO_DATE);
        repaint(&panel, BLUE);
        let area = match side_up {
            "bottom-up" => "changed 0,360 600x40",
            "right-up" => "changed 560,0 40x400",
            _ => "changed 0,0 40x400",
        };
        assert_eq!(recorder.changed(&mut rig), [area], "{side_up}");
        // Only what changed is there, and that is where the screen has it.
        for (recorded, shown) in recorder.pixels(&mut rig).into_iter().zip(rig.pixels()) {
            let expected = if shown == BLUE {
                BLUE
            } else {
                Recorder::UNTOUCHED
            };
            assert_eq!(recorded, expected, "{side_up}");
        }
    }
}

#[test]
fn older_recorders_also_wait_for_changes() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let panel = Client::start_as(&rig.app, GREEN, Kind::Panel);
    rig.until("the panel", |rig| rig.color_at(300, 20) == GREEN);
    rig.settle();
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    let ask = || {
        shell.log.lock().unwrap().events.clear();
        shell.run(|state, qh| {
            state.shell.wait = true;
            let screenshots = state.shell.screenshots.as_ref().unwrap();
            screenshots.capture_output(0, &state.outputs[0], qh, ());
            state.note("asked".into());
        });
    };
    let done = |shell: &Client| {
        picture_events(shell)
            .iter()
            .any(|e| e.starts_with("picture"))
    };
    ask();
    rig.until("the first picture", |_| done(&shell));
    let first = ["asked", "changed 0,0 600x400", "picture 00ff00"];
    assert_eq!(picture_events(&shell), first);

    ask();
    rig.settle();
    rig.app.needs_redraw = true;
    rig.settle();
    assert_eq!(picture_events(&shell), ["asked"]);
    repaint(&panel, BLUE);
    rig.until("the second picture", |_| done(&shell));
    let second = ["asked", "changed 0,0 600x40", "picture 0000ff"];
    assert_eq!(picture_events(&shell), second);
}

#[test]
fn a_part_of_a_turned_screen_can_be_captured() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let _panel = Client::start_as(&rig.app, GREEN, Kind::Panel);
    rig.until("the panel", |rig| rig.color_at(300, 20) == GREEN);
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    for side_up in ["normal", "right-up", "bottom-up", "left-up"] {
        rig.app.tablet_turned(side_up);
        rig.settle();
        for (y, picture) in [(10, "picture 00ff00"), (60, "picture ff0000")] {
            shell.log.lock().unwrap().events.clear();
            shell.run(move |state, qh| {
                let screenshots = state.shell.screenshots.as_ref().unwrap();
                let output = &state.outputs[0];
                screenshots.capture_output_region(0, output, 5, y, 25, 25, qh, ());
                state.note("asked".into());
            });
            rig.until("the picture", |_| picture_events(&shell).len() > 1);
            assert_eq!(picture_events(&shell), ["asked", picture], "{side_up}");
        }
    }
}

#[test]
fn clipboard_managers_see_what_is_copied() {
    let mut rig = Rig::new(1);
    let manager = Client::start_as(&rig.app, 0, Kind::Shell);
    let copier = Client::start_as(&rig.app, 0, Kind::Shell);
    let get_device = |state: &ClientState, qh: &QueueHandle<ClientState>| {
        let clipboard = state.shell.clipboard.as_ref().unwrap();
        clipboard.get_data_device(state.seat.as_ref().unwrap(), qh, ())
    };
    manager.run(move |state, qh| {
        get_device(state, qh);
        state.note("listening".into());
    });
    rig.until("the clipboard manager", |_| {
        manager.events().contains(&"listening".into())
    });
    copier.run(move |state, qh| {
        let clipboard = state.shell.clipboard.as_ref().unwrap();
        let source = clipboard.create_data_source(qh, ());
        source.offer("text/plain".into());
        get_device(state, qh).set_selection(Some(&source));
    });
    rig.until("the copy", |_| {
        manager.events().contains(&"copied text/plain".into())
    });
}

fn lock(rig: &mut Rig) -> Client {
    let locker = Client::start_as(&rig.app, BLUE, Kind::Locker);
    rig.until("the lock", |_| locker.events() == ["locked"]);
    locker
}

fn unlock(client: &Client) {
    client.log.lock().unwrap().unlock = true;
}

#[test]
fn locked_screen_hides_everything_and_blocks_input() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let _panel = Client::start_as(&rig.app, RED, Kind::Panel);
    rig.until("the panel", |rig| rig.color_at(300, 20) == RED);
    rig.until("focus", |_| green.focused());

    // Nothing of the session may show once the lock program was told so, and there
    // must be no empty screen on the way.
    let locker = Client::start_as(&rig.app, BLUE, Kind::Locker);
    rig.until("the lock", |rig| {
        assert_ne!(rig.color_at(300, 200), BACKGROUND);
        locker.events() == ["locked"]
    });
    assert!(rig.all(BLUE));
    assert_eq!(locker.size(), (WIDTH, HEIGHT));
    rig.until("focus", |_| locker.focused() && !green.focused());

    // Neither what opens now nor gestures make a difference.
    let _launcher = Client::start_as(&rig.app, RED, Kind::Launcher);
    let new = Client::start(&rig.app, RED);
    rig.three_finger_drag(300.0);
    rig.lift();
    rig.settle();
    assert!(rig.all(BLUE));
    assert!(locker.focused() && !new.focused() && !red.focused());
    assert_eq!(green.events(), Vec::<String>::new());
    rig.down(0, 120.0, 20.0);
    rig.up(0);
    rig.until("the touch", |_| {
        locker
            .events()
            .ends_with(&["down 0 120 20".into(), "up 0".into()])
    });

    // Someone else cannot take over or unlock.
    let other = Client::start_as(&rig.app, RED, Kind::Locker);
    rig.until("the refusal", |_| other.events() == ["finished"]);
    unlock(&other);
    rig.settle();
    assert!(rig.all(BLUE));

    unlock(&locker);
    rig.until("the windows", |rig| rig.color_at(300, 20) == RED);
    assert!(!rig.app.lock.is_locked());
}

/// Dux does this, and it must not be disconnected for it.
#[test]
fn a_shell_may_empty_its_lock_screen_after_unlocking() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let locker = lock(&mut rig);
    rig.until("the lock screen", |rig| rig.all(BLUE));
    locker.run(|state, _| {
        state.lock.take().unwrap().unlock_and_destroy();
        state.lock_surfaces.remove(0).0.destroy();
        let surface = state.surface.as_ref().unwrap();
        surface.attach(None, 0, 0);
        surface.commit();
    });
    rig.until("the window", |rig| rig.all(RED));
    // It gets a new surface when it locks again.
    locker.run(|state, qh| {
        let lock = state.lock_manager.as_ref().unwrap().lock(qh, ());
        let surface = state.compositor.as_ref().unwrap().create_surface(qh, ());
        let lock_surface = lock.get_lock_surface(&surface, &state.outputs[0], qh, ());
        state.lock_surfaces.push((lock_surface, surface.clone()));
        state.lock = Some(lock);
        state.surface = Some(surface);
    });
    rig.until("the second lock", |rig| {
        locker.events() == ["locked", "locked"] && rig.all(BLUE)
    });
}

#[test]
fn screen_stays_locked_when_the_lock_program_dies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let started = dir.path().join("started");
    let text = format!("lock-command = 'echo x >> {}'", started.display());
    std::fs::write(&path, text).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    let red = rig.open(RED);

    let mut locker = lock(&mut rig);
    locker.kill();
    rig.until("an empty screen", |rig| rig.all(BACKGROUND));
    // It is started again and again until one of them takes the lock.
    let starts = || std::fs::read_to_string(&started).map_or(0, |text| text.lines().count());
    rig.until("two attempts", |rig| {
        assert!(rig.all(BACKGROUND));
        starts() >= 2
    });
    assert!(!red.focused());

    let locker = lock(&mut rig);
    rig.until("the lock screen", |rig| rig.all(BLUE));
    unlock(&locker);
    rig.until("the window", |rig| rig.all(RED));
    rig.until("focus", |_| red.focused());
    let before = starts();
    std::thread::sleep(Duration::from_millis(1200));
    rig.settle();
    assert_eq!(starts(), before);
}

#[test]
fn nothing_shows_after_sleep_when_the_lock_program_is_stuck() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let fallback = dir.path().join("fallback");
    std::fs::write(&path, "lock-command = 'sleep 100'").unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.lock.fallback = format!("touch {}", fallback.display());
    let red = rig.open(RED);

    rig.app.lid_moved(true);
    rig.settle();
    assert!(rig.app.lock.is_locked() && rig.app.screen.is_off());
    rig.app.lid_moved(false);
    let start = Instant::now();
    while !fallback.exists() {
        rig.settle();
        assert!(rig.all(BACKGROUND));
        assert!(start.elapsed() < Duration::from_secs(15));
    }
    assert!(!red.focused());

    let locker = lock(&mut rig);
    rig.until("the lock screen", |rig| rig.all(BLUE));
    unlock(&locker);
    rig.until("the window", |rig| rig.all(RED));
}

#[test]
fn sleep_does_not_lock_forever_without_a_lock_program() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "lock-command = '/nowhere/lock'").unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.lock.fallback = "/nowhere/swaylock".into();
    let _red = rig.open(RED);
    rig.app.lock_now();
    rig.settle();
    assert!(rig.all(BACKGROUND));
    rig.until("the screen to unlock", |rig| rig.all(RED));

    // Once one has worked, the screen stays locked no matter what.
    let mut locker = lock(&mut rig);
    locker.kill();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(4) {
        rig.settle();
        assert!(!rig.all(RED));
    }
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

#[test]
fn only_the_on_screen_keyboard_of_tapwm_works_on_the_lock_screen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let made = dir.path().join("made");
    let text = format!("terminal = 'touch {}'\n{}", made.display(), own_tapboard());
    std::fs::write(&path, text).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    let red = rig.open(RED);
    let config = start_tapboard(&mut rig);
    let locker = lock(&mut rig);
    assert!(rig.all(BLUE), "a keyboard that tapwm did not start shows");
    unlock(&locker);
    rig.until("the window", |rig| rig.color_at(300, 20) == RED);
    let tap = |rig: &mut Rig, name| {
        let (x, y) = key(&config, name);
        rig.down(0, x, y);
        rig.up(0);
    };
    tap(&mut rig, "hide");
    rig.until("the keyboard to go", |rig| rig.all(RED));

    let nosy = Client::start_as(&rig.app, GREEN, Kind::InputMethod);
    let locker = lock(&mut rig);
    rig.app.toggle_on_screen_keyboard();
    // The password field may be at the bottom, so it has to move up.
    rig.until("the keyboard", |rig| {
        shows_tapboard(rig) && locker.size() == (WIDTH, HEIGHT - 200)
    });
    // An input method that asks for the keys does not get the password.
    nosy.run(|state, qh| {
        let input_method = state.shell.input_method.as_ref().unwrap();
        state.shell.grab = Some(input_method.grab_keyboard(qh, ()));
    });
    rig.until("the request", |_| nosy.events().contains(&"keymap".into()));
    for name in ["super", "enter", "a"] {
        tap(&mut rig, name);
    }
    let codes = |client: &Client| client.log.lock().unwrap().keys.len();
    rig.until("the typing", |_| codes(&locker) >= 4);
    rig.settle();
    assert!(!made.exists(), "a shortcut worked");
    assert_eq!((codes(&red), codes(&nosy)), (0, 0));
    rig.app.toggle_on_screen_keyboard();
    rig.until("the keyboard to go", |rig| rig.all(BLUE));
    assert_eq!(locker.size(), (WIDTH, HEIGHT));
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

#[test]
fn tap_lock_brings_a_keyboard_and_unlocks_with_the_password() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, own_tapboard()).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
    let red = rig.open(RED);
    rig.app.toggle_on_screen_keyboard();
    rig.until("the keyboard", shows_tapboard);

    let (thread, tried) = start_tap_lock(&rig);
    rig.until("the lock", |rig| rig.app.lock.is_locked());
    // The wallpaper shines through, and the keyboard makes way for the clock.
    let is_wallpaper = |color: u32| {
        let [_, red, green, blue] = color.to_be_bytes();
        color != BLUE && blue > red.max(green).saturating_add(30)
    };
    rig.until("the wallpaper", |rig| {
        rig.app.lock.is_covered() && is_wallpaper(rig.color_at(5, 200))
    });
    // Not at the corners, which are round, so that the wallpaper shows there before.
    rig.until("the keyboard to go", |rig| {
        is_wallpaper(rig.color_at(300, 398))
    });
    rig.settle();
    assert!(rig.pixels().iter().all(|color| *color != RED));

    // A swipe up opens it.
    rig.down(0, 300.0, 350.0);
    for step in 1..=10 {
        rig.motion(0, 300.0, 350.0 - 12.0 * f64::from(step));
    }
    assert!(!shows_tapboard(&mut rig));
    rig.up(0);
    rig.until("the keyboard for the password", shows_tapboard);
    rig.settle();
    let config = tapboard::config::Config {
        height: 200,
        ..Default::default()
    };
    let tap = |rig: &mut Rig, name| {
        let (x, y) = key(&config, name);
        rig.down(0, x, y);
        rig.up(0);
        rig.settle();
    };
    tap(&mut rig, "a");
    tap(&mut rig, "enter");
    rig.until("the first try", |_| *tried.lock().unwrap() == ["a"]);
    rig.settle();
    assert!(rig.app.lock.is_locked() && !red.focused());

    tap(&mut rig, "a");
    tap(&mut rig, "b");
    // The button at the right end of the field.
    rig.down(0, 450.0, 82.0);
    rig.up(0);
    rig.until("the screen to unlock", |rig| !rig.app.lock.is_locked());
    assert_eq!(*tried.lock().unwrap(), ["a", "ab"]);
    rig.until("the window", |rig| rig.color_at(300, 20) == RED);
    // It was there before.
    rig.settle();
    assert!(shows_tapboard(&mut rig));
    rig.until("the program to end", |_| thread.is_finished());
    assert!(thread.join().unwrap());
}

#[test]
fn only_the_wallpaper_shows_behind_a_lock_screen() {
    let mut rig = Rig::new(1);
    let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
    rig.until("the wallpaper", |rig| rig.all(BLUE));
    // Such as the files on a desktop.
    let _files = Client::start_as(&rig.app, GREEN, Kind::Wallpaper);
    rig.until("the files", |rig| rig.all(GREEN));
    let mut locker = Client::start_as(&rig.app, 0, Kind::Locker);
    rig.until("the lock", |_| locker.events() == ["locked"]);
    let (thread, _) = start_tap_lock(&rig);
    // There can only be one.
    rig.until("the refusal", |_| thread.is_finished());
    assert!(!thread.join().unwrap());

    // Without a lock screen there is nothing.
    locker.kill();
    rig.until("an empty screen", |rig| rig.all(BACKGROUND));
    let _ = start_tap_lock(&rig);
    rig.until("the wallpaper to shine through", |rig| {
        let color = rig.color_at(5, 200);
        let [_, _, green, blue] = color.to_be_bytes();
        assert_ne!(color, GREEN);
        blue > green.saturating_add(30)
    });
}

/// Distinct colours along a row that belong to windows.
fn windows_on(rig: &mut Rig, y: i32, colors: &[u32]) -> Vec<u32> {
    let mut row = rig.row_at(y);
    row.retain(|color| colors.contains(color));
    row.dedup();
    row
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
    assert!(rig.app.overview.is_open());
    rig.until("the overview", |rig| !rig.app.overview.is_moving());
    rig.settle();
}

#[test]
fn overview_shows_all_windows_and_goes_to_the_one_tapped() {
    let colors = [RED, GREEN, BLUE];
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let blue = rig.open(BLUE);
    open_overview(&mut rig);
    // One row, with the current window in the middle and a part of the one before.
    let middle = f64::from(HEIGHT) / 2.0;
    assert_eq!(windows_on(&mut rig, HEIGHT / 2, &colors), [GREEN, BLUE]);
    assert_eq!(middle_of(&mut rig, BLUE).0.round(), 300.0);
    assert!(!blue.focused());

    // It slides, and stops with a window in the middle.
    rig.down(0, 200.0, middle);
    drag(&mut rig, (200.0, middle), (500.0, middle));
    rig.wait(Duration::from_millis(120));
    rig.up(0);
    rig.settle();
    assert_eq!(
        windows_on(&mut rig, HEIGHT / 2, &colors),
        [RED, GREEN, BLUE]
    );
    rig.tap((30.0, middle));
    rig.until("the red window", |rig| {
        rig.all(RED) && red.focused() && !rig.app.overview.is_showing()
    });
    // The app does not notice any of this.
    assert_eq!(red.events(), Vec::<String>::new());

    // A tap beside the windows goes back.
    open_overview(&mut rig);
    rig.down(0, 2.0, 60.0);
    rig.up(0);
    rig.until("the red window again", |rig| rig.all(RED));

    // So does the swipe that opened it.
    open_overview(&mut rig);
    swipe_from_the_left(&mut rig);
    assert!(!rig.app.overview.is_open());
    rig.until("the red window once more", |rig| rig.all(RED));

    // After sliding, both go to the window in the middle.
    open_overview(&mut rig);
    rig.down(0, 500.0, middle);
    drag(&mut rig, (500.0, middle), (200.0, middle));
    rig.wait(Duration::from_millis(120));
    rig.up(0);
    rig.settle();
    swipe_from_the_left(&mut rig);
    rig.until("the green window", |rig| rig.all(GREEN) && green.focused());
    rig.app.move_focus(-1);
    rig.until("the red window yet again", |rig| rig.all(RED));

    // Three fingers are a gesture here as well.
    open_overview(&mut rig);
    rig.app.move_focus(1);
    rig.app.leave_overview();
    rig.until("the green window", |rig| rig.all(GREEN) && green.focused());
}

#[test]
fn overview_closes_windows_and_makes_way_for_new_ones() {
    let colors = [RED, GREEN, BLUE];
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let _green = rig.open(GREEN);
    open_overview(&mut rig);
    let middle = f64::from(HEIGHT) / 2.0;
    let x = rig.row().iter().position(|c| *c == RED).unwrap() as f64;
    rig.down(0, x + 20.0, middle);
    for step in 1..=10 {
        rig.motion(0, x + 20.0, middle - 10.0 * f64::from(step));
    }
    rig.up(0);
    rig.until("the red window to be asked", |_| red.events() == ["close"]);
    rig.until("it to go", |rig| {
        windows_on(rig, HEIGHT / 2, &colors) == [GREEN]
    });
    // This one stays open, as if it asked whether to save.
    rig.until("it to come back", |rig| {
        windows_on(rig, HEIGHT / 2, &colors) == [RED, GREEN]
    });
    drop(red);
    rig.until("it to close", |rig| {
        windows_on(rig, HEIGHT / 2, &colors) == [GREEN]
    });
    assert!(rig.app.overview.is_open());

    let _blue = Client::start(&rig.app, BLUE);
    rig.until("the new window", |rig| rig.all(BLUE));

    // Nothing of it is left on the lock screen or after it.
    open_overview(&mut rig);
    let locker = lock(&mut rig);
    assert!(!rig.app.overview.is_showing());
    unlock(&locker);
    rig.until("the window", |rig| rig.all(BLUE));
}

/// The middle of what shows of a window in the overview.
fn middle_of(rig: &mut Rig, color: u32) -> (f64, f64) {
    let [left, right, top, bottom] = place_of(rig, color);
    (f64::from(left + right) / 2.0, f64::from(top + bottom) / 2.0)
}

/// Move a finger in small steps.
fn drag(rig: &mut Rig, from: (f64, f64), to: (f64, f64)) {
    for step in 1..=20 {
        let part = f64::from(step) / 20.0;
        let between = |a: f64, b: f64| a + (b - a) * part;
        rig.motion(0, between(from.0, to.0), between(from.1, to.1));
    }
}

#[test]
fn windows_can_be_rearranged_in_the_overview() {
    let colors = [RED, GREEN, BLUE];
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let _green = rig.open(GREEN);
    let blue = rig.open(BLUE);
    let order = |rig: &mut Rig| windows_on(rig, HEIGHT / 2, &colors);
    open_overview(&mut rig);
    rig.app.overview.step(-1.0);
    rig.app.needs_redraw = true;
    rig.settle();
    assert_eq!(order(&mut rig), [RED, GREEN, BLUE]);

    // Down picks it up at once, and the others make room while it is held.
    let middle = f64::from(HEIGHT) / 2.0;
    let from = middle_of(&mut rig, GREEN);
    rig.down(0, from.0, from.1);
    drag(&mut rig, from, (from.0, from.1 + 40.0));
    drag(&mut rig, (from.0, from.1 + 40.0), (70.0, middle));
    rig.settle();
    assert_eq!(middle_of(&mut rig, RED).0.round(), 300.0);
    rig.up(0);
    rig.settle();
    assert_eq!(order(&mut rig), [GREEN, RED, BLUE]);
    assert!(rig.app.overview.is_open());

    // Otherwise it needs a moment first, because a swipe up closes a window.
    let from = middle_of(&mut rig, RED);
    rig.down(0, from.0, from.1);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(450) {
        rig.step();
    }
    drag(&mut rig, from, (530.0, middle - 60.0));
    rig.up(0);
    rig.settle();
    assert_eq!(order(&mut rig), [GREEN, BLUE, RED]);
    assert_eq!(blue.events(), Vec::<String>::new());

    // A gesture with more fingers puts it back.
    let from = middle_of(&mut rig, BLUE);
    rig.down(0, from.0, from.1);
    drag(&mut rig, from, (from.0, from.1 + 40.0));
    drag(&mut rig, (from.0, from.1 + 40.0), (70.0, middle));
    rig.down(1, 300.0, 200.0);
    rig.down(2, 350.0, 200.0);
    for finger in 0..3 {
        rig.up(finger);
    }
    rig.settle();
    assert_eq!(order(&mut rig), [GREEN, BLUE, RED]);

    // The strip has the new order, and focus is still on the window that had it.
    rig.app.leave_overview();
    rig.until("the blue window", |rig| rig.all(BLUE) && blue.focused());
    rig.app.move_focus(1);
    rig.until("the red window", |rig| rig.all(RED) && red.focused());
}

#[test]
fn names_show_below_windows_in_the_overview() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    open_overview(&mut rig);
    // Some of the letters below the window are white.
    let has_name = |rig: &mut Rig| {
        let [_, _, _, bottom] = place_of(rig, RED);
        let below = ((bottom + 1) * WIDTH) as usize;
        rig.pixels()[below..].contains(&0xffffff)
    };
    rig.until("the name", has_name);
    let place = place_of(&mut rig, RED);

    rig.app.config.overview.names = tapwm::labels::Names::None;
    rig.app.config.overview.icons = false;
    rig.app.needs_redraw = true;
    rig.until("no name", |rig| !has_name(rig));
    rig.settle();
    assert!(place_of(&mut rig, RED)[3] > place[3]);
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
        place.is_some() && !rig.app.overview.is_moving()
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

#[test]
fn buttons_in_the_overview_pair_windows_and_split_them_apart() {
    let colors = [RED, GREEN, BLUE];
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let _blue = rig.open(BLUE);
    let order = |rig: &mut Rig| windows_on(rig, HEIGHT / 2, &colors);
    let buttons = |rig: &mut Rig| {
        let shown = rig.app.overview_buttons().into_iter();
        shown.map(|shown| shown.button).collect::<Vec<_>>()
    };
    open_overview(&mut rig);
    rig.app.overview.step(-2.0);
    rig.app.needs_redraw = true;
    rig.settle();
    assert_eq!(order(&mut rig), [RED, GREEN]);

    tap_button(&mut rig, Button::PairWithNext);
    assert!(rig.app.overview.is_open());
    assert_eq!(rig.app.strip.pages().len(), 2);
    assert_eq!(order(&mut rig), [RED, GREEN, BLUE]);
    rig.until("the apps to notice", |_| {
        red.size().0 < WIDTH / 2 && green.size().0 < WIDTH / 2
    });
    // The pair is in the middle. There is nothing to pin it to, and nothing to pair the last with.
    let (left, right) = (middle_of(&mut rig, RED).0, middle_of(&mut rig, GREEN).0);
    assert!((left + right - f64::from(WIDTH)).abs() < 3.0);
    assert_eq!(buttons(&mut rig), [Button::SplitApart]);

    tap_button(&mut rig, Button::SplitApart);
    assert_eq!(rig.app.strip.pages().len(), 3);
    assert_eq!(order(&mut rig), [RED, GREEN]);
    assert_eq!(middle_of(&mut rig, RED).0.round(), 300.0);

    // While a window is moved, the order is not certain.
    let from = middle_of(&mut rig, RED);
    rig.down(0, from.0, from.1);
    drag(&mut rig, from, (from.0, from.1 + 40.0));
    assert_eq!(buttons(&mut rig), []);
    rig.up(0);
    rig.settle();
    assert_eq!(
        buttons(&mut rig),
        [Button::PairWithNext, Button::PairWithNext]
    );

    // A slide that begins on a button is only a slide.
    let place = rig.app.overview_buttons()[0].place;
    let from = (place.loc.x + 20.0, place.loc.y + 20.0);
    rig.down(0, from.0, from.1);
    drag(&mut rig, from, (from.0 - 200.0, from.1));
    rig.up(0);
    rig.settle();
    assert_eq!(rig.app.strip.pages().len(), 3);
    assert!(rig.app.overview.is_open());

    let room = place_of(&mut rig, GREEN)[3];
    rig.app.config.overview.buttons = false;
    rig.app.needs_redraw = true;
    rig.settle();
    assert_eq!(buttons(&mut rig), []);
    assert!(place_of(&mut rig, GREEN)[3] > room);
}

#[test]
fn the_wallpaper_can_be_blurred_in_the_overview() {
    let mut rig = Rig::new(1);
    let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
    rig.until("the wallpaper", |rig| rig.colors() == [BLUE]);
    let _widget = Client::start_as(&rig.app, GREEN, Kind::Widget);
    rig.until("the widget", |rig| rig.color_at(20, 390) == GREEN);
    let _red = rig.open(RED);
    // From far above the edge of the widget to far below it, beside the window. The renderer for
    // tests darkens what is close to the edge of the screen.
    let greens = |rig: &mut Rig| {
        let pixels = rig.pixels();
        let column = (210..360).map(|y| mix(pixels[(y * WIDTH + 20) as usize])[1]);
        column.collect::<Vec<_>>()
    };
    let steps = |greens: &[u32]| {
        let mut steps = greens.to_vec();
        steps.dedup();
        steps.len()
    };
    open_overview(&mut rig);
    let sharp = greens(&mut rig);
    assert_eq!(steps(&sharp), 2);

    rig.app.config.overview.blur = true;
    rig.app.needs_redraw = true;
    rig.settle();
    let blurred = greens(&mut rig);
    assert!(steps(&blurred) > 10, "{blurred:?}");
    assert!(blurred.is_sorted(), "{blurred:?}");
    // Windows stay sharp, and so does everything after the overview.
    let [left, right, top, bottom] = place_of(&mut rig, RED);
    let pixels = rig.pixels();
    for y in top..=bottom {
        assert!((left..=right).all(|x| pixels[(y * WIDTH + x) as usize] == RED));
    }
    rig.command(Command::Overview);
    rig.until("the red window", |rig| rig.all(RED));
}

#[test]
fn panels_show_one_workspace_for_each_screenful() {
    let mut rig = Rig::new(1);
    let panel = Client::start_as(&rig.app, 0, Kind::Indicators);
    let shows = |rig: &mut Rig, wanted: &str| {
        rig.until(wanted, |_| {
            panel.events().last().is_some_and(|e| e == wanted)
        });
    };
    shows(&mut rig, "1*");
    let _red = rig.open(RED);
    let _green = rig.open(GREEN);
    let blue = rig.open(BLUE);
    shows(&mut rig, "1 2 3*");

    open_overview(&mut rig);
    panel.run(|state, _| {
        state.shell.indicators[0].0.activate();
        state.shell.workspaces.as_ref().unwrap().commit();
    });
    shows(&mut rig, "1* 2 3");
    rig.until("the red window", |rig| rig.all(RED));

    // Two windows side by side are one screenful.
    rig.app.strip.toggle_split(rig.app.now());
    shows(&mut rig, "1* 2");
    rig.app.strip.toggle_split(rig.app.now());
    drop(blue);
    shows(&mut rig, "1* 2");
    // One that starts later gets the same.
    let late = Client::start_as(&rig.app, 0, Kind::Indicators);
    rig.until("the late panel", |_| late.events().contains(&"1* 2".into()));
}

#[test]
fn suggestions_show_next_to_the_text_cursor() {
    let mut rig = Rig::new(1);
    let mut suggestions = Client::start_as(&rig.app, BLUE, Kind::InputMethod);
    rig.settle();
    let writer = Client::start_as(&rig.app, RED, Kind::Writer);
    let shown = |rig: &mut Rig| {
        let pixels = rig.pixels();
        let at = |i: usize| (i as i32 % WIDTH, i as i32 / WIDTH);
        let first = pixels.iter().position(|c| *c == BLUE)?;
        let last = pixels.iter().rposition(|c| *c == BLUE)?;
        Some((at(first), at(last)))
    };
    rig.until("the suggestions", |rig| shown(rig).is_some());
    assert_eq!(shown(&mut rig), Some(((50, 80), (149, 109))));

    // They can be tapped, and the text field keeps the focus.
    rig.down(0, 60.0, 90.0);
    rig.up(0);
    let tapped = ["down 0 10 10".to_string(), "up 0".into()];
    rig.until("the tap", |_| suggestions.events().ends_with(&tapped));
    assert!(writer.focused());

    // No room below or to the right.
    writer.run(|state, _| write_at(state.shell.text.as_ref().unwrap(), 580, 375));
    rig.until("the suggestions to move", |rig| {
        shown(rig) == Some(((500, 345), (599, 374)))
    });

    // Another window has no text field.
    let green = rig.open(GREEN);
    assert_eq!(shown(&mut rig), None);
    drop(green);
    rig.until("the suggestions to return", |rig| shown(rig).is_some());
    suggestions.kill();
    rig.until("the suggestions to go", |rig| rig.all(RED));
}

fn keys(client: &Client) -> Vec<String> {
    client.log.lock().unwrap().keys.clone()
}

#[test]
fn input_methods_get_what_is_typed_on_tapboard() {
    let mut rig = Rig::new(1);
    let mut method = Client::start_as(&rig.app, BLUE, Kind::InputMethod);
    rig.settle();
    let writer = Client::start_as(&rig.app, RED, Kind::Writer);
    rig.until("the text field", |rig| rig.pixels().contains(&BLUE));
    let config = start_tapboard(&mut rig);
    let place = |name| key(&config, name);
    let tap = |rig: &mut Rig, name| {
        let (x, y) = place(name);
        rig.down(0, x, y);
        rig.up(0);
    };

    for name in ["shift", "a", "b", "enter"] {
        tap(&mut rig, name);
    }
    rig.until("the typing", |_| keys(&method).len() == 6);
    let typed = keys(&method);
    assert_eq!(typed[0], "1 +30");
    assert_eq!(typed[2..], ["0 +48", "0 -48", "0 +28", "0 -28"]);
    // What the input method passes on does not come back to it.
    rig.until("Enter", |_| keys(&writer).len() == 2);
    rig.settle();
    assert_eq!(keys(&writer), ["0 +28", "0 -28"]);
    assert_eq!(keys(&method).len(), 6);

    // Each keyboard has a keymap of its own.
    let keymaps = |client: &Client| client.events().iter().filter(|e| *e == "keymap").count();
    assert_eq!(keymaps(&method), 2);
    for state in [KeyState::Pressed, KeyState::Released] {
        rig.app.key(Keycode::new(38), state, 0);
    }
    rig.until("the physical key", |_| keys(&method).len() == 8);
    assert_eq!(keymaps(&method), 3);
    tap(&mut rig, "a");
    rig.until("the tap", |_| keys(&method).len() == 10);
    assert_eq!(keymaps(&method), 4);

    // Without a text field, the keys go to the app.
    let green = Client::start(&rig.app, GREEN);
    rig.until("focus", |_| green.focused());
    rig.settle();
    tap(&mut rig, "a");
    rig.until("the typing", |_| keys(&green) == ["0 +30", "0 -30"]);
    assert_eq!(keys(&method).len(), 10);
    drop(green);
    rig.until("the text field", |rig| rig.pixels().contains(&BLUE));

    // No key stays pressed when the input method goes away. Letters would wait for the finger to lift.
    let (x, y) = place("1");
    rig.down(0, x, y);
    rig.until("the press", |_| keys(&method).len() == 11);
    method.kill();
    rig.settle();
    rig.up(0);
    rig.until("the release", |_| keys(&writer).ends_with(&["0 -2".into()]));
    tap(&mut rig, "a");
    rig.until("the typing", |_| keys(&writer).ends_with(&["0 -30".into()]));
}

#[test]
fn keys_held_since_before_the_input_method_are_let_go_in_the_app() {
    let mut rig = Rig::new(1);
    let writer = Client::start_as(&rig.app, RED, Kind::Writer);
    rig.until("the window", |rig| rig.all(RED));
    let config = start_tapboard(&mut rig);
    let (x, y) = key(&config, "1");
    rig.down(0, x, y);
    rig.until("the press", |_| keys(&writer) == ["0 +2"]);
    let method = Client::start_as(&rig.app, BLUE, Kind::InputMethod);
    rig.settle();
    writer.run(|state, _| {
        let text = state.shell.text.as_ref().unwrap();
        text.disable();
        text.commit();
        text.enable();
        write_at(text, 50, 60);
    });
    rig.until("the text field", |rig| rig.pixels().contains(&BLUE));
    rig.up(0);
    rig.until("the release", |_| keys(&writer) == ["0 +2", "0 -2"]);
    rig.settle();
    assert_eq!(keys(&method), Vec::<String>::new());
}

/// Say what is in the text field, with the cursor at its end.
fn write(client: &Client, text: &'static str, purpose: ContentPurpose) {
    client.run(move |state, _| {
        let input = state.shell.text.as_ref().unwrap();
        let end = text.len() as i32;
        input.enable();
        input.set_surrounding_text(text.into(), end, end);
        input.set_content_type(ContentHint::None, purpose);
        input.commit();
    });
}

#[test]
fn tapboard_suggests_words_where_people_write_them() {
    let mut rig = Rig::new(1);
    let writer = Client::start_as(&rig.app, RED, Kind::Writer);
    rig.until("focus", |_| writer.focused());
    start_tapboard(&mut rig);
    let with_suggestions = |rig: &mut Rig| rig.app.usable.size.h == HEIGHT - 244;
    let without = |rig: &mut Rig| rig.app.usable.size.h == HEIGHT - 200;
    // The app has not said what is in the text field.
    rig.settle();
    assert!(without(&mut rig));
    write(&writer, "say keyb", ContentPurpose::Normal);
    rig.until("room for suggestions", with_suggestions);
    // Chromium says nothing more without an answer to this.
    assert!(writer.events().contains(&"done 2".to_string()));

    let first = (f64::from(WIDTH) / 6.0, f64::from(HEIGHT) - 220.0);
    let tap_first = |rig: &mut Rig| {
        rig.settle();
        rig.down(0, first.0, first.1);
        rig.up(0);
    };
    tap_first(&mut rig);
    // The writer said something twice.
    let typed = ["insert Some(\"oard \")".to_string(), "done 2".into()];
    rig.until("the word", |_| writer.events().ends_with(&typed));
    // The space makes way for a comma.
    write(&writer, "say keyboard ,", ContentPurpose::Normal);
    let comma = ["delete 2", "insert Some(\",\")", "done 3"].map(String::from);
    rig.until("the comma", |_| writer.events().ends_with(&comma));

    write(&writer, "say becuase", ContentPurpose::Normal);
    tap_first(&mut rig);
    let word = ["delete 4", "insert Some(\"ause \")", "done 4"].map(String::from);
    rig.until("the correction", |_| writer.events().ends_with(&word));

    // Passwords are nobody's business.
    write(&writer, "say keyb", ContentPurpose::Password);
    rig.until("the suggestions to go", without);
    write(&writer, "say keyb", ContentPurpose::Normal);
    rig.until("room for suggestions", with_suggestions);
    let green = Client::start(&rig.app, GREEN);
    rig.until("the suggestions to go", without);
    drop(green);
    rig.until("the text field", |_| writer.focused());
}

#[test]
fn an_input_method_goes_before_the_suggestions_of_tapboard() {
    let mut rig = Rig::new(1);
    let writer = Client::start_as(&rig.app, RED, Kind::Writer);
    rig.until("focus", |_| writer.focused());
    start_tapboard(&mut rig);
    let height = |rig: &Rig| HEIGHT - rig.app.usable.size.h;
    write(&writer, "say keyb", ContentPurpose::Normal);
    rig.until("room for suggestions", |rig| height(rig) == 244);
    let mut method = Client::start_as(&rig.app, BLUE, Kind::InputMethod);
    rig.until("the suggestions to go", |rig| height(rig) == 200);
    write(&writer, "say keyb", ContentPurpose::Normal);
    rig.until("the input method", |rig| rig.pixels().contains(&BLUE));

    // A second one does not take its place, not even when it ends.
    let mut second = Client::start_as(&rig.app, GREEN, Kind::InputMethod);
    rig.settle();
    second.kill();
    rig.settle();
    writer.run(|state, _| write_at(state.shell.text.as_ref().unwrap(), 100, 60));
    rig.until("the first to follow", |rig| rig.color_at(199, 90) == BLUE);
    method.kill();
    rig.until("it to go", |rig| !rig.pixels().contains(&BLUE));
}

/// How much of each colour there is in a pixel, from 0 to 100.
fn mix(pixel: u32) -> [u32; 3] {
    [pixel >> 16, pixel >> 8, pixel].map(|part| (part & 0xff) * 100 / 0xff)
}

#[test]
fn windows_open_and_close_gently() {
    let mut rig = Rig::new(1);
    let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
    rig.until("the wallpaper", |rig| rig.all(BLUE));
    rig.animate(
        "[animations.window-open]
        style = 'fade'
        duration = 400
        curve = 'linear'
        [animations.window-close]
        style = 'zoom'
        duration = 400",
    );
    let mut red = Client::start(&rig.app, RED);
    let mut steps = Vec::new();
    rig.until("the window", |rig| {
        let [red, _, blue] = mix(rig.color_at(300, 200));
        assert!((99..=101).contains(&(red + blue)), "{red} and {blue}");
        steps.push(red);
        red == 100
    });
    assert!(steps.is_sorted());
    assert!(steps.iter().any(|part| (30..70).contains(part)));

    // It gets smaller and fades, around its middle.
    red.kill();
    let mut smaller = false;
    rig.until("the window to go", |rig| {
        let [edge, middle] = [10, 300].map(|x| mix(rig.color_at(x, 200))[0]);
        smaller |= edge == 0 && middle > 20;
        !rig.app.is_moving() && rig.all(BLUE)
    });
    assert!(smaller);
}

#[test]
fn split_windows_slide_apart_without_a_hole() {
    let mut rig = Rig::new(1);
    rig.animate("[animations.split]\nduration = 400");
    let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    for wanted in [299, WIDTH] {
        rig.command(Command::Split);
        let mut places = Vec::new();
        rig.until("the new places", |rig| {
            let row = rig.row_at(9);
            let hole = row.iter().filter(|c| mix(**c)[2] > 25).count();
            assert!(hole <= 2, "{hole} pixels of wallpaper");
            places.push(row.iter().filter(|c| **c == RED).count());
            let sizes = (red.size().0, green.size().0) == (wanted, wanted);
            sizes && !rig.app.is_moving()
        });
        let between = |red: &usize| (50..250).contains(red);
        assert!(places.iter().filter(|p| between(p)).count() > 3);
        assert_eq!(*places.last().unwrap(), if wanted == 299 { 299 } else { 0 });
    }
}

#[test]
fn what_is_behind_glass_is_blurred() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let mut green = rig.open(GREEN);
    rig.command(Command::Split);
    let is_split = |rig: &mut Rig, y: i32| {
        let row = rig.row_at(y);
        row[..290].iter().all(|c| *c == RED) && row[310..].iter().all(|c| *c == GREEN)
    };
    rig.until("two windows", |rig| is_split(rig, 50));
    rig.settle();
    let sharp = rig.pixels();

    let mut glass = Client::start_as(&rig.app, 0, Kind::Glass);
    let is_mixed = |color: u32| {
        let [red, green, _] = mix(color);
        red > 20 && green > 20
    };
    rig.until("a blur", |rig| is_mixed(rig.color_at(285, 50)));
    let row = rig.row_at(50);
    assert!(is_mixed(row[315]));
    // One color goes over into the other. The renderer for tests darkens the edges.
    let greens: Vec<_> = row[180..420].iter().map(|c| mix(*c)[1]).collect();
    assert!(greens.is_sorted(), "{greens:?}");
    // It is only blurred where it is meant to be.
    let blurred = rig.pixels();
    let is_glass = |x: i32, y: i32| (100..500).contains(&x) && y < 100;
    for y in 0..HEIGHT {
        for x in (0..WIDTH).filter(|x| !is_glass(*x, y)) {
            let at = (y * WIDTH + x) as usize;
            assert_eq!(blurred[at], sharp[at], "{x} {y}");
        }
    }

    // It follows what is behind it.
    green.kill();
    rig.until("one window", |rig| {
        mix(rig.color_at(400, 50))[0] > 98 && !rig.app.is_moving()
    });
    assert!(mix(rig.color_at(400, 50))[1] < 2);
    glass.kill();
    rig.until("nothing", |rig| rig.all(RED));
}

#[test]
fn panels_come_and_go_gently_but_are_not_in_the_way_of_screenshots() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    rig.animate(
        "[animations.panel-open]
        style = 'slide'
        duration = 400
        [animations.panel-close]
        style = 'fade'
        duration = 1000
        curve = 'linear'",
    );
    let mut launcher = Client::start_as(&rig.app, BLUE, Kind::Launcher);
    let height = |rig: &mut Rig| {
        let pixels = rig.pixels();
        (0..HEIGHT)
            .filter(|y| pixels[(y * WIDTH + 300) as usize] == BLUE)
            .count()
    };
    let mut heights = Vec::new();
    rig.until("the launcher", |rig| {
        heights.push(height(rig));
        // It comes from below.
        assert!(heights.last() == Some(&0) || rig.color_at(300, HEIGHT - 1) == BLUE);
        heights.last() == Some(&100)
    });
    assert!(heights.is_sorted());
    assert!(heights.iter().any(|h| (20..80).contains(h)));

    launcher.kill();
    rig.until("it to fade", |rig| {
        let [red, _, blue] = mix(rig.color_at(300, 350));
        red > 10 && blue > 10
    });
    let before = shell.events().len();
    shell.run(|state, qh| {
        let screenshots = state.shell.screenshots.as_ref().unwrap();
        let output = &state.outputs[0];
        screenshots.capture_output_region(0, output, 300, 350, 10, 10, qh, ());
    });
    rig.until("the picture", |_| shell.events().len() > before);
    assert_eq!(shell.events().last().unwrap(), "picture ff0000");
    assert!(rig.app.is_moving(), "too slow to tell");
    rig.until("it to be gone", |rig| rig.all(RED));
}

#[test]
fn on_screen_keyboard_slides_over_the_windows() {
    let mut rig = Rig::new(1);
    rig.animate("[animations.on-screen-keyboard]\nduration = 400");
    let red = rig.open(RED);
    // This only returns once windows made room, which has to be after it is all there.
    start_tapboard(&mut rig);
    rig.until("the window to shrink", |_| red.size().1 == HEIGHT - 200);
    assert!(!rig.app.is_moving());
}

#[test]
fn old_picture_fades_when_the_screen_turns() {
    for scale in [1.0, 1.5, 2.0] {
        let mut rig = Rig::new(1);
        let _red = rig.open(RED);
        let output = rig.app.output.clone().unwrap();
        output.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
        rig.app.output_resized();
        let _panel = Client::start_as(&rig.app, GREEN, Kind::Panel);
        rig.until("the panel", |rig| rig.color_at(300, 10) == GREEN);
        rig.settle();
        rig.animate("[animations.rotation]\nduration = 400\ncurve = 'linear'");
        let before = rig.pixels();
        rig.app.tablet_turned("left-up");
        rig.step();
        // It has not turned along.
        assert!(rig.pixels() == before);
        rig.until("the new picture to shine through", |rig| {
            let [red, green, _] = mix(rig.color_at(20, 200));
            red > 10 && green > 10
        });
        rig.until("the new picture", |rig| {
            (rig.color_at(20, 200), rig.color_at(300, 200)) == (GREEN, RED)
        });

        // Nothing of it may be left on the lock screen.
        rig.app.tablet_turned("normal");
        rig.step();
        let _locker = lock(&mut rig);
        assert_eq!(rig.color_at(300, 200), BLUE);
    }
}

#[test]
fn apps_open_on_the_empty_screen_after_the_last_window() {
    let mut rig = Rig::new(1);
    let panel = Client::start_as(&rig.app, 0, Kind::Indicators);
    let red = rig.open(RED);
    rig.until("focus", |_| red.focused());
    rig.three_finger_drag(-200.0);
    rig.lift();
    rig.until("the empty screen", |rig| rig.all(BACKGROUND));
    rig.until("the keyboard to be free", |_| !red.focused());
    rig.until("the indicator", |_| {
        panel.events().last().is_some_and(|e| e == "1 2*")
    });
    // There is nothing to close or to split.
    rig.command(Command::CloseWindow);
    rig.command(Command::Split);

    let green = rig.open(GREEN);
    rig.until("focus", |_| green.focused());
    rig.three_finger_drag(200.0);
    rig.lift();
    rig.until("the first window", |rig| rig.all(RED));
    assert_eq!(rig.app.strip.items().count(), 2);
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

#[test]
fn dialogs_float_over_the_window_they_opened_from() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let dialog = open_dialog(&mut rig, GREEN, Dialog::Fixed);
    assert_eq!(place_of(&mut rig, GREEN), [200, 399, 150, 249]);
    assert_eq!(rig.color_at(100, 200), RED);
    assert_eq!(red.size(), (WIDTH, HEIGHT));
    assert!(!red.focused());

    // Touches go to what they land on, and take the keyboard along.
    rig.down(0, 210.0, 170.0);
    rig.up(0);
    rig.settle();
    assert_eq!(dialog.events(), ["down 0 10 20", "up 0"]);
    rig.down(0, 100.0, 200.0);
    rig.up(0);
    rig.until("the window below", |_| red.focused());
    rig.settle();
    assert_eq!(red.events(), ["down 0 100 200", "up 0"]);
    assert_eq!(rig.color_at(300, 200), GREEN);
    rig.down(0, 300.0, 200.0);
    rig.up(0);
    rig.until("the dialog again", |_| dialog.focused());

    // It stays with its window.
    rig.three_finger_drag(-100.0);
    let right_edge = |rig: &mut Rig, color| place_of(rig, color)[1];
    assert!(right_edge(&mut rig, RED) < WIDTH - 50);
    assert_eq!(right_edge(&mut rig, GREEN), right_edge(&mut rig, RED) - 200);
    rig.lift();
    rig.until("the empty screen", |rig| rig.all(BACKGROUND));
    let blue = rig.open(BLUE);
    assert!(blue.focused());
    rig.command(Command::FocusLeft);
    rig.until("the dialog to come back", |rig| {
        dialog.focused() && rig.color_at(300, 200) == GREEN
    });
    rig.settle();
    assert_eq!(rig.app.strip.items().count(), 2);

    rig.command(Command::CloseWindow);
    rig.until("the dialog to be asked", |_| {
        dialog.events().contains(&"close".to_string())
    });
    drop(dialog);
    rig.until("the window without it", |rig| rig.all(RED) && red.focused());
}

#[test]
fn a_dialog_can_belong_to_a_window_of_another_program() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    red.run(|client, qh| {
        let surface = client.surface.as_ref().unwrap();
        let exporter = client.exporter.as_ref().unwrap();
        exporter.export_toplevel(surface, qh, ());
    });
    rig.until("the handle", |_| !EXPORTED.lock().unwrap().is_empty());
    let _blue = rig.open(BLUE);

    // It takes us to its window.
    let dialog = open_dialog(&mut rig, GREEN, Dialog::Portal);
    assert_eq!(place_of(&mut rig, GREEN), [50, 549, 10, 399]);
    assert_eq!(rig.color_at(10, 200), RED);

    // It makes room for a panel, or an on-screen keyboard, and grows back.
    let panel = Client::start_as(&rig.app, 0x0012_3456, Kind::Panel);
    rig.until("less room", |rig| {
        dialog.size() == (500, 324) && place_of(rig, GREEN) == [50, 549, 58, 381]
    });
    drop(panel);
    rig.until("more room", |rig| {
        dialog.size() == (500, 390) && place_of(rig, GREEN) == [50, 549, 10, 399]
    });

    // Without its window, it is over the next one.
    drop(red);
    rig.until("the other window", |rig| rig.color_at(10, 200) == BLUE);
    assert_eq!(rig.color_at(300, 200), GREEN);
}

#[test]
fn windows_float_if_they_say_so_or_the_user_does() {
    let mut rig = Rig::new(1);
    // On the empty screen as well, and then over what opens there.
    let modal = open_dialog(&mut rig, GREEN, Dialog::Modal);
    assert_eq!(rig.color_at(100, 200), BACKGROUND);
    let red = Client::start(&rig.app, RED);
    rig.until("a window below", |rig| {
        rig.color_at(100, 200) == RED && !rig.app.is_moving()
    });
    assert_eq!(rig.color_at(300, 200), GREEN);
    drop(modal);
    rig.until("only the window", |rig| rig.all(RED) && red.focused());

    // This one says nothing, so it goes on the strip.
    let mut plain = Client::start_as(&rig.app, BLUE, Kind::Dialog(Dialog::Named));
    rig.until("a normal window", |rig| rig.all(BLUE));
    for _ in 0..2 {
        rig.command(Command::Float);
        rig.until("it to float", |rig| {
            rig.color_at(100, 200) == RED && place_of(rig, BLUE) == [200, 399, 150, 249]
        });
        rig.settle();
        assert!(plain.focused());
        rig.command(Command::Float);
        rig.until("it to stop", |rig| rig.all(BLUE) && plain.focused());
        rig.settle();
    }
    plain.kill();
    rig.until("only the window again", |rig| rig.all(RED));

    rig.app.config.floating_apps = vec!["org.example.app".into()];
    open_dialog(&mut rig, BLUE, Dialog::Named);
}

#[test]
fn overview_shows_dialogs_over_their_window() {
    let colors = [RED, GREEN, BLUE];
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let dialog = open_dialog(&mut rig, GREEN, Dialog::Fixed);
    let blue = rig.open(BLUE);
    open_overview(&mut rig);
    // There is room for buttons below, so the middle of the windows is above that of the screen.
    let row = HEIGHT / 2 - 30;
    // Go back by one, so that the whole dialog shows.
    rig.app.overview.step(-1.0);
    rig.app.needs_redraw = true;
    rig.settle();
    assert_eq!(windows_on(&mut rig, row, &colors), [RED, GREEN, RED, BLUE]);
    let [left, right, top, bottom] = place_of(&mut rig, GREEN);
    let (width, height) = (right - left, bottom - top);
    assert!(
        width < 130 && (width - 2 * height).abs() < 4,
        "{width} {height}"
    );
    assert!(!blue.focused());

    rig.down(0, f64::from(left + 5), f64::from(top + 5));
    rig.up(0);
    rig.until("the dialog", |rig| {
        dialog.focused() && !rig.app.overview.is_showing()
    });
    rig.settle();
    assert_eq!(place_of(&mut rig, GREEN), [200, 399, 150, 249]);
}

#[test]
fn dialogs_open_and_close_gently() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    rig.animate(
        "[animations.window-open]
        style = 'fade'
        duration = 400
        [animations.window-close]
        style = 'fade'
        duration = 400",
    );
    let mut dialog = Client::start_as(&rig.app, BLUE, Kind::Dialog(Dialog::Fixed));
    let mut steps = Vec::new();
    rig.until("the dialog", |rig| {
        steps.push(mix(rig.color_at(300, 200))[2]);
        steps.last() == Some(&100)
    });
    assert!(steps.is_sorted());
    assert!(steps.iter().any(|part| (30..70).contains(part)));
    dialog.kill();
    steps.clear();
    rig.until("it to go", |rig| {
        steps.push(mix(rig.color_at(300, 200))[2]);
        rig.all(RED) && !rig.app.is_moving()
    });
    assert!(steps.is_sorted_by(|a, b| a >= b));
    assert!(steps.iter().any(|part| (30..70).contains(part)));
}

/// What a program is offered: the number, name and version of each protocol.
#[derive(Default)]
struct Offers(Vec<(u32, String, u32)>);

impl Dispatch<wl_registry::WlRegistry, ()> for Offers {
    fn event(
        offers: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            offers.0.push((name, interface, version));
        }
    }
}

delegate_noop!(Offers: WpSecurityContextManagerV1);
delegate_noop!(Offers: WpSecurityContextV1);
delegate_noop!(Offers: ZwlrScreencopyManagerV1);

/// Connect a program that looks at what it is offered and then does something.
fn with_offers<T: Send + 'static>(
    rig: &mut Rig,
    stream: UnixStream,
    then: impl FnOnce(&wl_registry::WlRegistry, &QueueHandle<Offers>, Offers) -> T + Send + 'static,
) -> (T, bool) {
    let program = std::thread::spawn(move || {
        let connection = Connection::from_socket(stream).unwrap();
        let mut queue = connection.new_event_queue();
        let registry = connection.display().get_registry(&queue.handle(), ());
        let mut offers = Offers::default();
        queue.roundtrip(&mut offers).unwrap();
        let result = then(&registry, &queue.handle(), offers);
        (result, queue.roundtrip(&mut Offers::default()).is_ok())
    });
    rig.until("a program to end", |_| program.is_finished());
    program.join().unwrap()
}

/// Have programs that connect to the returned socket count as sandboxed, as Flatpak does,
/// until the other end of the pipe closes.
fn sandbox(rig: &mut Rig, dir: &Path) -> (PathBuf, std::io::PipeReader) {
    let socket = dir.join("sandbox");
    let listener = UnixListener::bind(&socket).unwrap();
    let (keep, close) = std::io::pipe().unwrap();
    let own = runtime_dir().join(&rig.app.socket_name);
    let (_, fine) = with_offers(
        rig,
        UnixStream::connect(&own).unwrap(),
        move |registry, qh, offers| {
            let (name, ..) = offers.0.iter().find(|o| o.1.contains("security")).unwrap();
            let manager: WpSecurityContextManagerV1 = registry.bind(*name, 1, qh, ());
            let context = manager.create_listener(listener.as_fd(), close.as_fd(), qh, ());
            context.set_sandbox_engine("org.flatpak".into());
            context.set_app_id("org.example.App".into());
            context.commit();
        },
    );
    assert!(fine);
    (socket, keep)
}

#[test]
fn sandboxed_apps_are_not_offered_what_could_get_them_out() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let own = runtime_dir().join(&rig.app.socket_name);
    let (all, _) = with_offers(
        &mut rig,
        UnixStream::connect(&own).unwrap(),
        |_, _, offers| offers.0,
    );
    let (socket, _keep) = sandbox(&mut rig, dir.path());
    let (few, _) = with_offers(
        &mut rig,
        UnixStream::connect(&socket).unwrap(),
        |_, _, offers| offers.0,
    );

    let mut hidden: Vec<_> = all.iter().filter(|o| !few.contains(o)).collect();
    hidden.sort_by_key(|offer| &offer.1);
    let names: Vec<_> = hidden.iter().map(|offer| offer.1.as_str()).collect();
    // A new protocol has to be put on one of these lists.
    assert_eq!(
        names,
        [
            "ext_data_control_manager_v1",
            "ext_foreign_toplevel_image_capture_source_manager_v1",
            "ext_foreign_toplevel_list_v1",
            "ext_image_copy_capture_manager_v1",
            "ext_output_image_capture_source_manager_v1",
            "ext_session_lock_manager_v1",
            "ext_workspace_manager_v1",
            "tapwm_bar_manager_v1",
            "tapwm_lock_v1",
            "wp_security_context_manager_v1",
            "zwlr_data_control_manager_v1",
            "zwlr_foreign_toplevel_manager_v1",
            "zwlr_gamma_control_manager_v1",
            "zwlr_layer_shell_v1",
            "zwlr_output_manager_v1",
            "zwlr_output_power_manager_v1",
            "zwlr_screencopy_manager_v1",
            "zwp_input_method_manager_v2",
            "zwp_virtual_keyboard_manager_v1",
        ]
    );
    let mut names: Vec<_> = few.iter().map(|offer| offer.1.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "ext_background_effect_manager_v1",
            "ext_idle_notifier_v1",
            "wl_compositor",
            "wl_data_device_manager",
            "wl_output",
            "wl_seat",
            "wl_shm",
            "wl_subcompositor",
            "wp_cursor_shape_manager_v1",
            "wp_fractional_scale_manager_v1",
            "wp_viewporter",
            "xdg_activation_v1",
            "xdg_wm_base",
            "xdg_wm_dialog_v1",
            "xx_pip_shell_v1",
            "zwp_idle_inhibit_manager_v1",
            "zwp_primary_selection_device_manager_v1",
            "zwp_text_input_manager_v3",
            "zxdg_decoration_manager_v1",
            "zxdg_exporter_v1",
            "zxdg_exporter_v2",
            "zxdg_importer_v1",
            "zxdg_importer_v2",
            "zxdg_output_manager_v1",
        ]
    );

    // Guessing the number of one does not help.
    let screenshots = hidden
        .iter()
        .find(|o| o.1.contains("screencopy"))
        .unwrap()
        .0;
    let (_, fine) = with_offers(
        &mut rig,
        UnixStream::connect(&socket).unwrap(),
        move |registry, qh, _| {
            let _: ZwlrScreencopyManagerV1 = registry.bind(screenshots, 1, qh, ());
        },
    );
    assert!(!fine);
}

#[test]
fn sandboxed_apps_open_windows_as_usual() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let (socket, keep) = sandbox(&mut rig, dir.path());
    let _red = Client::connect(&socket, RED, Kind::Window);
    rig.until("the window", |rig| rig.all(RED));

    // The sandbox ends. What is connected stays.
    drop(keep);
    rig.settle();
    assert!(UnixStream::connect(&socket).is_err());
    assert!(rig.all(RED));
}

#[test]
fn a_broken_socket_for_a_sandbox_is_survived() {
    let mut rig = Rig::new(1);
    let own = runtime_dir().join(&rig.app.socket_name);
    let (_, _) = with_offers(
        &mut rig,
        UnixStream::connect(&own).unwrap(),
        |registry, qh, offers| {
            let (name, ..) = offers.0.iter().find(|o| o.1.contains("security")).unwrap();
            let manager: WpSecurityContextManagerV1 = registry.bind(*name, 1, qh, ());
            // Nothing can be accepted from a socket that is connected.
            let (socket, _other) = UnixStream::pair().unwrap();
            let (_keep, close) = std::io::pipe().unwrap();
            let context = manager.create_listener(socket.as_fd(), close.as_fd(), qh, ());
            context.commit();
        },
    );
    let _red = rig.open(RED);
}

/// Takes all keys for itself, as an input method can.
struct KeyThief(Arc<Mutex<usize>>);

impl KeyboardGrab<App> for KeyThief {
    fn input(
        &mut self,
        _: &mut App,
        _: &mut KeyboardInnerHandle<'_, App>,
        _: Keycode,
        _: KeyState,
        _: Option<ModifiersState>,
        _: Serial,
        _: u32,
    ) {
        *self.0.lock().unwrap() += 1;
    }

    fn set_focus(
        &mut self,
        app: &mut App,
        keyboard: &mut KeyboardInnerHandle<'_, App>,
        focus: Option<<App as SeatHandler>::KeyboardFocus>,
        serial: Serial,
    ) {
        keyboard.set_focus(app, focus, serial);
    }

    fn start_data(&self) -> &KeyboardGrabStartData<App> {
        &KeyboardGrabStartData { focus: None }
    }

    fn unset(&mut self, _: &mut App) {}
}

#[test]
fn nothing_gets_between_the_keyboard_and_the_lock_screen() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let stolen = Arc::new(Mutex::new(0));
    let press = |rig: &mut Rig| {
        let keyboard = rig.app.keyboard.clone();
        let thief = KeyThief(stolen.clone());
        keyboard.set_grab(&mut rig.app, thief, SERIAL_COUNTER.next_serial());
        // No other events are handled before the key, so nothing has tidied up yet.
        rig.app.key(Keycode::new(38), KeyState::Pressed, 0);
        rig.app.key(Keycode::new(38), KeyState::Released, 0);
    };
    press(&mut rig);
    assert_eq!(*stolen.lock().unwrap(), 2);

    let locker = lock(&mut rig);
    press(&mut rig);
    rig.until("the keys", |_| locker.log.lock().unwrap().keys.len() == 2);
    assert_eq!(*stolen.lock().unwrap(), 2);
}

#[test]
fn programs_get_only_the_features_in_the_list() {
    let mut rig = Rig::new(1);
    let own = runtime_dir().join(&rig.app.socket_name);
    let names = |rig: &mut Rig, stream| {
        let (offers, _) = with_offers(rig, stream, |_, _, offers| offers.0);
        offers.into_iter().map(|offer| offer.1).collect::<Vec<_>>()
    };
    let connect = || UnixStream::connect(&own).unwrap();
    let all = names(&mut rig, connect());
    // The list does not mention the program that runs these tests.
    rig.app.limits = Limits::parse("").0;
    let few = names(&mut rig, connect());
    assert!(few.contains(&"wp_security_context_manager_v1".into()));

    let mut left: Vec<_> = all.iter().filter(|name| !few.contains(name)).collect();
    let layers = "zwlr_layer_shell_v1";
    for (feature, expected) in [
        (Feature::Panels, &[layers][..]),
        (
            Feature::Windows,
            &[
                "ext_foreign_toplevel_list_v1",
                "ext_workspace_manager_v1",
                "zwlr_foreign_toplevel_manager_v1",
            ],
        ),
        (
            Feature::Screenshots,
            &[
                "ext_foreign_toplevel_image_capture_source_manager_v1",
                "ext_image_copy_capture_manager_v1",
                "ext_output_image_capture_source_manager_v1",
                "zwlr_screencopy_manager_v1",
            ],
        ),
        (
            Feature::Clipboard,
            &[
                "ext_data_control_manager_v1",
                "zwlr_data_control_manager_v1",
            ],
        ),
        (Feature::Typing, &["zwp_virtual_keyboard_manager_v1"]),
        (Feature::InputMethod, &["zwp_input_method_manager_v2"]),
        (
            Feature::Lock,
            &["ext_session_lock_manager_v1", "tapwm_lock_v1"],
        ),
        (
            Feature::Display,
            &[
                "zwlr_gamma_control_manager_v1",
                "zwlr_output_manager_v1",
                "zwlr_output_power_manager_v1",
            ],
        ),
    ] {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let state = Connected::new(Access::Only(vec![feature]));
        rig.app.add_client(theirs, Arc::new(state));
        let mut more = names(&mut rig, ours);
        more.retain(|name| !few.contains(name));
        more.sort_unstable();
        assert_eq!(more, expected);
        left.retain(|name| !more.contains(name));
    }
    // A bar that moves windows needs two of them.
    assert_eq!(left, ["tapwm_bar_manager_v1"]);
    let (ours, theirs) = UnixStream::pair().unwrap();
    let both = Access::Only(vec![Feature::Panels, Feature::Windows]);
    rig.app.add_client(theirs, Arc::new(Connected::new(both)));
    assert!(names(&mut rig, ours).contains(left[0]));
}

#[test]
fn without_a_program_that_may_lock_the_screen_unlocks_again() {
    let mut rig = Rig::new(1);
    // They can be installed where this runs.
    let deny = |name| {
        let dirs = ["/usr/bin", "/usr/local/bin"];
        dirs.map(|dir| format!("[[program]]\npath = '{dir}/{name}'\nmay = []\n"))
    };
    let list = ["swaylock", "tap-lock"].map(deny).concat().concat();
    rig.app.limits = Limits::parse(&list).0;
    rig.app.config.lock_command = "true".into();
    rig.app.lock.fallback = "true".into();
    rig.app.lock_now();
    assert!(rig.app.lock.is_locked());
    rig.until("unlocking", |rig| !rig.app.lock.is_locked());
}

fn dialog_at(rig: &mut Rig, wanted: [i32; 4]) {
    rig.until("the dialog to be there", |rig| {
        place_of(rig, GREEN) == wanted
    });
}

#[test]
fn floating_windows_can_be_dragged_by_their_handle() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let dialog = open_dialog(&mut rig, GREEN, Dialog::Fixed);
    rig.down(0, 100.0, 200.0);
    rig.up(0);
    rig.until("the window below", |_| red.focused());

    // Just above the dialog, which gets the keyboard but not the touch.
    rig.down(0, 310.0, 141.0);
    rig.motion(0, 340.0, 161.0);
    dialog_at(&mut rig, [230, 429, 170, 269]);
    rig.until("the dialog", |_| dialog.focused());
    // It stops at the edges and leaves room for its handle.
    rig.motion(0, 600.0, 0.0);
    dialog_at(&mut rig, [400, 599, 16, 115]);
    rig.motion(0, 300.0, 391.0);
    rig.up(0);
    dialog_at(&mut rig, [190, 389, 300, 399]);
    rig.motion(0, 100.0, 100.0);
    rig.settle();
    dialog_at(&mut rig, [190, 389, 300, 399]);
    rig.settle();
    assert_eq!(dialog.events(), Vec::<String>::new());
    assert_eq!(red.events(), ["down 0 100 200", "up 0"]);

    // It moves out of the way of an on-screen keyboard, and back.
    start_tapboard(&mut rig);
    rig.until("room for the keyboard", |rig| {
        let bottom = place_of(rig, GREEN)[3];
        rig.app.usable.size.h < HEIGHT && bottom == rig.app.usable.size.h - 1
    });

    // Three fingers take over.
    let y = f64::from(place_of(&mut rig, GREEN)[2]) - 9.0;
    rig.down(0, 290.0, y);
    rig.motion(0, 300.0, y);
    rig.down(1, 350.0, y);
    rig.down(2, 400.0, y);
    rig.settle();
    let before = place_of(&mut rig, GREEN);
    assert_eq!(before[0], 200);
    rig.lift();
    rig.settle();
    dialog_at(&mut rig, before);
}

#[test]
fn apps_can_have_their_dialogs_dragged_by_the_title_bar() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let dialog = open_dialog(&mut rig, GREEN, Dialog::TitleBar);
    rig.down(0, 250.0, 160.0);
    rig.motion(0, 255.0, 160.0);
    rig.until("the app to let go", |_| {
        dialog.events().contains(&"cancel".to_string())
    });
    // It catches up with the finger.
    dialog_at(&mut rig, [205, 404, 150, 249]);
    rig.motion(0, 200.0, 210.0);
    dialog_at(&mut rig, [150, 349, 200, 299]);
    rig.up(0);
    rig.settle();
    assert_eq!(dialog.events().last().unwrap(), "cancel");

    // A request without a touch does nothing, and the next touch is the app's again.
    dialog.run(|client, _| {
        let toplevel = client.toplevel.as_ref().unwrap();
        toplevel._move(client.seat.as_ref().unwrap(), client.touch_serial);
    });
    rig.settle();
    rig.down(0, 160.0, 210.0);
    rig.up(0);
    rig.settle();
    assert!(dialog
        .events()
        .ends_with(&["down 0 10 10".into(), "up 0".into()]));
    dialog_at(&mut rig, [150, 349, 200, 299]);
}

// ---- Monitors ----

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

#[test]
fn each_monitor_has_its_own_windows() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let monitor = rig.plug("A");
    rig.until("the monitor", |rig| rig.colors_of(monitor) == [BACKGROUND]);
    assert_eq!(rig.colors(), [GREEN]);

    // With the keyboard, a window goes there and takes the focus along.
    rig.command(Command::MoveToMonitor);
    rig.until("the window to move", |rig| {
        rig.colors_of(monitor) == [GREEN] && rig.colors() == [RED] && green.focused()
    });
    assert_eq!(green.size(), MONITOR);
    // New windows open where the focus is.
    let blue = Client::start(&rig.app, BLUE);
    rig.until("the new window", |rig| rig.colors_of(monitor) == [BLUE]);
    rig.until("focus", |_| blue.focused());
    assert_eq!(rig.colors(), [RED]);
    // Each strip moves by itself.
    rig.command(Command::FocusLeft);
    rig.until("the one before", |rig| rig.colors_of(monitor) == [GREEN]);
    assert_eq!(rig.colors(), [RED]);

    // The focus follows a touch, or a key.
    rig.tap((100.0, 100.0));
    rig.until("focus", |_| red.focused() && !green.focused());
    rig.command(Command::NextMonitor);
    rig.until("focus", |_| green.focused() && !red.focused());
    rig.command(Command::NextMonitor);
    rig.until("focus", |_| red.focused());

    // Taskbars know all windows, and can go to any of them.
    let taskbar = Client::start_as(&rig.app, 0, Kind::Taskbar);
    rig.until("the list", |_| taskbar.windows().len() == 3);
    taskbar.log.lock().unwrap().switch_to = Some(format!("{BLUE:06x}"));
    rig.until("the chosen window", |rig| {
        rig.colors_of(monitor) == [BLUE] && blue.focused()
    });
    assert_eq!(rig.colors(), [RED]);

    // One of two windows that share a screen can go alone.
    rig.command(Command::Split);
    rig.until("both", |rig| rig.colors_of(monitor).len() >= 2);
    rig.command(Command::MoveToMonitor);
    rig.until("the window to move", |rig| {
        rig.colors() == [BLUE] && rig.colors_of(monitor) == [GREEN] && blue.focused()
    });
}

#[test]
fn windows_can_be_dragged_to_a_monitor_and_back() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let monitor = rig.plug("A");
    rig.settle();
    open_overview(&mut rig);
    // The monitor has a part at the right, where it is.
    let zone = (f64::from(WIDTH) * 0.88, f64::from(HEIGHT) / 2.0);
    let from = middle_of(&mut rig, GREEN);
    rig.down(0, from.0, from.1);
    // Sideways would slide the row, so down at first.
    drag(&mut rig, from, (from.0, from.1 + 40.0));
    drag(&mut rig, (from.0, from.1 + 40.0), zone);
    rig.settle();
    // Nothing happens before the finger lets go.
    assert_eq!(rig.colors_of(monitor), [BACKGROUND]);
    rig.up(0);
    rig.until("the window to move", |rig| {
        rig.colors_of(monitor) == [GREEN]
    });
    rig.settle();
    assert_eq!(green.size(), MONITOR);
    assert!(rig.app.overview.is_open());
    // It shows there now, in the shape that it has on the monitor.
    let [left, right, top, bottom] = place_of(&mut rig, GREEN);
    assert!(left > WIDTH * 3 / 4, "{left}");
    assert!((right - left) > 2 * (bottom - top));

    // It can be pulled back the same way.
    let (from, to) = (middle_of(&mut rig, GREEN), middle_of(&mut rig, RED));
    rig.down(0, from.0, from.1);
    drag(&mut rig, from, to);
    rig.up(0);
    rig.until("the window to come back", |rig| {
        rig.colors_of(monitor) == [BACKGROUND]
    });
    rig.settle();
    assert!(place_of(&mut rig, GREEN)[1] < WIDTH * 3 / 4);

    // A tap on one that is there goes to it.
    let from = middle_of(&mut rig, RED);
    rig.down(0, from.0, from.1);
    // Sideways would slide the row, so down at first.
    drag(&mut rig, from, (from.0, from.1 + 40.0));
    drag(&mut rig, (from.0, from.1 + 40.0), zone);
    rig.up(0);
    rig.settle();
    let at = middle_of(&mut rig, RED);
    rig.tap(at);
    rig.until("the window on the monitor", |rig| {
        red.focused() && !rig.app.overview.is_showing()
    });
    assert_eq!(rig.colors_of(monitor), [RED]);
    rig.until("the tablet", |rig| rig.all(GREEN));

    // So does one beside them.
    open_overview(&mut rig);
    rig.until("the tablet", |_| !red.focused());
    rig.tap((zone.0, f64::from(HEIGHT) - 30.0));
    rig.until("the monitor", |_| red.focused());
}

#[test]
fn the_mouse_goes_from_one_monitor_to_the_other() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.settle();
    rig.command(Command::NextMonitor);
    let green = Client::start(&rig.app, GREEN);
    rig.until("the second window", |rig| {
        rig.colors_of(monitor) == [GREEN] && green.focused()
    });

    // It stops at the outer edges.
    rig.mouse_to(300.0, 200.0);
    rig.mouse_by(-1000.0, 0.0);
    assert_eq!(rig.app.pointer.current_location().x, 0.0);
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("the first window", |_| red.focused());
    // Moving over does not change the focus yet, but a click does.
    rig.mouse_to(700.0, 200.0);
    rig.settle();
    assert!(red.focused());
    let under = rig.app.pointer.current_focus();
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("the second window", |_| green.focused());
    let window = rig.app.strip.focused().and_then(|w| w.wl_surface());
    assert_eq!(under, window.map(|surface| surface.into_owned()));
    rig.mouse_by(5000.0, 0.0);
    assert_eq!(rig.app.pointer.current_location().x, 1499.0);

    // In the overview, a window can be dragged across the edge.
    rig.mouse_to(300.0, 200.0);
    open_overview(&mut rig);
    let (x, y) = middle_of(&mut rig, RED);
    rig.mouse_to(x, y);
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_to(x, y + 30.0);
    rig.mouse_to(900.0, 200.0);
    rig.mouse_button(ButtonState::Released);
    rig.until("the window to move", |rig| {
        let monitor = rig.app.monitor_ids()[1];
        rig.app.on(monitor, |app| app.strip.items().count()) == Some(2)
    });
}

#[test]
fn windows_return_when_a_monitor_does() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.command(Command::NextMonitor);
    let green = Client::start(&rig.app, GREEN);
    rig.until("the first window", |rig| rig.colors_of(monitor) == [GREEN]);
    let blue = Client::start(&rig.app, BLUE);
    rig.until("the second window", |rig| {
        rig.colors_of(monitor) == [BLUE] && blue.focused()
    });
    let dialog = Client::start_as(&rig.app, 0x123456, Kind::Dialog(Dialog::Fixed));
    rig.until("the dialog", |rig| {
        rig.colors_of(monitor).contains(&0x123456) && dialog.focused()
    });

    // Without it, nothing is lost, and the same window has the focus.
    rig.mouse_to(700.0, 200.0);
    backend::headless::disconnect(&mut rig.app, monitor);
    rig.until("the windows on the tablet", |rig| {
        rig.colors().contains(&0x123456) && dialog.focused()
    });
    assert_eq!(blue.size(), (WIDTH, HEIGHT));
    assert_eq!(rig.app.strip.items().count(), 3);
    assert_eq!(rig.app.pointer.current_location(), (300.0, 200.0).into());

    // Another monitor gets none of them.
    let other = rig.plug("B");
    rig.settle();
    assert_eq!(rig.colors_of(other), [BACKGROUND]);
    backend::headless::disconnect(&mut rig.app, other);
    // One of them closes meanwhile.
    drop(green);
    rig.until("it to close", |rig| rig.app.strip.items().count() == 2);
    let monitor = rig.plug("A");
    // This hides the mouse pointer, which would be in the middle.
    rig.tap((100.0, 100.0));
    rig.until("the windows to return", |rig| {
        rig.colors_of(monitor).contains(&0x123456) && rig.colors() == [RED]
    });
    assert_eq!(blue.size(), MONITOR);
    rig.until("focus", |_| red.focused());

    // The last screen stays, even if it says that it is gone.
    backend::headless::disconnect(&mut rig.app, monitor);
    let tablet = rig.app.tablet;
    backend::headless::disconnect(&mut rig.app, tablet);
    rig.settle();
    assert_eq!(rig.app.monitor_ids(), [tablet]);
}

#[test]
fn monitors_can_mirror_the_tablet() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.settle();
    rig.command(Command::MoveToMonitor);
    rig.until("the window to move", |rig| rig.colors_of(monitor) == [RED]);

    rig.command(Command::Mirror);
    // The tablet has another shape, so there is black at the sides.
    let mirrored = |color| [0, color, 0];
    rig.until("the picture on both", |rig| {
        rig.colors() == [RED] && rig.colors_of(monitor) == mirrored(RED)
    });
    assert_eq!(red.size(), (WIDTH, HEIGHT));
    // It is as high as the monitor and in the middle.
    let row = &rig.pixels_of(monitor)[..MONITOR.0 as usize];
    let red_ones = row.iter().filter(|c| **c == RED).count();
    assert!((448..=450).contains(&red_ones), "{red_ones}");
    assert_eq!((row[224], row[226]), (0, RED));

    // It follows, and there is nowhere to move windows to.
    let green = rig.open(GREEN);
    rig.until("the new window", |rig| {
        rig.colors_of(monitor) == mirrored(GREEN)
    });
    rig.command(Command::MoveToMonitor);
    rig.command(Command::NextMonitor);
    rig.settle();
    assert_eq!(rig.colors(), [GREEN]);
    assert!(green.focused());
    let locker = lock(&mut rig);
    rig.until("the lock screen on both", |rig| {
        rig.colors_of(monitor) == mirrored(BLUE)
    });
    unlock(&locker);
    rig.until("the window", |rig| rig.all(GREEN));

    // The window that was there goes back.
    rig.command(Command::Mirror);
    rig.until("the monitor's own window", |rig| {
        rig.colors_of(monitor) == [RED] && rig.colors() == [GREEN]
    });
    assert_eq!(red.size(), MONITOR);

    rig.command(Command::Mirror);
    backend::headless::disconnect(&mut rig.app, monitor);
    let monitor = rig.plug("A");
    rig.until("the mirror after plugging it in again", |rig| {
        rig.colors_of(monitor) == mirrored(GREEN)
    });
}

#[test]
fn monitor_settings_apply_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut rig = Rig::new(1);
    std::fs::write(&path, "[monitors]\nscale = 1.5\nposition = 'left'").unwrap();
    rig.app.watch_config(path.clone());
    let _red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.command(Command::NextMonitor);
    let green = Client::start(&rig.app, GREEN);
    rig.until("the window", |_| green.size() == (600, 200));
    rig.mouse_to(-100.0, 200.0);
    assert_eq!(rig.app.pointer_on, monitor);

    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&path, "[monitors]\nscale = 1.0\nposition = 'above'").unwrap();
    rig.until("the new size", |_| green.size() == MONITOR);
    // It is still on the monitor.
    let at = rig.app.pointer.current_location();
    assert!(at.y < 0.0, "{at:?}");

    std::fs::write(&path, "[monitors]\nmode = 'mirror'").unwrap();
    // This also hides the mouse pointer.
    rig.until("the setting", |rig| !rig.app.mirrors.is_empty());
    rig.tap((100.0, 100.0));
    rig.until("the mirror", |rig| {
        rig.colors_of(monitor) == [0, GREEN, 0] && green.size() == (WIDTH, HEIGHT)
    });
}

#[test]
fn the_lock_screen_covers_every_monitor() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.command(Command::NextMonitor);
    let green = Client::start(&rig.app, GREEN);
    rig.until("the windows", |rig| rig.colors_of(monitor) == [GREEN]);

    let locker = Client::start_as(&rig.app, BLUE, Kind::Locker);
    rig.until("the lock", |_| locker.events() == ["locked"]);
    // Nothing may show anywhere once the program was told so.
    assert!(rig.all(BLUE));
    assert_eq!(rig.colors_of(monitor), [BLUE]);
    rig.until("focus", |_| locker.focused() && !green.focused());
    rig.command(Command::MoveToMonitor);
    rig.command(Command::Mirror);
    rig.tap((100.0, 100.0));
    rig.settle();
    assert_eq!(rig.colors_of(monitor), [BLUE]);

    // The lock program does not know about this one yet.
    let other = rig.plug("B");
    rig.settle();
    assert_eq!(rig.colors_of(other), [BACKGROUND]);
    // Taking a monitor away does not unlock the rest.
    backend::headless::disconnect(&mut rig.app, monitor);
    rig.settle();
    assert!(rig.all(BLUE));
    assert_eq!(rig.colors_of(other), [BACKGROUND]);

    unlock(&locker);
    rig.until("the windows", |rig| rig.all(GREEN));
    rig.until("the monitor", |rig| rig.colors_of(other) == [BACKGROUND]);
}

#[test]
fn the_on_screen_keyboard_types_into_windows_on_a_monitor() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, own_tapboard()).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    let red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.settle();
    rig.command(Command::NextMonitor);
    let green = Client::start(&rig.app, GREEN);
    rig.until("the window", |rig| {
        rig.colors_of(monitor) == [GREEN] && green.focused()
    });
    // The one in use is the monitor, but the keyboard is where it can be touched.
    let before = green.size();
    rig.app.toggle_on_screen_keyboard();
    rig.until("the keyboard", shows_tapboard);
    let at = key(&tapboard::config::Config::default(), "a");
    rig.tap(at);
    rig.until("the typing", |_| {
        green.log.lock().unwrap().keys == ["0 +30", "0 -30"]
    });
    assert!(green.focused() && !red.focused());
    assert_eq!(green.size(), before);
    assert_eq!(red.log.lock().unwrap().keys, Vec::<String>::new());
}

#[test]
fn panels_and_dialogs_open_on_the_right_monitor() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.settle();
    rig.command(Command::NextMonitor);
    let _green = Client::start(&rig.app, GREEN);
    rig.until("the window", |rig| rig.colors_of(monitor) == [GREEN]);

    // One that does not say where it belongs goes to the screen in use.
    let panel = Client::start_as(&rig.app, BLUE, Kind::Panel);
    rig.until("the panel", |rig| rig.pixels_of(monitor)[0] == BLUE);
    assert!(rig.all(RED));
    assert_eq!(panel.size(), (MONITOR.0, 40));
    // It is closed together with the monitor.
    let indicators = Client::start_as(&rig.app, 0, Kind::Indicators);
    rig.until("the workspaces of both", |_| {
        indicators.events().last().is_some_and(|e| e == "1* 1*")
    });
    backend::headless::disconnect(&mut rig.app, monitor);
    rig.until("the panel to go", |_| panel.events() == ["closed"]);
    rig.until("the workspaces of the tablet", |_| {
        indicators.events().last().is_some_and(|e| e == "1 2*")
    });
    assert_eq!(red.size(), (WIDTH, HEIGHT));
}

#[test]
fn picture_in_picture_can_be_on_a_monitor() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let monitor = rig.plug("A");
    let pip = open_pip(&mut rig, GREEN);
    pip_at(&mut rig, BOTTOM_RIGHT);
    let corner = |rig: &mut Rig| rig.pixels_of(monitor)[(270 * MONITOR.0 + 870) as usize];
    assert_eq!(corner(&mut rig), BACKGROUND);

    // The same key as for windows moves it once it has the keyboard.
    rig.tap((450.0, 330.0));
    rig.until("focus", |_| pip.focused());
    rig.command(Command::MoveToMonitor);
    rig.until("it to move", |rig| corner(rig) == GREEN && rig.all(RED));
    rig.settle();
    assert!(pip.focused());

    // It has the same corners there.
    rig.command(Command::PictureInPicture);
    rig.until("the next corner", |rig| {
        rig.pixels_of(monitor)[(270 * MONITOR.0 + 30) as usize] == GREEN
    });
    rig.settle();

    // Without the monitor, it is on the tablet again.
    backend::headless::disconnect(&mut rig.app, monitor);
    rig.until("it to come back", |rig| {
        rig.settle();
        place_of(rig, GREEN) == BOTTOM_RIGHT
    });
    // One that opens goes to the screen in use.
    drop(pip);
    let monitor = rig.plug("A");
    rig.command(Command::NextMonitor);
    let _blue = Client::start_as(&rig.app, BLUE, Kind::Pip);
    rig.until("the new one", |rig| {
        rig.pixels_of(monitor)[(270 * MONITOR.0 + 870) as usize] == BLUE
    });
}

/// Which part of a monitor has this colour, as for `place_of`.
fn place_on(rig: &mut Rig, monitor: MonitorId, color: u32) -> [i32; 4] {
    let pixels = rig.pixels_of(monitor);
    let mut place = [i32::MAX, -1, i32::MAX, -1];
    for (index, _) in pixels.iter().enumerate().filter(|(_, c)| **c == color) {
        let (x, y) = (index as i32 % MONITOR.0, index as i32 / MONITOR.0);
        place = [
            place[0].min(x),
            place[1].max(x),
            place[2].min(y),
            place[3].max(y),
        ];
    }
    place
}

#[test]
fn picture_in_picture_stays_on_its_monitor() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.settle();
    rig.command(Command::NextMonitor);
    let pip = Client::start_as(&rig.app, GREEN, Kind::Pip);
    // It opens on the screen in use, in the corner of that one.
    let corner = [684, 883, 184, 283];
    rig.until("the video", |rig| place_on(rig, monitor, GREEN) == corner);
    assert!(rig.all(RED));
    assert_eq!(pip.events(), ["at most 868x268"]);

    // It keeps running and stays there when the tablet is used.
    rig.tap((100.0, 100.0));
    rig.until("focus", |_| red.focused());
    rig.settle();
    assert_eq!(place_on(&mut rig, monitor, GREEN), corner);

    // The mouse drags it by its handle, and by the video if its app wants that.
    let at = |x: f64, y: f64| {
        (
            f64::from(WIDTH) + x,
            f64::from(HEIGHT - MONITOR.1) / 2.0 + y,
        )
    };
    let (x, y) = at(784.0, 175.0);
    rig.mouse_to(x, y);
    rig.mouse_button(ButtonState::Pressed);
    let (x, y) = at(150.0, 60.0);
    rig.mouse_to(x, y);
    rig.mouse_button(ButtonState::Released);
    let corner = [16, 215, 16, 115];
    rig.until("the corner", |rig| place_on(rig, monitor, GREEN) == corner);
    let (x, y) = at(100.0, 50.0);
    rig.mouse_to(x, y);
    rig.mouse_button(ButtonState::Pressed);
    rig.settle();
    pip.run(|client, _| {
        let pip = client.pip.as_ref().unwrap();
        pip._move(client.seat.as_ref().unwrap(), 0);
    });
    rig.settle();
    let (x, y) = at(150.0, 70.0);
    rig.mouse_to(x, y);
    let held = [66, 265, 36, 135];
    rig.until("the drag", |rig| place_on(rig, monitor, GREEN) == held);
    rig.mouse_button(ButtonState::Released);
    rig.until("the corner", |rig| place_on(rig, monitor, GREEN) == corner);

    // Once it was clicked, it has the keyboard, and goes to the tablet instead of a window.
    rig.until("focus", |_| pip.focused());
    rig.command(Command::MoveToMonitor);
    rig.until("the video on the tablet", |rig| {
        place_of(rig, GREEN) == BOTTOM_RIGHT && place_on(rig, monitor, GREEN)[1] == -1
    });
    rig.until("focus", |_| pip.focused());
    rig.command(Command::MoveToMonitor);
    // To the corner where the last one was put on that screen.
    rig.until("the way back", |rig| {
        place_on(rig, monitor, GREEN) == corner
    });
    assert!(rig.all(RED));

    // Without the monitor, it goes on playing on the tablet.
    backend::headless::disconnect(&mut rig.app, monitor);
    pip_at(&mut rig, BOTTOM_RIGHT);
    drop(pip);
}

fn open_pip(rig: &mut Rig, color: u32) -> Client {
    let pip = Client::start_as(&rig.app, color, Kind::Pip);
    rig.until("the picture-in-picture window", |rig| {
        place_of(rig, color)[0] >= 0 && !rig.app.is_moving()
    });
    pip
}

fn pip_at(rig: &mut Rig, wanted: [i32; 4]) {
    let start = Instant::now();
    while place_of(rig, GREEN) != wanted {
        let place = place_of(rig, GREEN);
        assert!(
            start.elapsed().as_secs() < 5,
            "{place:?} instead of {wanted:?}"
        );
        rig.step();
    }
}

/// Where one of 200 by 100 pixels goes: the columns, and the rows.
const TOP_LEFT: [i32; 4] = [16, 215, 16, 115];
const TOP_RIGHT: [i32; 4] = [384, 583, 16, 115];
const BOTTOM_RIGHT: [i32; 4] = [384, 583, 284, 383];
const BOTTOM_LEFT: [i32; 4] = [16, 215, 284, 383];

#[test]
fn picture_in_picture_stays_in_its_corner_while_windows_come_and_go() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let mut pip = open_pip(&mut rig, GREEN);
    pip_at(&mut rig, BOTTOM_RIGHT);
    assert_eq!(pip.events(), ["at most 568x368"]);
    // It does not take the keyboard from what you are doing.
    assert!(red.focused() && !pip.focused());
    let taskbar = Client::start_as(&rig.app, 0, Kind::Taskbar);
    rig.until("the list", |_| !taskbar.windows().is_empty());
    assert_eq!(taskbar.windows().len(), 1);

    // Unlike a dialog, it does not move along.
    let blue = rig.open(BLUE);
    pip_at(&mut rig, BOTTOM_RIGHT);
    rig.three_finger_drag(300.0);
    pip_at(&mut rig, BOTTOM_RIGHT);
    rig.lift();
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.until("focus", |_| red.focused() && !blue.focused());
    pip_at(&mut rig, BOTTOM_RIGHT);

    // It makes way for the overview, and for the lock screen.
    open_overview(&mut rig);
    assert_eq!(place_of(&mut rig, GREEN)[0], -1);
    rig.command(Command::Overview);
    pip_at(&mut rig, BOTTOM_RIGHT);
    let locker = Client::start_as(&rig.app, BLUE, Kind::Locker);
    rig.until("the lock", |_| locker.events() == ["locked"]);
    assert!(rig.all(BLUE));
    unlock(&locker);
    pip_at(&mut rig, BOTTOM_RIGHT);

    // When its app is gone, so is the video.
    pip.kill();
    rig.until("it to go away", |rig| place_of(rig, GREEN)[0] == -1);
    assert_eq!(rig.colors(), [RED]);
}

#[test]
fn picture_in_picture_can_be_dragged_to_another_corner() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let pip = open_pip(&mut rig, GREEN);

    // By its handle, which its app does not notice.
    rig.down(0, 480.0, 275.0);
    rig.motion(0, 380.0, 200.0);
    pip_at(&mut rig, [284, 483, 209, 308]);
    rig.motion(0, 700.0, 275.0);
    pip_at(&mut rig, [400, 599, 284, 383]);
    rig.motion(0, 200.0, 100.0);
    rig.up(0);
    pip_at(&mut rig, TOP_LEFT);
    assert_eq!(pip.events().len(), 1);

    // By the video itself, when its app asks for that.
    rig.down(0, 100.0, 50.0);
    rig.motion(0, 110.0, 50.0);
    rig.until("the touch", |_| pip.events().len() == 3);
    let drag = |client: &mut ClientState, _: &QueueHandle<ClientState>| {
        let pip = client.pip.as_ref().unwrap();
        // Firefox may give a later one than that of the touch.
        pip._move(client.seat.as_ref().unwrap(), client.touch_serial + 1);
    };
    pip.run(drag);
    pip_at(&mut rig, [26, 225, 16, 115]);
    rig.motion(0, 500.0, 60.0);
    rig.up(0);
    pip_at(&mut rig, TOP_RIGHT);
    rig.settle();
    assert_eq!(pip.events().last().unwrap(), "cancel");
    // Without a finger on it, that does nothing.
    pip.run(drag);
    rig.settle();
    pip_at(&mut rig, TOP_RIGHT);

    // With the keyboard, clockwise.
    for corner in [BOTTOM_RIGHT, BOTTOM_LEFT, TOP_LEFT] {
        rig.command(Command::PictureInPicture);
        pip_at(&mut rig, corner);
    }

    // The next one goes to a free corner, and they change places.
    let _blue = open_pip(&mut rig, BLUE);
    assert_eq!(place_of(&mut rig, BLUE), TOP_RIGHT);
    rig.command(Command::PictureInPicture);
    pip_at(&mut rig, TOP_RIGHT);
    rig.until("the other corner", |rig| place_of(rig, BLUE) == TOP_LEFT);
    rig.down(0, 116.0, 8.0);
    rig.motion(0, 480.0, 60.0);
    rig.up(0);
    rig.until("the way back", |rig| place_of(rig, BLUE) == TOP_RIGHT);
    pip_at(&mut rig, TOP_LEFT);
    assert_eq!(red.events(), Vec::<String>::new());
}

#[test]
fn picture_in_picture_can_be_resized_and_always_fits() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let pip = open_pip(&mut rig, GREEN);
    rig.down(0, 386.0, 286.0);
    rig.until("the touch", |_| pip.events().len() == 2);
    pip.run(|client, _| {
        let (seat, serial) = (client.seat.as_ref().unwrap(), client.touch_serial);
        let pip = client.pip.as_ref().unwrap();
        pip.resize(seat, serial, ResizeEdge::TopLeft);
    });
    rig.until("the app to let go", |_| {
        pip.events().contains(&"cancel".to_string())
    });
    rig.motion(0, 336.0, 286.0);
    pip_at(&mut rig, [334, 583, 259, 383]);
    rig.motion(0, 86.0, 136.0);
    rig.up(0);
    pip_at(&mut rig, [84, 583, 134, 383]);

    // It shrinks when there is less room, and grows back.
    rig.app.resize_output((300, 400).into());
    rig.until("a smaller one", |_| pip.size() == (268, 134));
    rig.app.resize_output((WIDTH, HEIGHT).into());
    pip_at(&mut rig, [84, 583, 134, 383]);
}

#[test]
fn picture_in_picture_can_be_pinched() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let pip = open_pip(&mut rig, GREEN);
    let has = |client: &Client, event: &str| client.events().iter().any(|e| e.starts_with(event));

    // It grows from its corner. The app only hears of the first finger.
    rig.down(0, 434.0, 334.0);
    rig.until("the touch", |_| has(&pip, "down"));
    rig.down(1, 534.0, 334.0);
    rig.until("the app to let go", |_| has(&pip, "cancel"));
    rig.motion(0, 409.0, 334.0);
    rig.motion(1, 559.0, 334.0);
    pip_at(&mut rig, [284, 583, 234, 383]);
    // No smaller than this, which is 68 pixels high.
    rig.motion(0, 480.0, 334.0);
    rig.motion(1, 482.0, 334.0);
    pip_at(&mut rig, [448, 583, 316, 383]);
    rig.motion(0, 384.0, 334.0);
    rig.motion(1, 584.0, 334.0);
    let double = [184, 583, 184, 383];
    pip_at(&mut rig, double);
    rig.up(0);
    // What is left of the pinch does nothing.
    rig.motion(1, 300.0, 100.0);
    rig.up(1);
    rig.settle();
    pip_at(&mut rig, double);
    let downs = pip
        .events()
        .iter()
        .filter(|e| e.starts_with("down"))
        .count();
    assert_eq!(downs, 1);
    rig.until("focus", |_| pip.focused());

    // One finger may be beside it, and be the first.
    assert!(!has(&red, "down"));
    rig.down(0, 160.0, 284.0);
    rig.down(1, 360.0, 284.0);
    rig.motion(0, 260.0, 284.0);
    pip_at(&mut rig, [384, 583, 284, 383]);
    rig.up(1);
    rig.up(0);
    rig.until("the window to let go", |_| has(&red, "cancel"));

    // At the edge of the screen, fingers are held back first.
    rig.down(0, 440.0, 396.0);
    rig.down(1, 520.0, 380.0);
    rig.motion(0, 400.0, 396.0);
    rig.motion(1, 560.0, 380.0);
    rig.until("a larger one", |rig| place_of(rig, GREEN)[0] < 300);
    rig.up(0);
    rig.up(1);

    // Fingers on the window itself are for its app.
    let before = place_of(&mut rig, GREEN);
    rig.down(0, 50.0, 50.0);
    rig.down(1, 90.0, 50.0);
    rig.motion(1, 150.0, 50.0);
    rig.until("the touches", |_| has(&red, "motion 1"));
    rig.up(0);
    rig.up(1);
    assert_eq!(place_of(&mut rig, GREEN), before);
}

#[test]
fn picture_in_picture_takes_the_keyboard_when_touched_and_can_be_closed() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let pip = open_pip(&mut rig, GREEN);
    rig.down(0, 484.0, 334.0);
    rig.up(0);
    rig.until("the keyboard", |_| pip.focused() && !red.focused());
    rig.until("the touch", |_| {
        pip.events()[1..] == ["down 0 100 50", "up 0"]
    });
    rig.down(0, 100.0, 100.0);
    rig.up(0);
    rig.until("the window", |_| red.focused() && !pip.focused());

    // A new window gets the keyboard as usual.
    rig.down(0, 484.0, 334.0);
    rig.up(0);
    rig.until("the keyboard", |_| pip.focused());
    let blue = rig.open(BLUE);
    rig.until("the new window", |_| blue.focused() && !pip.focused());

    rig.down(0, 484.0, 334.0);
    rig.up(0);
    rig.until("the keyboard", |_| pip.focused());
    rig.command(Command::CloseWindow);
    rig.until("it to close", |rig| place_of(rig, GREEN)[0] == -1);
    rig.until("the news", |_| {
        pip.events().last().is_some_and(|event| event == "closed")
    });
    rig.until("the window", |_| blue.focused());
    assert!(!blue.events().contains(&"close".to_string()));

    // The next one works as usual.
    let _green = open_pip(&mut rig, GREEN);
    pip_at(&mut rig, BOTTOM_RIGHT);
}

#[test]
fn picture_in_picture_can_hide_and_come_back() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    rig.animate("[animations.window-close]\nstyle = \"fade\"\nduration = 300\ncurve = \"linear\"");
    let pip = open_pip(&mut rig, GREEN);
    pip.run(|client, _| {
        let surface = client.surface.as_ref().unwrap();
        surface.attach(None, 0, 0);
        surface.commit();
    });
    // It fades, so there is a mix of its color and that of the window.
    rig.until("it to fade", |rig| {
        let [red, green, _] = mix(rig.color_at(484, 334));
        green > 20 && red > 20
    });
    rig.until("it to go away", |rig| {
        rig.color_at(484, 334) == RED && !rig.app.is_moving()
    });
    // This asks for a size once more.
    pip.run(|client, _| client.surface.as_ref().unwrap().commit());
    pip_at(&mut rig, BOTTOM_RIGHT);
    assert!(!pip.events().contains(&"disconnected".to_string()));
}

/// Whether a dot is around this point. Its middle is see-through and its rim is not.
fn dot_at(rig: &mut Rig, x: i32, y: i32, color: u32) -> bool {
    let middle = rig.color_at(x, y);
    let ring = rig.color_at(x + 19, y);
    let outside = rig.color_at(x + 26, y);
    middle != color && ring == 0xe5e5e5 && outside == color
}

#[test]
fn touches_show_only_if_the_user_wants_it() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.down(0, 120.0, 80.0);
    rig.settle();
    assert!(rig.all(RED));
    rig.up(0);

    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("config.toml");
    std::fs::write(&settings, "show-touches = true").unwrap();
    rig.app.watch_config(settings.clone());
    rig.down(0, 120.0, 80.0);
    rig.down(1, 300.0, 200.0);
    rig.until("two dots", |rig| {
        dot_at(rig, 120, 80, RED) && dot_at(rig, 300, 200, RED)
    });
    // They follow, and leave nothing behind.
    rig.motion(0, 200.0, 90.0);
    rig.until("the dot to move", |rig| dot_at(rig, 200, 90, RED));
    assert_eq!(rig.color_at(101, 80), RED);

    // A dot fades, so that a quick tap can be seen, and the other one stays.
    rig.up(0);
    rig.until("the dot to fade", |rig| {
        let ring = rig.color_at(219, 90);
        ring != RED && ring != 0xe5e5e5
    });
    rig.settle();
    assert_eq!(rig.color_at(200, 90), RED);
    assert!(dot_at(&mut rig, 300, 200, RED));

    // The app gets its touches as always.
    let events = red.events();
    assert!(events.contains(&"motion 0 200 90".into()), "{events:?}");

    std::fs::write(&settings, "").unwrap();
    rig.until("no dots", |rig| rig.all(RED));
}

#[test]
fn touches_show_during_gestures_and_on_mirrors() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    rig.app.config.show_touches = true;
    let monitor = rig.plug("A");
    rig.settle();
    rig.down(0, 200.0, 200.0);
    rig.settle();
    assert_eq!(rig.colors_of(monitor), [BACKGROUND]);
    rig.command(Command::Mirror);
    rig.until("the dot on the mirror", |rig| {
        // It is a little larger there, so the colors are not quite the same.
        let mut pixels = rig.pixels_of(monitor).into_iter();
        pixels.any(|pixel| mix(pixel).iter().all(|part| *part > 85))
    });
    for finger in 1..3 {
        rig.down(finger, 200.0 + 80.0 * f64::from(finger), 200.0);
    }
    rig.settle();
    for x in [200, 280, 360] {
        assert!(dot_at(&mut rig, x, 200, RED), "{x}");
    }
    rig.lift();
    rig.settle();
    assert!(rig.all(RED));
}

#[test]
fn touches_do_not_show_what_is_typed() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    rig.app.config.show_touches = true;
    let config = start_tapboard(&mut rig);
    rig.settle();
    let at_rest = rig.pixels();
    let (x, y) = key(&config, "g");
    // Letters have the color of the ring as well, so compare with how a key normally looks.
    let press = |rig: &mut Rig, show| {
        rig.app.config.show_touches = show;
        rig.until("the keys at rest", |rig| rig.pixels() == at_rest);
        rig.down(0, x, y);
        rig.settle();
        let pressed = rig.pixels();
        // It must not appear once the finger slides off the keys either.
        rig.motion(0, x, 80.0);
        rig.settle();
        let moved = rig.pixels();
        rig.up(0);
        rig.step();
        let lifted = rig.pixels();
        rig.settle();
        [pressed, moved, lifted]
    };
    let normal = press(&mut rig, false);
    assert!(press(&mut rig, true) == normal);

    // And one that comes from elsewhere loses its dot there.
    rig.until("the light on the key to fade", |rig| {
        rig.pixels() == at_rest
    });
    rig.down(0, 300.0, 80.0);
    rig.until("the dot", |rig| dot_at(rig, 300, 80, RED));
    rig.motion(0, x, y);
    rig.until("the dot to go", |rig| rig.pixels() == at_rest);
    rig.up(0);
}

#[test]
fn touches_do_not_show_on_the_lock_screen() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    rig.app.config.show_touches = true;
    // One finger is still down when the screen locks.
    rig.down(0, 120.0, 80.0);
    rig.until("the dot", |rig| dot_at(rig, 120, 80, RED));
    let locker = lock(&mut rig);
    rig.motion(0, 140.0, 80.0);
    rig.down(1, 300.0, 200.0);
    rig.settle();
    assert!(rig.all(BLUE));
    unlock(&locker);
    rig.until("the window", |rig| rig.all(RED));
    rig.motion(1, 310.0, 200.0);
    rig.up(0);
    rig.up(1);
    rig.settle();
    assert!(rig.all(RED));
}

// ---- The power button ----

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
    fn press_power_button(&mut self) {
        self.app.power_button(true);
        self.app.power_button(false);
        self.settle();
    }
}

#[test]
fn the_power_button_does_what_the_settings_say() {
    use tapwm::config::PowerButton;
    let bus = pretend::Bus::new();
    let (calls, logind) = Logind::start(&bus);
    let announce = |sleeps: bool| {
        let path = "/org/freedesktop/login1";
        let manager = "org.freedesktop.login1.Manager";
        logind
            .emit_signal(None::<&str>, path, manager, "PrepareForSleep", &sleeps)
            .unwrap();
    };
    let last = || calls.lock().unwrap().last().cloned().unwrap_or_default();

    let mut rig = Rig::new(1);
    rig.app.config.lock_on_sleep = false;
    let _red = rig.open(RED);
    // Without logind, this is up to others.
    assert_eq!(rig.app.config.power_button, PowerButton::Sleep);
    rig.press_power_button();
    tapwm::sleep::watch(&rig.app, Some(bus.address.clone()));
    rig.until("the button", |_| last() == "block handle-power-key");
    rig.settle();
    rig.press_power_button();
    rig.until("sleep", |_| last() == "suspend false");

    // The press that wakes the tablet does nothing else, no matter when it arrives.
    announce(true);
    rig.until("sleep to begin", |rig| rig.app.sleep.is_asleep());
    rig.app.config.power_button = PowerButton::ScreenOff;
    rig.press_power_button();
    announce(false);
    rig.until("it to wake", |rig| !rig.app.sleep.is_asleep());
    rig.press_power_button();
    assert!(!rig.app.screen.is_off());
    std::thread::sleep(Duration::from_millis(2100));

    rig.press_power_button();
    assert!(rig.app.screen.is_off());
    rig.press_power_button();
    assert!(!rig.app.screen.is_off());

    // Whoever holds it wants something else.
    rig.app.power_button(true);
    std::thread::sleep(Duration::from_millis(2100));
    rig.app.power_button(false);
    assert!(!rig.app.screen.is_off());

    let count = calls.lock().unwrap().len();
    rig.app.config.power_button = PowerButton::Nothing;
    rig.press_power_button();
    assert_eq!(calls.lock().unwrap().len(), count);
    rig.app.config.power_button = PowerButton::PowerOff;
    rig.press_power_button();
    rig.until("it to power off", |_| last() == "power off false");

    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    rig.app.config.lock_command = format!("touch {}", locked.display());
    rig.app.config.power_button = PowerButton::Lock;
    rig.press_power_button();
    rig.until("the lock program", |_| locked.exists());
}

// ---- While nobody uses the tablet ----

#[test]
fn the_tablet_locks_and_turns_off_by_itself() {
    let bus = pretend::Bus::new();
    let (calls, _logind) = Logind::start(&bus);
    let has = |what: &str| calls.lock().unwrap().iter().any(|call| call == what);
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    tapwm::sleep::watch(&rig.app, Some(bus.address.clone()));
    rig.until("the button", |_| has("block handle-power-key"));
    rig.settle();
    rig.app.config.lock_command = format!("touch {}", locked.display());
    let after = |millis| Some(Duration::from_millis(millis));
    rig.app.config.when_unused.lock = after(600);
    rig.app.config.when_unused.screen_off = after(1200);
    rig.app.config.when_unused.sleep = after(1800);
    rig.app.notify_activity();

    // Using it puts that off.
    for _ in 0..4 {
        rig.wait(Duration::from_millis(300));
        rig.app.notify_activity();
    }
    assert!(!locked.exists() && !rig.app.screen.is_off());
    rig.until("the lock program", |_| locked.exists());
    assert!(!rig.app.screen.is_off());
    rig.until("a dark screen", |rig| rig.app.screen.is_off());
    assert!(!has("suspend false"));
    rig.until("sleep", |_| has("suspend false"));

    // That was it, until someone uses it again.
    std::fs::remove_file(&locked).unwrap();
    rig.app.switch_screen(true);
    rig.wait(Duration::from_millis(800));
    assert!(!locked.exists() && !rig.app.screen.is_off());
    rig.app.config.when_unused.lock = None;
    rig.app.notify_activity();
    rig.until("a dark screen", |rig| rig.app.screen.is_off());
    assert!(!locked.exists());
}

// ---- The bar of tap-shell ----

/// The real bar, on a thread instead of in a program of its own.
struct Bar {
    stream: UnixStream,
    thread: Option<JoinHandle<()>>,
    _dir: tempfile::TempDir,
}

impl Bar {
    fn start(rig: &mut Rig, settings: &str) -> Self {
        // There can be a real tray where this runs.
        let sources = Self::sources(None);
        Self::with_sources(
            rig,
            &format!("tray = false\nnotifications = false\nsearch = false\n{settings}"),
            sources,
        )
    }

    fn with_tray(rig: &mut Rig, settings: &str, bus: Option<&pretend::Bus>) -> Self {
        Self::with_sources(rig, settings, Self::sources(bus))
    }

    /// Nothing of the computer that this runs on.
    fn sources(bus: Option<&pretend::Bus>) -> tap_shell::Sources {
        let address = bus.map(|bus| bus.address.clone());
        tap_shell::Sources {
            session_bus: address.clone(),
            system_bus: address.or(Some("unix:path=/nowhere".into())),
            backlights: "/nowhere".into(),
            batteries: "/nowhere".into(),
            mixer: "/nowhere".into(),
            connectors: "/nowhere".into(),
            ddcutil: "/nowhere".into(),
            settings: "/nowhere".into(),
            browser: "/nowhere".into(),
            downloads: None,
            airplane: None,
            show_keys: None,
            tray: None,
            others: Duration::ZERO,
            apps: tapdraw::Library::of(Vec::new()),
            recent: None,
            pinned: None,
        }
    }

    fn with_sources(rig: &mut Rig, settings: &str, sources: tap_shell::Sources) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, settings).unwrap();
        let stream = UnixStream::connect(runtime_dir().join(&rig.app.socket_name)).unwrap();
        let own = stream.try_clone().unwrap();
        let thread = std::thread::spawn(move || {
            let connection = Connection::from_socket(own).unwrap();
            // It ends when the connection does.
            let _ = tap_shell::run(&connection, Some(&path), sources);
        });
        rig.until("room for the bar", |rig| {
            rig.app.usable.size.h == rig.app.output_size().h - 44
        });
        Self {
            stream,
            thread: Some(thread),
            _dir: dir,
        }
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

/// Where the bar is when nothing happens.
const ON_BAR: f64 = 380.0;

impl Rig {
    fn wait(&mut self, time: Duration) {
        let start = Instant::now();
        while start.elapsed() < time {
            self.step();
        }
    }

    /// Move a finger that is down in small steps.
    fn slide(&mut self, from: (f64, f64), to: (f64, f64)) {
        for step in 1..=10 {
            let part = f64::from(step) / 10.0;
            let (x, y) = (to.0 - from.0, to.1 - from.1);
            self.motion(0, from.0 + x * part, from.1 + y * part);
        }
    }

    /// Hold a finger on the bar until the previews are open, and let go.
    fn open_previews(&mut self) {
        self.down(0, 300.0, ON_BAR);
        self.until("the previews", |rig| {
            rig.app.shrunk().is_some_and(|shrunk| shrunk.zoom < 0.5) && !rig.app.is_moving()
        });
        self.up(0);
        self.wait(Duration::from_millis(300));
    }

    /// The distinct colors of windows in a row.
    fn windows_at(&mut self, y: i32) -> Vec<u32> {
        let mut row = self.row_at(y);
        row.retain(|color| [RED, GREEN, BLUE].contains(color));
        row.dedup();
        row
    }
}

/// In the middle of the pictures on the bar.
const PREVIEWS: i32 = 295;

#[test]
fn the_bar_goes_from_window_to_window() {
    let mut rig = Rig::new(1);
    let _bar = Bar::start(&mut rig, "");
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let blue = rig.open(BLUE);
    assert_eq!(red.size(), (WIDTH, HEIGHT - 44));
    // The bar shows below the windows.
    assert!(rig.pixels()[((HEIGHT - 44) * WIDTH) as usize..]
        .iter()
        .any(|color| *color != BACKGROUND));

    // A flick goes one window on, however far it is.
    rig.down(0, 300.0, ON_BAR);
    rig.slide((300.0, ON_BAR), (500.0, ON_BAR));
    rig.up(0);
    rig.until("the empty screen", |rig| {
        rig.colors() == [BACKGROUND] && !rig.app.is_moving()
    });
    for color in [BLUE, GREEN] {
        rig.down(0, 300.0, ON_BAR);
        rig.slide((300.0, ON_BAR), (100.0, ON_BAR));
        rig.up(0);
        rig.until("the window before", |rig| {
            rig.colors() == [color] && !rig.app.is_moving()
        });
    }
    rig.until("focus", |_| green.focused() && !blue.focused());

    // A slide takes the windows along, which make room for the larger bar.
    rig.down(0, 300.0, ON_BAR);
    rig.slide((300.0, ON_BAR), (280.0, ON_BAR));
    rig.until("small windows", |rig| rig.app.shrunk().is_some());
    rig.until("both windows", |rig| rig.windows_at(100) == [RED, GREEN]);
    rig.slide((280.0, ON_BAR), (245.0, ON_BAR));
    rig.time += Duration::from_millis(500);
    rig.up(0);
    rig.until("the first window", |rig| {
        rig.colors() == [RED] && rig.app.shrunk().is_none() && red.focused()
    });
    // It has not been told of any other size.
    assert_eq!(red.size(), (WIDTH, HEIGHT - 44));
    // Nothing on the bar is for the windows.
    assert_eq!(red.events(), Vec::<String>::new());
}

#[test]
fn holding_the_bar_shows_previews() {
    let dir = tempfile::tempdir().unwrap();
    let made = dir.path().join("launcher");
    let mut rig = Rig::new(1);
    rig.app.config.launcher = format!("touch {}", made.display());
    let _bar = Bar::start(&mut rig, "");
    let red = rig.open(RED);
    let green = rig.open(GREEN);

    rig.open_previews();
    rig.until("both pictures", |rig| {
        rig.windows_at(PREVIEWS) == [RED, GREEN]
    });
    // The large window is in the middle, with the one before beside it.
    rig.until("the windows", |rig| rig.windows_at(80) == [RED, GREEN]);

    // They can be moved, too.
    rig.down(0, 200.0, 80.0);
    rig.slide((200.0, 80.0), (420.0, 80.0));
    rig.until("the window before", |rig| rig.color_at(300, 80) == RED);
    rig.time += Duration::from_millis(500);
    rig.up(0);
    rig.until("focus", |rig| red.focused() && !rig.app.is_moving());
    assert_eq!(rig.windows_at(80), [RED, GREEN]);

    // A tap on a picture goes there.
    let x = rig.row_at(PREVIEWS).iter().rposition(|c| *c == GREEN);
    rig.tap((x.unwrap() as f64 - 20.0, f64::from(PREVIEWS)));
    rig.until("the window", |rig| {
        rig.colors() == [GREEN] && rig.app.shrunk().is_none() && green.focused()
    });

    // So does one on a large window.
    rig.settle();
    rig.open_previews();
    let x = rig.row_at(80).iter().position(|color| *color == RED);
    rig.tap((x.unwrap() as f64 + 10.0, 80.0));
    rig.until("the other window", |rig| {
        rig.colors() == [RED] && rig.app.shrunk().is_none()
    });

    // The search field is for opening apps.
    rig.settle();
    rig.open_previews();
    assert!(!made.exists());
    rig.tap((300.0, 208.0));
    rig.until("the launcher", |rig| {
        made.exists() && rig.app.shrunk().is_none()
    });
    assert_eq!(red.events(), Vec::<String>::new());
    assert_eq!(green.events(), Vec::<String>::new());
}

#[test]
fn holding_three_fingers_shows_previews_and_moves_along_them() {
    let mut rig = Rig::new(1);
    let _bar = Bar::start(&mut rig, "");
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let blue = rig.open(BLUE);
    let hold = |rig: &mut Rig| {
        for finger in 0..3 {
            rig.down(finger, 300.0 + 40.0 * f64::from(finger), 150.0);
        }
        rig.until("the previews", |rig| {
            rig.app.shrunk().is_some_and(|shrunk| shrunk.zoom < 0.5) && !rig.app.is_moving()
        });
    };
    let lift = |rig: &mut Rig| (0..3).for_each(|finger| rig.up(finger));

    // They stay open for a tap.
    hold(&mut rig);
    lift(&mut rig);
    rig.wait(Duration::from_millis(300));
    assert!(rig.app.shrunk().is_some());

    rig.tap((300.0, 80.0));
    rig.until("the window again", |rig| {
        rig.colors() == [BLUE] && rig.app.shrunk().is_none()
    });
    rig.settle();

    // Or the same fingers go on to a window.
    hold(&mut rig);
    for step in 1..=20 {
        for finger in 0..3 {
            let x = 300.0 + 40.0 * f64::from(finger) - 9.0 * f64::from(step);
            rig.motion(finger, x, 150.0);
        }
    }
    rig.until("the first window", |rig| rig.color_at(300, 80) == RED);
    lift(&mut rig);
    rig.until("only that", |rig| {
        rig.colors() == [RED] && rig.app.shrunk().is_none() && red.focused()
    });

    // On a touchpad, a hold ends when the fingers move, and a swipe begins.
    rig.settle();
    rig.app.touchpad_begin(3, false, rig.time);
    rig.until("the previews", |rig| {
        rig.app.shrunk().is_some_and(|shrunk| shrunk.zoom < 0.5) && !rig.app.is_moving()
    });
    rig.app.touchpad_end(true, rig.time);
    rig.app.touchpad_begin(3, true, rig.time);
    for _ in 0..10 {
        rig.app.touchpad_motion((10.0, 0.0).into(), rig.time);
    }
    rig.app.touchpad_end(false, rig.time);
    rig.until("the next window", |rig| {
        rig.colors() == [GREEN] && rig.app.shrunk().is_none() && green.focused()
    });
    // The app below gets nothing out of it, as with all gestures.
    assert_eq!(blue.events().last().unwrap(), "cancel");
    assert!(!blue.events().iter().any(|event| event.starts_with("up")));
    assert_eq!(red.events(), Vec::<String>::new());
    assert_eq!(green.events(), Vec::<String>::new());
}

#[test]
fn a_tap_on_one_of_two_small_windows_in_a_stack_goes_there() {
    let mut rig = Rig::new(1);
    let _bar = Bar::start(&mut rig, "");
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.app.tablet_turned("left-up");
    rig.command(Command::Split);
    rig.until("the split", |_| red.size().1 == green.size().1);
    rig.settle();
    for (wanted, y) in [(&red, 60.0), (&green, 300.0), (&red, 60.0)] {
        rig.down(0, 200.0, f64::from(WIDTH) - 15.0);
        rig.until("the small windows", |rig| {
            rig.app.shrunk().is_some_and(|shrunk| shrunk.zoom < 0.8) && !rig.app.is_moving()
        });
        rig.up(0);
        rig.wait(Duration::from_millis(300));
        rig.tap((200.0, y));
        rig.until("the window", |rig| {
            wanted.focused() && rig.app.shrunk().is_none()
        });
        rig.settle();
    }
}

#[test]
fn swiping_up_on_the_bar_shows_the_overview() {
    let mut rig = Rig::new(1);
    let _bar = Bar::start(&mut rig, "");
    let _red = rig.open(RED);
    let _green = rig.open(GREEN);
    rig.down(0, 300.0, ON_BAR);
    rig.slide((300.0, ON_BAR), (300.0, 250.0));
    rig.up(0);
    rig.until("the overview", |rig| rig.app.overview.is_open());
}

#[test]
fn a_bar_that_stops_leaves_everything_in_order() {
    let mut rig = Rig::new(1);
    let bar = Bar::start(&mut rig, "");
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.down(0, 300.0, ON_BAR);
    rig.slide((300.0, ON_BAR), (280.0, ON_BAR));
    rig.until("small windows", |rig| rig.windows_at(100) == [RED, GREEN]);
    drop(bar);
    rig.until("the whole screen", |rig| {
        let color = rig.color_at(300, 200);
        (color == RED || color == GREEN) && rig.all(color) && !rig.app.is_moving()
    });
    assert_eq!(red.size(), (WIDTH, HEIGHT));
    assert_eq!(green.size(), (WIDTH, HEIGHT));
    rig.up(0);

    // Another one can take its place.
    let _bar = Bar::start(&mut rig, "");
    rig.open_previews();
}

#[test]
fn the_mouse_gets_previews_in_desktop_mode() {
    let mut rig = Rig::new(1);
    let _bar = Bar::start(&mut rig, "mode = 'desktop'\nshortcuts = []");
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let on_red = (60.0, ON_BAR);
    rig.mouse_to(on_red.0, on_red.1);
    let shows = |color| move |rig: &mut Rig| rig.windows_at(280).contains(&color);
    rig.until("the preview", shows(RED));
    // Windows stay as they are.
    assert!(rig.app.shrunk().is_none());
    assert_eq!(rig.color_at(500, 200), GREEN);
    rig.mouse_to(300.0, 150.0);
    rig.until("no preview", |rig| rig.windows_at(280) == [GREEN]);
    // The mouse can go there, and click.
    rig.mouse_to(on_red.0, on_red.1);
    rig.until("the preview", shows(RED));
    rig.mouse_to(100.0, 280.0);
    rig.wait(Duration::from_millis(300));
    assert!(shows(RED)(&mut rig));
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("the window", |rig| rig.colors() == [RED] && red.focused());
    rig.wait(Duration::from_millis(300));

    // So it can on the pieces, any number of times.
    for color in [GREEN, RED, GREEN, RED] {
        rig.mouse_to(300.0, 150.0);
        rig.until("no preview", |rig| rig.windows_at(280).len() == 1);
        let x = if color == RED { 60.0 } else { 350.0 };
        rig.mouse_to(x, ON_BAR);
        rig.wait(Duration::from_millis(700));
        rig.mouse_button(ButtonState::Pressed);
        rig.mouse_button(ButtonState::Released);
        rig.until("the window", |rig| rig.color_at(590, 100) == color);
    }
    rig.wait(Duration::from_millis(300));

    // The wheel goes on by one window.
    rig.mouse_to(300.0, ON_BAR);
    let pointer = rig.app.pointer.clone();
    let turn = AxisFrame::new(0)
        .source(AxisSource::Wheel)
        .value(Axis::Vertical, 15.0);
    pointer.axis(&mut rig.app, turn);
    pointer.frame(&mut rig.app);
    // At the side, where no preview gets.
    rig.until("the other window", |rig| {
        rig.color_at(590, 100) == GREEN && !rig.app.is_moving()
    });
    rig.mouse_to(on_red.0, on_red.1);
    rig.until("the preview", shows(RED));
    // It may have come from another window.
    rig.wait(Duration::from_millis(400));
    // The cross is below the picture, on the right.
    let row = rig.row_at(280);
    let right = row.iter().take(320).rposition(|color| *color == RED);
    rig.mouse_to(right.unwrap() as f64 - 10.0, 340.0);
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("it to close", |_| {
        red.events().contains(&"close".to_string())
    });
    assert!(green.focused());
}

#[test]
fn clicks_on_the_bar_count_without_leaving_it() {
    let mut rig = Rig::new(1);
    let _bar = Bar::start(&mut rig, "mode = 'desktop'\nshortcuts = []");
    let _red = rig.open(RED);
    let _green = rig.open(GREEN);
    rig.wait(Duration::from_millis(600));
    // With a preview that shows, and before it can. It goes away while the button is down,
    // which makes the bar lower.
    for wait in [700, 0] {
        for color in [RED, GREEN, RED, GREEN] {
            let x = if color == RED { 80.0 } else { 330.0 };
            rig.mouse_to(x, ON_BAR);
            rig.wait(Duration::from_millis(wait));
            rig.mouse_button(ButtonState::Pressed);
            rig.wait(Duration::from_millis(70));
            rig.mouse_button(ButtonState::Released);
            rig.until("the window", |rig| rig.color_at(590, 100) == color);
            rig.until("it to rest", |rig| !rig.app.is_moving());
        }
    }

    // The mouse can keep still, too, while the preview comes and goes under it.
    rig.wait(Duration::from_millis(700));
    for wait in [0, 60, 200, 700] {
        // To the other window with the wheel, and back with a click.
        let pointer = rig.app.pointer.clone();
        let turn = AxisFrame::new(0)
            .source(AxisSource::Wheel)
            .value(Axis::Vertical, -15.0);
        pointer.axis(&mut rig.app, turn);
        pointer.frame(&mut rig.app);
        rig.until("the other window", |rig| rig.color_at(590, 100) == RED);
        rig.wait(Duration::from_millis(600 + wait));
        rig.mouse_button(ButtonState::Pressed);
        rig.wait(Duration::from_millis(70));
        rig.mouse_button(ButtonState::Released);
        rig.until("the window again", |rig| rig.color_at(590, 100) == GREEN);
    }
}

#[test]
fn the_clock_can_show_in_tablet_mode() {
    // From here on is the corner at the right, and the bar does not get there by itself.
    const CORNER: i32 = 560;
    let in_corner = |rig: &mut Rig| {
        let row = rig.row_at(HEIGHT - 22);
        row[CORNER as usize..].iter().any(|c| *c != BACKGROUND)
    };
    let mut rig = Rig::new(1);
    // Its button would be there.
    rig.app.config.on_screen_keyboard.clear();
    let bar = Bar::start(&mut rig, "shortcuts = []");
    let _red = rig.open(RED);
    let _green = rig.open(GREEN);
    rig.until("the bar", |rig| {
        rig.color_at(300, HEIGHT - 22) != BACKGROUND && !rig.app.is_moving()
    });
    rig.wait(Duration::from_millis(500));
    assert!(!in_corner(&mut rig));
    drop(bar);

    let _bar = Bar::start(&mut rig, "tablet-clock = true\nshortcuts = []");
    rig.until("the clock", in_corner);
    rig.wait(Duration::from_millis(300));
    // A slide can still begin there.
    let on_clock = (f64::from(CORNER), ON_BAR);
    rig.down(0, on_clock.0, on_clock.1);
    rig.slide(on_clock, (on_clock.0 - 200.0, on_clock.1));
    rig.up(0);
    rig.until("the window before", |rig| {
        rig.color_at(300, 100) == RED && !rig.app.is_moving()
    });
    rig.wait(Duration::from_millis(1500));
    assert_eq!(rig.color_at(300, 100), RED);
    // A tap opens the panel there, and one beside it closes it.
    let (at_clock, beside) = ((WIDTH - 100, 300), (30, 300));
    rig.tap(on_clock);
    rig.until("the panel", |rig| {
        rig.color_at(at_clock.0, at_clock.1) != RED
    });
    rig.wait(Duration::from_millis(300));
    assert_eq!(rig.color_at(beside.0, beside.1), RED);
    rig.tap((beside.0.into(), beside.1.into()));
    rig.until("no panel", |rig| {
        rig.color_at(at_clock.0, at_clock.1) == RED
    });
    // The shortcut has no place, so it still comes from the top.
    rig.wait(Duration::from_millis(300));
    rig.command(Command::ControlPanel);
    rig.until("the panel", |rig| rig.color_at(300, 20) != RED);
}

#[test]
fn only_the_search_on_home_brings_up_the_on_screen_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    rig.app.config.on_screen_keyboard = "sleep 100".into();
    rig.app.keyboard_folded(true);
    rig.app.check_keyboards();
    let sources = some_apps(dir.path(), &["Alpha", "Beta", "Gamma"]);
    let settings = format!("{ONLY_SEARCH}\ntablet-clock = true\nshortcuts = []");
    let _bar = Bar::with_sources(&mut rig, &settings, sources);
    rig.until("Home with a field to type in", |rig| {
        rig.app.text_fields.is_active()
    });
    rig.wait(Duration::from_millis(500));
    // Below Home.
    let corner = |rig: &mut Rig| rig.color_at(WIDTH - 100, HEIGHT - 44 - 11);
    let bare = corner(&mut rig);

    rig.tap((f64::from(WIDTH) - 40.0, ON_BAR));
    rig.until("the panel", |rig| corner(rig) != bare);
    rig.wait(Duration::from_millis(600));
    assert!(!rig.app.is_on_screen_keyboard_wanted());
    rig.tap((10.0, 300.0));
    rig.until("no panel", |rig| corner(rig) == bare);
    rig.wait(Duration::from_millis(600));
    assert!(!rig.app.is_on_screen_keyboard_wanted());

    rig.tap(TO_SEARCH);
    rig.until("the keyboard", |rig| rig.app.is_on_screen_keyboard_wanted());
    rig.app.hide_on_screen_keyboard();
}

#[test]
fn a_button_on_the_bar_shows_and_hides_the_on_screen_keyboard() {
    let on_button = (f64::from(WIDTH) - 30.0, ON_BAR);
    let has_button = |rig: &mut Rig| rig.color_at(WIDTH - 40, HEIGHT - 22) != BACKGROUND;
    for mode in ["tablet", "desktop"] {
        let mut rig = Rig::new(1);
        rig.app.config.on_screen_keyboard = "sleep 100".into();
        let settings = format!("mode = '{mode}'\nclock = false");
        let bar = Bar::start(&mut rig, &settings);
        rig.until("the button", has_button);
        let when = rig.app.config.on_screen_keyboard_auto;
        for wanted in [true, false, true, false] {
            rig.tap(on_button);
            rig.until("the keyboard to change", |rig| {
                rig.app.is_on_screen_keyboard_wanted() == wanted
            });
        }
        // It leaves alone when the keyboard comes up by itself.
        assert_eq!(rig.app.config.on_screen_keyboard_auto, when);
        drop(bar);

        let bar = Bar::start(&mut rig, &format!("{settings}\nkeyboard-button = false"));
        rig.until("a bar without the button", |rig| {
            rig.color_at(300, HEIGHT - 22) != BACKGROUND && !has_button(rig)
        });
        drop(bar);

        // Nor is there one without a keyboard to show.
        rig.app.config.on_screen_keyboard.clear();
        let _bar = Bar::start(&mut rig, &settings);
        rig.until("a bar without the button", |rig| {
            rig.color_at(300, HEIGHT - 22) != BACKGROUND && !has_button(rig)
        });
    }
}

#[test]
fn shortcuts_on_the_bar_go_to_the_window_in_use() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let settings = "clock = false\nkeyboard-button = false\nshortcut-labels = 'icons'\n\
                    shortcuts = ['Paste', 'Undo', 'esc']";
    let _bar = Bar::start(&mut rig, settings);
    let is_there = |rig: &mut Rig| rig.color_at(20, HEIGHT - 22) != BACKGROUND;
    let (app, terminal) = rig.open_app_and_terminal(dir.path());
    // Each is 44 wide, with 8 between them.
    let [paste, undo, escape] = [36.0, 88.0, 140.0].map(|x| (x, ON_BAR));
    rig.until("the shortcuts", is_there);
    rig.settle();
    let send = |rig: &mut Rig, client: &Client, pill: (f64, f64)| {
        rig.tap(pill);
        rig.settle();
        std::mem::take(&mut client.log.lock().unwrap().keys)
    };
    let paste_in_terminal = ["0 +29", "4 +42", "5 +47", "5 -47", "5 -42", "4 -29"];
    assert_eq!(send(&mut rig, &terminal, paste), paste_in_terminal);
    assert_eq!(send(&mut rig, &terminal, undo), Vec::<String>::new());
    // It shows that a finger is on it.
    let on_pill = |rig: &mut Rig| rig.color_at(20, HEIGHT - 22);
    let at_rest = on_pill(&mut rig);
    rig.down(0, paste.0, paste.1);
    rig.until("another color", |rig| on_pill(rig) != at_rest);
    rig.up(0);
    rig.until("the same color again", |rig| on_pill(rig) == at_rest);
    rig.settle();
    terminal.log.lock().unwrap().keys.clear();
    let escaped = ["0 +1", "0 -1"];
    assert_eq!(send(&mut rig, &terminal, escape), escaped);

    // A slide can begin there, and sends nothing.
    rig.down(0, paste.0, paste.1);
    rig.slide(paste, (paste.0 + 60.0, paste.1));
    rig.slide((paste.0 + 60.0, paste.1), (paste.0 - 20.0, paste.1));
    rig.up(0);
    rig.until("the app", |rig| app.focused() && !rig.app.is_moving());
    rig.wait(Duration::from_millis(1500));
    assert_eq!(
        send(&mut rig, &terminal, (300.0, 100.0)),
        Vec::<String>::new()
    );
    let own = ["0 +29", "4 +47", "4 -47", "4 -29"];
    assert_eq!(send(&mut rig, &app, paste), own);

    // Home has nothing to send them to.
    rig.command(Command::FocusRight);
    rig.command(Command::FocusRight);
    rig.until("only the bar", |rig| !is_there(rig));
}

#[test]
fn windows_have_the_menu_of_their_tray_icon() {
    let bus = pretend::Bus::new();
    let mut rig = Rig::new(1);
    // With a clock, the bar could change at any time.
    let settings = "mode = 'desktop'\nclock = false\nshortcuts = []";
    let _bar = Bar::with_tray(&mut rig, settings, Some(&bus));
    let app = pretend::App::start(&bus);
    let red = rig.open(RED);
    let bare = rig.pixels();
    app.sign_up();
    // Its dot. The app wants to be looked at, and has the same process as the window.
    rig.until("the dot", |rig| rig.pixels() != bare);

    let on_piece = (300.0, ON_BAR);
    let elsewhere = (300.0, 100.0);
    rig.mouse_to(elsewhere.0, elsewhere.1);
    let bar = |rig: &mut Rig| rig.pixels().split_off(((HEIGHT - 44) * WIDTH) as usize);
    // It has grown for the new window by then.
    rig.wait(Duration::from_millis(500));
    let plain = bar(&mut rig);
    let has_menu = |rig: &mut Rig| {
        // There is only the window and the mouse otherwise.
        let row = rig.row_at(330);
        row.iter().filter(|color| **color != RED).count() > 100
    };
    let open = |rig: &mut Rig| {
        rig.mouse_to(on_piece.0, on_piece.1);
        rig.button(0x111, ButtonState::Pressed);
        rig.button(0x111, ButtonState::Released);
        rig.until("the menu", has_menu);
    };
    open(&mut rig);
    // Somewhere else, it goes away and nothing else happens.
    rig.mouse_to(20.0, 100.0);
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("no menu", |rig| !has_menu(rig));
    rig.mouse_to(elsewhere.0, elsewhere.1);
    rig.until("the bar as before", |rig| bar(rig) == plain);

    // From the bottom: a gap, "Close window", "Pin tray icon to bar", a line and "Quit".
    let quit = ON_BAR - 124.0;
    open(&mut rig);
    rig.mouse_to(on_piece.0, quit);
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("the click", |_| app.events() == ["clicked 7"]);
    rig.until("no menu", |rig| !has_menu(rig));
    assert!(red.focused());

    // Without the app there is still something to do.
    rig.mouse_to(elsewhere.0, elsewhere.1);
    rig.until("the bar as before", |rig| bar(rig) == plain);
    app.quit();
    open(&mut rig);
    rig.mouse_to(on_piece.0, ON_BAR - 45.0);
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("it to close", |_| {
        red.events().contains(&"close".to_string())
    });
}

#[test]
fn a_piece_fills_with_the_progress_of_its_app() {
    let bus = pretend::Bus::new();
    let mut rig = Rig::new(1);
    let settings = "mode = 'desktop'\nclock = false\nshortcuts = []";
    let bar = Bar::with_tray(&mut rig, settings, Some(&bus));
    let _red = rig.open(RED);
    rig.wait(Duration::from_millis(800));
    // Close to the top of the piece, where there is no name.
    let row = |rig: &mut Rig| rig.row_at(HEIGHT - 5 - 34 + 3);
    let plain = row(&mut rig);
    // How many pixels differ, and the last of them.
    let filled = |rig: &mut Rig| {
        let now = row(rig);
        let mut differ = (0..now.len()).filter(|x| now[*x] != plain[*x]);
        (differ.clone().count(), differ.next_back().unwrap_or(0))
    };
    let app = bus.connect();
    let tell = |progress: f64, is_visible: bool| {
        let properties = HashMap::from([
            ("progress", zbus::zvariant::Value::from(progress)),
            ("progress-visible", is_visible.into()),
        ]);
        let body = ("application://example.desktop", properties);
        let interface = "com.canonical.Unity.LauncherEntry";
        let sent = app.emit_signal(None::<&str>, "/example", interface, "Update", &body);
        zbus::block_on(sent).unwrap();
    };
    // It may not listen yet.
    rig.until("some of it", |rig| {
        tell(0.3, true);
        filled(rig).0 > 20
    });
    let (some, end) = filled(&mut rig);
    tell(0.6, true);
    rig.until("more of it", |rig| filled(rig).0 > some * 3 / 2);
    assert!(filled(&mut rig).1 > end);
    tell(0.6, false);
    rig.until("nothing", |rig| filled(rig).0 == 0);

    // The settings can turn it off at once, and on again.
    tell(0.6, true);
    rig.until("it again", |rig| filled(rig).0 > some);
    let path = bar._dir.path().join("config.toml");
    let off = format!("tray = false\nnotifications = false\nsearch = false\n{settings}");
    std::fs::write(&path, format!("{off}\nprogress = false")).unwrap();
    rig.until("nothing", |rig| filled(rig).0 == 0);
    std::fs::write(&path, off).unwrap();
    rig.until("it again", |rig| {
        tell(0.6, true);
        filled(rig).0 > some
    });
    // An app that ends does not say that it is done.
    drop(app);
    rig.until("nothing", |rig| filled(rig).0 == 0);
}

#[test]
fn previews_have_a_button_for_the_menu() {
    let bus = pretend::Bus::new();
    let mut rig = Rig::new(1);
    let _bar = Bar::with_tray(&mut rig, "search = false", Some(&bus));
    let app = pretend::App::start(&bus);
    let red = rig.open(RED);
    let bare = rig.pixels();
    app.sign_up();
    rig.until("the dot", |rig| rig.pixels() != bare);
    rig.open_previews();
    // The button is below the picture, on the right.
    let row = rig.row_at(PREVIEWS);
    let right = row.iter().rposition(|color| *color == RED).unwrap() as f64;
    let picture = |rig: &mut Rig| {
        let row = rig.row_at(PREVIEWS);
        row.iter().filter(|color| **color == RED).count()
    };
    let whole = picture(&mut rig);
    rig.tap((right - 12.0, 373.0));
    // It covers part of the picture. The previews stay for now.
    rig.until("the menu", |rig| (1..whole).contains(&picture(rig)));
    rig.wait(Duration::from_millis(300));
    rig.tap((20.0, 100.0));
    rig.until("no menu", |rig| picture(rig) == whole);
    assert!(rig.app.shrunk().is_some());

    rig.tap((right - 12.0, 373.0));
    rig.until("the menu", |rig| (1..whole).contains(&picture(rig)));
    // The rows are taller for fingers.
    rig.tap((190.0, 356.0 - 8.0 - 2.0 * 46.0 - 9.0 - 23.0));
    rig.until("the click", |_| app.events() == ["clicked 7"]);
    rig.until("large windows", |rig| rig.app.shrunk().is_none());
    assert!(!red.events().contains(&"close".to_string()));
}

#[test]
fn tray_icons_can_be_pinned_to_the_bar() {
    let bus = pretend::Bus::new();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pinned");
    let mut rig = Rig::new(1);
    rig.app.config.on_screen_keyboard.clear();
    let sources = tap_shell::Sources {
        tray: Some(file.clone()),
        ..Bar::sources(Some(&bus))
    };
    let _bar = Bar::with_sources(&mut rig, "search = false\nshortcuts = []", sources);
    let app = pretend::App::start(&bus);
    let _red = rig.open(RED);
    let bare = rig.pixels();
    app.sign_up();
    rig.until("the dot", |rig| rig.pixels() != bare);
    let has_menu = |rig: &mut Rig| {
        let row = rig.row_at(330);
        row.iter().filter(|color| **color != RED).count() > 100
    };
    let icon = |rig: &mut Rig| {
        let row = rig.row_at(ON_BAR as i32);
        row[WIDTH as usize - 14 - 40..WIDTH as usize - 14].to_vec()
    };
    let empty = icon(&mut rig);

    // Pin it from the menu of its window, below "Quit" and a line.
    rig.open_previews();
    let row = rig.row_at(PREVIEWS);
    let right = row.iter().rposition(|color| *color == RED).unwrap() as f64;
    let whole = row.iter().filter(|color| **color == RED).count();
    rig.tap((right - 12.0, 373.0));
    rig.until("the menu", |rig| {
        let row = rig.row_at(PREVIEWS);
        (1..whole).contains(&row.iter().filter(|color| **color == RED).count())
    });
    rig.tap((190.0, 356.0 - 8.0 - 46.0 - 23.0));
    rig.until("large windows", |rig| rig.app.shrunk().is_none());
    rig.until("the icon", |rig| icon(rig) != empty);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "example\n");
    rig.wait(Duration::from_millis(500));

    // A tap is a click, and holding opens its menu instead of the previews.
    let on_icon = (WIDTH as f64 - 36.0, ON_BAR);
    rig.tap(on_icon);
    rig.until("the click", |_| app.events() == ["activate"]);
    rig.down(0, on_icon.0, on_icon.1);
    rig.until("the menu", has_menu);
    rig.wait(Duration::from_millis(300));
    rig.up(0);
    rig.wait(Duration::from_millis(100));
    assert!(has_menu(&mut rig) && rig.app.shrunk().is_none());
    // "Unpin" is the last one there.
    rig.tap((WIDTH as f64 - 60.0, 356.0 - 8.0 - 23.0));
    rig.until("no icon", |rig| icon(rig) == empty);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
    assert_eq!(app.events(), ["activate"]);
}

/// The colors of the bar's right end, where the clock is.
fn clock(rig: &mut Rig) -> Vec<u32> {
    let row = rig.row_at(ON_BAR as i32);
    row[WIDTH as usize - 80..].to_vec()
}

#[test]
fn the_control_panel_comes_down_with_a_finger() {
    let bus = pretend::Bus::new();
    let (radio, _services) = pretend::radio::Radio::start(&bus);
    let app = pretend::App::start(&bus);
    let dir = tempfile::tempdir().unwrap();
    let light = dir.path().join("panel");
    std::fs::create_dir(&light).unwrap();
    std::fs::write(light.join("max_brightness"), "100").unwrap();
    std::fs::write(light.join("brightness"), "25").unwrap();
    let mut rig = Rig::new(1);
    // Everything has to fit on this small screen.
    rig.app.config.on_screen_keyboard.clear();
    let sources = tap_shell::Sources {
        backlights: dir.path().into(),
        ..Bar::sources(Some(&bus))
    };
    let _bar = Bar::with_sources(&mut rig, "search = false\nnotifications = false", sources);
    app.sign_up();
    let bare = rig.pixels();
    // Rows with something of the panel on them. Everything beside it is darker.
    let height = |rig: &mut Rig| {
        let pixels = rig.pixels();
        let is_light = |y: &i32| pixels[(y * WIDTH + 300) as usize] > BACKGROUND;
        (0..HEIGHT - 44).filter(is_light).count()
    };

    // It stays with the finger, and goes back up without a push.
    rig.down(0, 300.0, 2.0);
    rig.slide((300.0, 2.0), (300.0, 112.0));
    rig.until("part of it", |rig| (80..105).contains(&height(rig)));
    rig.wait(Duration::from_millis(200));
    let now = height(&mut rig);
    assert!((80..105).contains(&now), "{now}");
    rig.time += Duration::from_millis(500);
    rig.up(0);
    rig.until("nothing", |rig| rig.pixels() == bare);

    let open = |rig: &mut Rig| {
        rig.down(0, 300.0, 2.0);
        rig.slide((300.0, 2.0), (300.0, 200.0));
        rig.up(0);
        rig.until("all of it", |rig| height(rig) > 330);
        rig.until_still();
    };
    open(&mut rig);
    rig.tap((200.0, 182.0));
    rig.until("Wi-Fi", |_| *radio.wifi.lock().unwrap());
    rig.tap((400.0, 182.0));
    rig.until("Bluetooth", |_| *radio.bluetooth.lock().unwrap());
    rig.tap((200.0, 182.0));
    rig.until("no Wi-Fi", |_| !*radio.wifi.lock().unwrap());
    let brightness = || std::fs::read_to_string(light.join("brightness")).unwrap();
    rig.down(0, 150.0, 118.0);
    rig.slide((150.0, 118.0), (510.0, 118.0));
    rig.until("a bright screen", |_| brightness() == "100");
    rig.slide((510.0, 118.0), (300.0, 118.0));
    rig.up(0);
    rig.until("half of that", |_| brightness() == "25");
    rig.tap((400.0, 252.0));
    rig.until("the rotation lock", |rig| rig.app.is_rotation_locked());
    // Bluetooth is on, and Wi-Fi is not.
    let airplane = (200.0, 252.0);
    rig.tap(airplane);
    rig.until("silence", |_| !*radio.bluetooth.lock().unwrap());
    rig.tap(airplane);
    rig.until("Bluetooth again", |_| *radio.bluetooth.lock().unwrap());
    assert!(!*radio.wifi.lock().unwrap());

    // Its app has no window, so this is the place for its icon.
    let icon = (121.0, 354.0);
    rig.down(0, icon.0, icon.1);
    rig.wait(Duration::from_millis(800));
    rig.up(0);
    // There is more room for the menu above it. "Pin tray icon to bar" is the last entry.
    rig.wait(Duration::from_millis(300));
    rig.tap((icon.0, 326.0 - 6.0 - 8.0 - 46.0 - 9.0 - 23.0));
    rig.until("the click", |_| app.events() == ["clicked 7"]);
    rig.until("nothing", |rig| rig.pixels() == bare);
    open(&mut rig);
    // Clicks and the wheel leave the panel open.
    let all = height(&mut rig);
    rig.tap(icon);
    rig.until("the app", |_| app.events().last().unwrap() == "activate");
    rig.mouse_to(icon.0, icon.1);
    let turn = AxisFrame::new(0)
        .source(AxisSource::Wheel)
        .value(Axis::Vertical, -15.0);
    let pointer = rig.app.pointer.clone();
    pointer.axis(&mut rig.app, turn);
    pointer.frame(&mut rig.app);
    let turned = "scroll 120 vertical";
    rig.until("the wheel", |_| app.events().last().unwrap() == turned);
    rig.button(0x112, ButtonState::Pressed);
    rig.button(0x112, ButtonState::Released);
    let other = "activate other";
    rig.until("the other", |_| app.events().last().unwrap() == other);
    rig.wait(Duration::from_millis(500));
    assert_eq!(height(&mut rig), all);
    // An app that has only a menu refuses the click, which opens that.
    app.only_menu
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let before = rig.pixels();
    rig.tap(icon);
    rig.until("the menu", |rig| rig.pixels() != before);
    rig.wait(Duration::from_millis(300));
    rig.tap((20.0, 200.0));
    rig.wait(Duration::from_millis(300));
    assert_eq!(height(&mut rig), all);
    // It does not stay in front of a window that the app opens.
    app.only_menu
        .store(false, std::sync::atomic::Ordering::Relaxed);
    rig.tap(icon);
    let clicks = |app: &pretend::App| app.events().iter().filter(|it| *it == "activate").count();
    rig.until("the click", |_| clicks(&app) == 2);
    let red = rig.open(RED);
    rig.until("only the window", |rig| rig.color_at(300, 200) == RED);
    drop(red);
    rig.until("nothing", |rig| {
        rig.color_at(300, 200) == bare[(200 * WIDTH + 300) as usize]
    });

    // A push up closes it, and so does a tap beside it.
    open(&mut rig);
    rig.down(0, 300.0, 168.0);
    rig.slide((300.0, 168.0), (300.0, 40.0));
    rig.up(0);
    rig.until("nothing", |rig| rig.pixels() == bare);
    open(&mut rig);
    rig.tap((20.0, 200.0));
    rig.until("nothing", |rig| rig.pixels() == bare);
    assert!(!*radio.wifi.lock().unwrap());
}

#[test]
fn the_panel_turns_off_that_the_keyboard_shows_by_itself() {
    use tapwm::config::ShowKeys;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tapwm.toml");
    std::fs::write(&path, "on-screen-keyboard-auto = \"auto\" # mine\n").unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path.clone());
    let sources = tap_shell::Sources {
        show_keys: Some(dir.path().join("show-keys")),
        ..Bar::sources(None)
    };
    let settings = "tray = false\nsearch = false\nnotifications = false";
    let _bar = Bar::with_sources(&mut rig, settings, sources);
    let bare = rig.pixels();
    rig.down(0, 300.0, 2.0);
    rig.slide((300.0, 2.0), (300.0, 200.0));
    rig.up(0);
    rig.until("the panel", |rig| rig.pixels() != bare);
    rig.wait(Duration::from_millis(500));
    // Beside the rotation lock. It comes back as it was, not as it is by default.
    for (name, when) in [("never", ShowKeys::Never), ("auto", ShowKeys::Auto)] {
        rig.tap((400.0, 124.0));
        rig.until(name, |rig| rig.app.config.on_screen_keyboard_auto == when);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            format!("on-screen-keyboard-auto = \"{name}\" # mine\n")
        );
    }
}

#[test]
fn a_tap_on_the_panel_goes_to_the_next_power_profile() {
    let bus = pretend::Bus::new();
    let (profile, _service) = pretend::profiles::start(&bus, pretend::profiles::NEW);
    let mut rig = Rig::new(1);
    rig.app.config.on_screen_keyboard.clear();
    let settings = "tray = false\nsearch = false\nnotifications = false";
    let _bar = Bar::with_sources(&mut rig, settings, Bar::sources(Some(&bus)));
    let bare = rig.pixels();
    rig.down(0, 300.0, 2.0);
    rig.slide((300.0, 2.0), (300.0, 200.0));
    rig.up(0);
    rig.until("the panel", |rig| rig.pixels() != bare);
    rig.wait(Duration::from_millis(500));
    // Beside the rotation lock. There are two profiles, so the first comes after the last.
    for next in ["power-saver", "balanced"] {
        rig.tap((400.0, 124.0));
        rig.until(next, |_| *profile.lock().unwrap() == next);
    }
}

#[test]
fn the_power_button_can_open_a_menu() {
    use tapwm::config::PowerButton;
    let bus = pretend::Bus::new();
    let (calls, _logind) = Logind::start(&bus);
    let has = |what: &str| calls.lock().unwrap().iter().any(|call| call == what);
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    let mut rig = Rig::new(1);
    rig.app.config.lock_on_sleep = false;
    rig.app.config.lock_command = format!("touch {}", locked.display());
    rig.app.config.power_button = PowerButton::PowerMenu;
    tapwm::sleep::watch(&rig.app, Some(bus.address.clone()));
    rig.until("the button", |_| has("block handle-power-key"));
    rig.settle();
    // Without tap-shell, there is none.
    rig.press_power_button();
    rig.until("sleep", |_| has("suspend false"));

    let settings = "tray = false\nnotifications = false\nsearch = false";
    let _bar = Bar::with_sources(&mut rig, settings, Bar::sources(Some(&bus)));
    let _red = rig.open(RED);
    rig.until("the window", |rig| rig.colors() == [RED]);
    rig.wait(Duration::from_millis(500));
    let bare = rig.pixels();
    let open = |rig: &mut Rig| {
        rig.press_power_button();
        rig.until("the menu", |rig| rig.color_at(300, 340) != RED);
        rig.wait(Duration::from_millis(600));
    };
    open(&mut rig);
    rig.press_power_button();
    rig.until("no menu", |rig| rig.pixels() == bare);

    // The rows of the page, from the top.
    let row = |index: f64| (300.0, 80.0 + (index + 0.5) * 56.0);
    open(&mut rig);
    rig.tap(row(0.0));
    rig.until("the lock program", |_| locked.exists());
    rig.until("no menu", |rig| rig.pixels() == bare);

    // A tap is not enough to turn it off.
    open(&mut rig);
    let (x, y) = row(4.0);
    rig.tap((x, y));
    rig.wait(Duration::from_millis(300));
    assert!(!has("power off true"));
    rig.down(0, x, y);
    rig.until("the end", |_| has("power off true"));
    rig.up(0);
    rig.until("no menu", |rig| rig.pixels() == bare);
}

#[test]
fn the_panel_joins_a_network_with_a_password() {
    let bus = pretend::Bus::new();
    let (radio, _services) = pretend::radio::Radio::start(&bus);
    *radio.wifi.lock().unwrap() = true;
    let mut rig = Rig::new(1);
    let settings = "tray = false\nnotifications = false\nsearch = false";
    let _bar = Bar::with_sources(&mut rig, settings, Bar::sources(Some(&bus)));
    let config = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(&config, "on-screen-keyboard = 'true'").unwrap();
    rig.app.watch_config(config.path().into());
    let red = rig.open(RED);
    rig.until("the window", |rig| rig.colors() == [RED]);
    rig.wait(Duration::from_millis(500));
    let bare = rig.pixels();

    rig.down(0, 300.0, 2.0);
    rig.slide((300.0, 2.0), (300.0, 200.0));
    rig.up(0);
    rig.wait(Duration::from_millis(900));
    // At the end of the switch for Wi-Fi.
    rig.tap((272.0, 110.0));
    rig.until("a look around", |_| radio.events().contains(&"scan".into()));
    rig.wait(Duration::from_millis(300));
    assert!(rig.app.exclusive_layer().is_none());
    rig.tap((220.0, 110.0));
    rig.until("the keyboard", |rig| rig.app.exclusive_layer().is_some());
    rig.wait(Duration::from_millis(300));
    // "correct horse", first without its end.
    for code in [46, 24, 19, 19, 18, 46, 20, 57, 35, 24, 19, 31, 28] {
        rig.press(code);
    }
    let joined = |password: &str| format!("join with {password}");
    rig.until("the wrong password", |_| {
        radio.events().contains(&joined("correct hors"))
    });
    rig.until("no keyboard", |rig| rig.app.exclusive_layer().is_none());
    rig.until("the end of it", |_| {
        radio.events().contains(&"forget".into())
    });
    rig.wait(Duration::from_millis(900));
    rig.tap((220.0, 110.0));
    rig.until("the keyboard", |rig| rig.app.exclusive_layer().is_some());
    rig.wait(Duration::from_millis(300));
    for code in [46, 24, 19, 19, 18, 46, 20, 57, 35, 24, 19, 31, 18] {
        rig.press(code);
    }
    rig.press(28);
    rig.until("the password", |_| {
        radio.events().contains(&joined(pretend::radio::PASSWORD))
    });
    rig.until("no keyboard", |rig| rig.app.exclusive_layer().is_none());
    rig.tap((20.0, 200.0));
    rig.until("the window", |rig| rig.pixels() == bare);
    rig.until("the keyboard there", |_| red.focused());
}

#[test]
fn the_panel_opens_the_page_of_a_hotel() {
    let bus = pretend::Bus::new();
    let (radio, _services) = pretend::radio::Radio::start(&bus);
    *radio.wifi.lock().unwrap() = true;
    *radio.has_portal.lock().unwrap() = true;
    let dir = tempfile::tempdir().unwrap();
    let (browser, opened) = (dir.path().join("browser"), dir.path().join("opened"));
    let script = format!("#!/bin/sh\nprintf %s \"$1\" > {}\n", opened.display());
    std::fs::write(&browser, script).unwrap();
    std::fs::set_permissions(
        &browser,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let mut rig = Rig::new(1);
    let mut sources = Bar::sources(Some(&bus));
    sources.browser = browser;
    let settings = "tray = false\nnotifications = false\nsearch = false";
    let _bar = Bar::with_sources(&mut rig, settings, sources);
    rig.wait(Duration::from_millis(500));

    rig.down(0, 300.0, 2.0);
    rig.slide((300.0, 2.0), (300.0, 200.0));
    rig.up(0);
    rig.wait(Duration::from_millis(900));
    rig.tap((272.0, 110.0));
    rig.until("a look around", |_| radio.events().contains(&"scan".into()));
    rig.wait(Duration::from_millis(300));
    rig.tap((220.0, 110.0));
    rig.wait(Duration::from_millis(500));
    for code in [46, 24, 19, 19, 18, 46, 20, 57, 35, 24, 19, 31, 18, 28] {
        rig.press(code);
    }
    rig.until("the password", |_| {
        let joined = format!("join with {}", pretend::radio::PASSWORD);
        radio.events().contains(&joined)
    });
    rig.wait(Duration::from_millis(900));
    // The page of the network comes up by itself. Its last button is this one.
    rig.until("the way to sign in", |rig| {
        rig.color_at(395, 143) != rig.color_at(395, 172)
    });
    rig.tap((441.0, 143.0));
    rig.until("the page", |_| {
        std::fs::read_to_string(&opened).is_ok_and(|page| page.starts_with("http://"))
    });
}

#[test]
fn the_clock_opens_the_control_panel() {
    let mut rig = Rig::new(1);
    let _bar = Bar::start(&mut rig, "mode = 'desktop'\nhours = '24'");
    rig.until("the clock", |rig| {
        clock(rig).iter().any(|color| *color != BACKGROUND)
    });
    rig.wait(Duration::from_millis(200));
    rig.mouse_to(300.0, 100.0);
    rig.wait(Duration::from_millis(50));
    // Without the bar, as the clock can go on to the next minute at any time.
    let above_bar = |rig: &mut Rig| {
        let mut pixels = rig.pixels();
        pixels.truncate(((HEIGHT - 44) * WIDTH) as usize);
        pixels
    };
    let bare = above_bar(&mut rig);
    let at_clock = (WIDTH as f64 - 30.0, ON_BAR);
    let click = |rig: &mut Rig| {
        rig.mouse_to(at_clock.0, at_clock.1);
        rig.mouse_button(ButtonState::Pressed);
        rig.mouse_button(ButtonState::Released);
        rig.mouse_to(300.0, 100.0);
    };
    let is_open = |rig: &mut Rig| rig.color_at(WIDTH - 100, 300) != BACKGROUND;
    for _ in 0..2 {
        click(&mut rig);
        rig.until("the panel", is_open);
        // It is over the rest, so this is a click beside it.
        rig.wait(Duration::from_millis(100));
        click(&mut rig);
        rig.until("no panel", |rig| above_bar(rig) == bare);
    }
    rig.command(Command::ControlPanel);
    rig.until("the panel", is_open);
    rig.command(Command::ControlPanel);
    rig.until("no panel", |rig| above_bar(rig) == bare);
}

#[test]
fn notifications_come_out_of_the_bar() {
    let bus = pretend::Bus::new();
    let mut rig = Rig::new(1);
    let _bar = Bar::with_tray(&mut rig, "search = false", Some(&bus));
    let mut app = pretend::Sender::new(&bus);
    let red = rig.open(RED);
    let hint = |name: &'static str, value: zbus::zvariant::Value<'static>| [(name, value)].into();
    // Everything above the bar.
    let has_bubble = |rig: &mut Rig| rig.windows_at(330) != [RED] || rig.row_at(330)[300] != RED;

    // A tap on it is a tap on what the app wants.
    let first = app.say("One", &["default", "Open"], Default::default());
    rig.until("the bubble", has_bubble);
    rig.wait(Duration::from_millis(500));
    rig.tap((300.0, 330.0));
    rig.until("no bubble", |rig| !has_bubble(rig));
    assert_eq!(
        app.hear(),
        ("ActionInvoked".into(), first, "default".into())
    );
    assert_eq!(app.hear(), ("NotificationClosed".into(), first, "2".into()));

    // From elsewhere, it brings its window, which has a dot until then.
    rig.command(Command::FocusRight);
    rig.until("the empty screen", |rig| {
        rig.colors() == [BACKGROUND] && !rig.app.is_moving()
    });
    let bar = |rig: &mut Rig| rig.pixels().split_off(((HEIGHT - 44) * WIDTH) as usize);
    rig.wait(Duration::from_millis(300));
    let plain = bar(&mut rig);
    let is_shown = |rig: &mut Rig| rig.row_at(330).iter().any(|c| *c != BACKGROUND);
    app.say("Two", &["yes", "Yes"], Default::default());
    rig.until("the bubble", is_shown);
    rig.until("the dot", |rig| bar(rig) != plain);
    rig.wait(Duration::from_millis(500));
    // Pushed aside, it is still in the panel.
    rig.down(0, 250.0, 320.0);
    rig.slide((250.0, 320.0), (400.0, 320.0));
    rig.up(0);
    rig.until("no bubble", |rig| !is_shown(rig));
    assert!(bar(&mut rig) != plain);
    let open = |rig: &mut Rig| {
        rig.down(0, 300.0, 2.0);
        rig.slide((300.0, 2.0), (300.0, 200.0));
        rig.up(0);
        rig.wait(Duration::from_millis(900));
    };
    open(&mut rig);
    // Below the time, two rows of switches and the heading.
    let first_line = (300.0, 94.0 + 2.0 * 70.0 + 34.0 + 33.0);
    rig.tap(first_line);
    rig.until("the window", |rig| rig.colors() == [RED] && red.focused());
    assert_eq!(app.hear().0, "NotificationClosed");

    // The app can take it back.
    let third = app.say("Three", &[], Default::default());
    rig.until("the bubble", has_bubble);
    app.call("CloseNotification", &third);
    rig.until("no bubble", |rig| !has_bubble(rig));
    assert_eq!(app.hear(), ("NotificationClosed".into(), third, "3".into()));

    // Only what is critical disturbs.
    open(&mut rig);
    rig.tap((200.0, 110.0));
    rig.tap((20.0, 200.0));
    rig.until("no panel", |rig| rig.colors() == [RED]);
    app.say("Four", &[], Default::default());
    rig.wait(Duration::from_millis(500));
    assert!(!has_bubble(&mut rig));
    app.say("Five", &[], hint("urgency", 2_u8.into()));
    rig.until("the bubble", has_bubble);
}

/// Apps to start, each of which makes a file with its name in this directory.
fn some_apps(dir: &Path, names: &[&str]) -> tap_shell::Sources {
    std::fs::create_dir_all(dir.join("applications")).unwrap();
    for name in names {
        let exec = format!("touch {}/{name}", dir.display());
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n");
        std::fs::write(dir.join(format!("applications/{name}.desktop")), text).unwrap();
    }
    tap_shell::Sources {
        apps: tapdraw::Library::of(vec![dir.into()]),
        recent: Some(dir.join("recent")),
        pinned: Some(dir.join("pinned.toml")),
        ..Bar::sources(None)
    }
}

/// Without what would look for the real ones.
const ONLY_SEARCH: &str = "tray = false\nnotifications = false";
/// The second app in the list over the windows.
const SECOND_APP: (f64, f64) = (300.0, 230.0);
/// On Home, while nothing is pinned: the second app, the button to search, and where the fan
/// starts.
const SECOND_ON_HOME: (f64, f64) = (148.0, 250.0);
const TO_SEARCH: (f64, f64) = (480.0, 34.0);
const FAN: (f64, f64) = (300.0, 314.0);

impl Rig {
    fn press(&mut self, code: u32) {
        for state in [KeyState::Pressed, KeyState::Released] {
            self.app.key(Keycode::new(code + 8), state, 0);
        }
    }

    /// Wait until an app has started, and forget about it.
    fn until_started(&mut self, dir: &Path, name: &str) {
        self.until(name, |_| dir.join(name).exists());
        std::fs::remove_file(dir.join(name)).unwrap();
    }
}

#[test]
fn the_empty_screen_has_apps_to_start() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let (config, shown) = (dir.path().join("config"), dir.path().join("shown"));
    let command = format!("on-screen-keyboard = 'touch {}'", shown.display());
    std::fs::write(&config, command).unwrap();
    rig.app.watch_config(config);
    let sources = some_apps(dir.path(), &["Alpha", "Beta", "Gamma"]);
    let _bar = Bar::with_sources(&mut rig, ONLY_SEARCH, sources);
    let has_list = |rig: &mut Rig| rig.color_at(300, 300) != BACKGROUND;
    rig.until("the list", has_list);
    rig.wait(Duration::from_millis(200));
    rig.tap(SECOND_ON_HOME);
    rig.until_started(dir.path(), "Beta");
    // It is noted right after the start, which can be later than the app is done.
    let recent = || {
        let text = std::fs::read_to_string(dir.path().join("recent")).unwrap_or_default();
        let name = |line: &str| line.split('\t').next().unwrap_or_default().to_string();
        text.lines().map(name).collect::<Vec<_>>()
    };
    rig.until("the note", |_| recent() == ["Beta"]);

    // There is nothing else that wants the keys. G and Enter.
    rig.until("the keyboard", |rig| {
        rig.app.keyboard.current_focus().is_some()
    });
    rig.wait(Duration::from_millis(200));
    rig.press(34);
    rig.press(28);
    rig.until_started(dir.path(), "Gamma");
    rig.until("the note", |_| recent() == ["Gamma", "Beta"]);
    // Without a keyboard, there is one on the screen for the search.
    assert!(!shown.exists());
    rig.wait(Duration::from_millis(200));
    rig.tap(TO_SEARCH);
    rig.until("the on-screen keyboard", |_| shown.exists());
    // The list and the field make way for that.
    let above = |rig: &mut Rig| rig.color_at(300, HEIGHT - 44 - 120 - 40);
    let keys = Client::start_as(&rig.app, BLUE, Kind::Keys);
    rig.until("the keys", |rig| rig.color_at(300, 300) == BLUE);
    rig.until("the field above them", |rig| above(rig) != BACKGROUND);
    drop(keys);
    rig.until("the keys to go", |rig| rig.color_at(300, 300) != BLUE);

    // It goes along with the windows, also under a finger.
    let red = rig.open(RED);
    rig.until("the window", |rig| rig.colors() == [RED] && red.focused());
    rig.wait(Duration::from_millis(300));
    rig.command(Command::FocusRight);
    rig.until("the list", |rig| has_list(rig) && !rig.app.is_moving());
    rig.wait(Duration::from_millis(300));
    rig.down(0, 200.0, 230.0);
    rig.slide((200.0, 230.0), (400.0, 230.0));
    rig.until("part of the window", |rig| rig.color_at(60, 100) == RED);
    assert!(rig.color_at(500, 100) != RED);
    rig.slide((400.0, 230.0), (560.0, 230.0));
    rig.up(0);
    rig.until("the window", |rig| rig.colors() == [RED] && red.focused());
    assert!(!dir.path().join("Alpha").exists());
}

#[test]
fn home_keeps_up_with_the_windows() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let sources = some_apps(dir.path(), &["Alpha", "Beta", "Gamma"]);
    let _bar = Bar::with_sources(&mut rig, ONLY_SEARCH, sources);
    let red = rig.open(RED);
    // It gets ready while nobody sees it.
    rig.wait(Duration::from_millis(500));
    rig.animate("[animations.slide]\nenabled = true");
    for command in [Command::FocusRight, Command::FocusLeft] {
        rig.command(command);
        let mut frames = 0;
        while rig.app.is_moving() {
            let position = rig.app.strip.position();
            rig.step();
            if rig.app.strip.position() == position {
                continue;
            }
            let row = rig.row_at(200);
            let window = row.iter().rposition(|color| *color == RED);
            let home = row.iter().position(|c| *c != RED && *c != BACKGROUND);
            if let Some(window) = window.filter(|window| window + 40 < row.len()) {
                // Its lists begin 12 pixels from the edge of its page.
                let gap = home.expect("Home to be there at once") - window;
                assert!((11..=15).contains(&gap), "{gap} at {position}");
                frames += 1;
            }
        }
        assert!(frames > 2);
    }
    // Keys go to the window again.
    rig.until("focus", |_| red.focused());
}

#[test]
fn lists_scroll_with_the_finger() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let names: Vec<String> = (10..70).map(|number| format!("App{number}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let sources = some_apps(dir.path(), &names);
    let _bar = Bar::with_sources(&mut rig, &format!("{ONLY_SEARCH}\nclock = false"), sources);
    let has_apps = |rig: &mut Rig| rig.color_at(300, 200) != BACKGROUND;
    // Part of the list, without its rounded corners.
    let part = |rig: &mut Rig, x: std::ops::Range<usize>, y: std::ops::Range<i32>| {
        let pixels = rig.pixels();
        let rows = pixels.chunks_exact(WIDTH as usize);
        let rows = rows.skip(y.start as usize).take(y.len());
        rows.flat_map(|row| row[x.clone()].to_vec())
            .collect::<Vec<_>>()
    };
    let check = |rig: &mut Rig, x: std::ops::Range<usize>, (top, end): (i32, i32)| {
        let from = (200.0, f64::from(end) - 10.0);
        rig.down(0, from.0, from.1);
        // The first part only tells what the finger wants.
        rig.slide(from, (from.0, from.1 - 20.0));
        rig.wait(Duration::from_millis(500));
        // Far enough for some that have not been painted yet.
        for step in 1..12 {
            let before = part(rig, x.clone(), top + 9..end);
            let y = from.1 - 20.0 - f64::from(step) * 9.0;
            rig.motion(0, from.0, y);
            // A debug build takes a while to paint more of the list.
            rig.until(&format!("step {step}"), |rig| {
                part(rig, x.clone(), top..end - 9) == before
            });
        }
        // Held still first, so that it does not go on by itself.
        rig.time += Duration::from_millis(500);
        rig.up(0);
    };
    rig.until("Home", has_apps);
    rig.wait(Duration::from_millis(300));
    for _ in 0..4 {
        check(&mut rig, 40..360, (100, 250));
    }
    // What is there can be tapped.
    let name = |dir: &Path| {
        let mut names = names.iter();
        names.find(|name| dir.join(name).exists()).copied()
    };
    rig.wait(Duration::from_millis(100));
    rig.tap((148.0, 180.0));
    rig.until("an app", |_| name(dir.path()).is_some());
    assert!(name(dir.path()) > Some("App20"));

    rig.wait(Duration::from_millis(200));
    rig.tap(TO_SEARCH);
    rig.wait(Duration::from_millis(500));
    for _ in 0..2 {
        check(&mut rig, 40..560, (100, 260));
    }
}

#[test]
fn home_makes_way_for_the_search() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let sources = some_apps(dir.path(), &["Alpha", "Beta", "Gamma"]);
    let settings = format!("{ONLY_SEARCH}\nmode = 'desktop'\nclock = false");
    let _bar = Bar::with_sources(&mut rig, &settings, sources);
    // Where the fan starts, or else the field.
    let below = |rig: &mut Rig| {
        let rows = rig.pixels();
        let from = (HEIGHT - 44 - 12 - 60) * WIDTH;
        rows[from as usize..(from + 60 * WIDTH) as usize].to_vec()
    };
    rig.until("the keyboard", |rig| {
        rig.app.keyboard.current_focus().is_some()
    });
    rig.wait(Duration::from_millis(300));
    rig.mouse_to(300.0, 20.0);
    rig.wait(Duration::from_millis(100));
    let before = below(&mut rig);
    let click = |rig: &mut Rig| {
        rig.mouse_to(TO_SEARCH.0, TO_SEARCH.1);
        rig.mouse_button(ButtonState::Pressed);
        rig.mouse_button(ButtonState::Released);
        rig.mouse_to(300.0, 20.0);
    };
    click(&mut rig);
    rig.until("the field", |rig| below(rig) != before);
    rig.wait(Duration::from_millis(200));
    rig.press(34);
    rig.press(28);
    rig.until_started(dir.path(), "Gamma");
    rig.until("Home", |rig| below(rig) == before);
    // Escape leads back as well.
    rig.wait(Duration::from_millis(200));
    click(&mut rig);
    rig.until("the field", |rig| below(rig) != before);
    rig.press(1);
    rig.until("Home", |rig| below(rig) == before);
}

#[test]
fn home_remembers_what_is_pinned_and_has_a_fan() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let sources = some_apps(dir.path(), &["Alpha", "Beta", "Gamma"]);
    let _bar = Bar::with_sources(&mut rig, ONLY_SEARCH, sources);
    let is_home = |rig: &mut Rig| rig.color_at(300, 300) != BACKGROUND;
    rig.until("Home", is_home);
    rig.wait(Duration::from_millis(300));
    let pinned = || std::fs::read_to_string(dir.path().join("pinned.toml")).unwrap_or_default();

    // Hold an app, and take it to the pins.
    rig.down(0, SECOND_ON_HOME.0, SECOND_ON_HOME.1);
    rig.wait(Duration::from_millis(600));
    rig.slide(SECOND_ON_HOME, (100.0, 140.0));
    rig.up(0);
    rig.until("the pin", |_| pinned() == "[[pin]]\napp = \"Beta\"\n");
    rig.wait(Duration::from_millis(200));
    rig.tap((63.0, 150.0));
    rig.until_started(dir.path(), "Beta");

    // From the pad to the only category, to its last app, and let go.
    rig.wait(Duration::from_millis(200));
    rig.down(0, FAN.0, FAN.1);
    rig.slide(FAN, (300.0, 172.0));
    rig.slide((300.0, 172.0), (372.0, 73.0));
    rig.wait(Duration::from_millis(200));
    assert!(!dir.path().join("Gamma").exists());
    rig.up(0);
    rig.until_started(dir.path(), "Gamma");
    assert!(!dir.path().join("Alpha").exists());
}

#[test]
fn two_apps_open_side_by_side() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let sources = some_apps(dir.path(), &["Alpha", "Beta", "Gamma"]);
    let pinned = dir.path().join("pinned.toml");
    std::fs::write(&pinned, "[[pin]]\npair = ['Alpha', 'Beta']\n").unwrap();
    let _bar = Bar::with_sources(&mut rig, ONLY_SEARCH, sources);
    let is_home = |rig: &mut Rig| rig.color_at(300, 300) != BACKGROUND;
    rig.until("Home", is_home);
    rig.wait(Duration::from_millis(300));
    rig.tap((100.0, 150.0));
    rig.until_started(dir.path(), "Alpha");
    rig.until_started(dir.path(), "Beta");
    // Whichever is faster, the first one is on the left.
    let _beta = Client::start_as(&rig.app, RED, Kind::Of("Beta"));
    rig.until("Beta", |rig| rig.windows_at(100) == [RED]);
    rig.wait(Duration::from_millis(200));
    let alpha = Client::start_as(&rig.app, GREEN, Kind::Of("Alpha"));
    let are_together = |rig: &mut Rig| {
        !rig.app.is_moving()
            && rig.windows_at(100) == [GREEN, RED]
            && rig.app.strip.pages().len() == 1
    };
    rig.until("both", are_together);

    // From Home, they only come back.
    rig.wait(Duration::from_millis(300));
    rig.command(Command::FocusRight);
    rig.command(Command::FocusRight);
    rig.until("Home", |rig| {
        !rig.app.is_moving() && rig.windows_at(100).is_empty()
    });
    rig.wait(Duration::from_millis(300));
    rig.tap((100.0, 150.0));
    rig.until("both", are_together);
    assert!(!dir.path().join("Alpha").exists() && !dir.path().join("Beta").exists());

    // What was closed is in Recents, which also start it.
    drop(alpha);
    let recent = || std::fs::read_to_string(dir.path().join("recent")).unwrap_or_default();
    rig.until("the note", |_| recent().starts_with("Alpha\t"));
    rig.until("the other", |rig| rig.windows_at(100) == [RED]);
    rig.command(Command::FocusRight);
    rig.until("Home", |rig| {
        !rig.app.is_moving() && rig.windows_at(100).is_empty()
    });
    rig.wait(Duration::from_millis(300));
    rig.tap((480.0, 140.0));
    rig.until_started(dir.path(), "Alpha");

    // The other one is there already, and this one gives its window a name of its own.
    rig.wait(Duration::from_millis(300));
    rig.tap((100.0, 150.0));
    rig.until_started(dir.path(), "Alpha");
    let _alpha = Client::start(&rig.app, GREEN);
    rig.until("both", are_together);
    assert!(!dir.path().join("Beta").exists());
}

#[test]
fn pairs_can_be_pinned_in_the_overview() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let sources = some_apps(dir.path(), &["Alpha", "Beta"]);
    let _bar = Bar::with_sources(&mut rig, ONLY_SEARCH, sources);
    let pinned = || std::fs::read_to_string(dir.path().join("pinned.toml")).unwrap_or_default();
    let mut windows = Vec::new();
    for (color, kind) in [
        (RED, Kind::Of("Alpha")),
        (GREEN, Kind::Of("Beta")),
        (BLUE, Kind::Window),
    ] {
        windows.push(Client::start_as(&rig.app, color, kind));
        rig.until("the window", |rig| rig.windows_at(100) == [color]);
    }
    rig.command(Command::Overview);
    rig.app.overview.step(-2.0);
    rig.app.needs_redraw = true;
    rig.settle();
    tap_button(&mut rig, Button::PairWithNext);
    tap_button(&mut rig, Button::PinPair);
    let pin = "[[pin]]\npair = [\"Alpha\", \"Beta\"]\n";
    rig.until("the pin", |_| !pinned().is_empty());
    assert_eq!(pinned(), pin);
    // The button is for the opposite now.
    tap_button(&mut rig, Button::UnpinPair);
    rig.until("no pin", |_| !pinned().contains("Alpha"));
    tap_button(&mut rig, Button::PinPair);
    rig.until("the pin again", |_| pinned().contains("Alpha"));

    // It is still pinned when the overview opens the next time.
    rig.command(Command::Overview);
    rig.settle();
    rig.command(Command::Overview);
    rig.until("the button", |rig| {
        let mut buttons = rig.app.overview_buttons().into_iter();
        buttons.any(|shown| shown.button == Button::UnpinPair)
    });

    // An app that is not installed cannot be pinned.
    tap_button(&mut rig, Button::SplitApart);
    rig.app.move_focus(1);
    rig.settle();
    tap_button(&mut rig, Button::PairWithNext);
    rig.wait(Duration::from_millis(200));
    let buttons = rig.app.overview_buttons();
    assert_eq!(buttons.len(), 1);
    assert_eq!(buttons[0].button, Button::SplitApart);
}

#[test]
fn search_finds_windows_and_apps() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let sources = some_apps(dir.path(), &["Alpha", "Beta", "Gamma"]);
    let _bar = Bar::with_sources(&mut rig, ONLY_SEARCH, sources);
    let red = rig.open(RED);
    let _green = rig.open(GREEN);
    rig.until("the window", |rig| rig.colors() == [GREEN]);
    rig.wait(Duration::from_millis(300));
    let is_open = |rig: &mut Rig| rig.color_at(300, 300) != GREEN;

    let config = dir.path().join("config");
    let settings = "launcher = 'bar'\non-screen-keyboard = 'true'";
    std::fs::write(&config, settings).unwrap();
    rig.app.watch_config(config);

    // From the field over the previews.
    rig.open_previews();
    rig.tap((300.0, 208.0));
    rig.until("the search", |rig| {
        is_open(rig) && rig.app.exclusive_layer().is_some()
    });
    rig.wait(Duration::from_millis(500));
    rig.tap(SECOND_APP);
    rig.until_started(dir.path(), "Beta");
    rig.until("the window", |rig| rig.colors() == [GREEN]);

    // As the launcher of tapwm, which closes with a second time or beside it.
    for close in 0..3 {
        rig.command(Command::Launcher);
        rig.until("the search", is_open);
        rig.wait(Duration::from_millis(200));
        match close {
            0 => rig.command(Command::Launcher),
            1 => rig.tap((300.0, 20.0)),
            // Escape.
            _ => rig.press(1),
        }
        rig.until("the window", |rig| rig.colors() == [GREEN]);
    }
    // By the title of its window: F, F, 0 and Enter.
    rig.command(Command::Launcher);
    rig.until("the search", is_open);
    rig.until("the keyboard", |rig| rig.app.exclusive_layer().is_some());
    rig.wait(Duration::from_millis(300));
    for code in [33, 33, 11, 28] {
        rig.press(code);
    }
    rig.until("the other window", |rig| {
        rig.colors() == [RED] && red.focused()
    });
}

#[test]
fn each_monitor_has_its_own_bar() {
    let mut rig = Rig::new(1);
    let _bar = Bar::start(&mut rig, "");
    let _red = rig.open(RED);
    let monitor = rig.plug("A");
    let shows = |rig: &mut Rig| {
        let pixels = rig.pixels_of(monitor);
        let edge = (MONITOR.0 * (MONITOR.1 - 44)) as usize;
        pixels[edge..].iter().any(|color| *color != BACKGROUND)
    };
    rig.until("a bar on the monitor", shows);
    let _green = rig.open(GREEN);
    rig.command(Command::MoveToMonitor);
    rig.until("the window to move", |rig| {
        rig.colors_of(monitor) == [GREEN] && rig.colors() == [RED]
    });
    // This one is about the windows of the tablet.
    rig.open_previews();
    rig.until("one picture", |rig| rig.windows_at(PREVIEWS) == [RED]);
    backend::headless::disconnect(&mut rig.app, monitor);
    rig.settle();
}

// ---- The settings app ----

/// Everything that the settings app can write has to be fine for the program that reads it.
#[test]
fn the_settings_app_only_writes_what_the_programs_accept() {
    use tap_settings::{
        files::{Files, Val, Which},
        gestures::{self, Doing},
        pages::{Kind, FLOATING, ON_BAR, SETTINGS},
        regions::Area,
        shortcuts::{Button, Choice, For, KeysFor, Pad},
    };
    let dir = tempfile::tempdir().unwrap();
    let mut files = Files::new(dir.path());
    let check = |files: &Files, what: &str| {
        let text = |which| {
            let path = files.dir(which).join("config.toml");
            std::fs::read_to_string(path).unwrap_or_default()
        };
        let mut problems = Config::parse(&text(Which::Tapwm)).1;
        problems.extend(tap_shell::config::Config::parse(&text(Which::Shell), "").1);
        problems.extend(tapboard::config::Config::parse(&text(Which::Keyboard)).1);
        assert_eq!(problems, Vec::<String>::new(), "{what}");
    };
    for setting in SETTINGS {
        let values: Vec<Option<Val>> = match setting.kind {
            Kind::Switch => [true, false].map(|on| Some(Val::Bool(on))).into(),
            Kind::Slider { from, to, step, .. } => [from, from + step, to]
                .map(|value| Some(Val::Number(value)))
                .into(),
            Kind::Choice(choices) => choices.iter().map(|(_, value)| value.val()).collect(),
            Kind::Program(programs) => programs
                .iter()
                .map(|program| Some(Val::Text(program.command.into())))
                .collect(),
        };
        for value in values {
            files
                .set(setting.which, setting.key, value.as_ref())
                .unwrap();
            check(&files, &format!("{}: {value:?}", setting.key));
        }
    }
    files.add_region().unwrap();
    let area = Area {
        x: 33.3,
        y: 0.0,
        width: 66.7,
        height: 5.0,
    };
    files.set_region("Region 1", area).unwrap();
    files.rename_region("Region 1", "corner").unwrap();
    let groups = gestures::groups(&[]);
    let anywhere = groups.iter().flat_map(|group| &group.slots);
    let slots = anywhere.map(|(_, slot)| slot.clone());
    for slot in slots.chain(gestures::in_region("corner")) {
        for (action, _) in slot.actions() {
            files
                .set_gesture(&slot, &Doing::Action(action.to_string()))
                .unwrap();
            check(&files, &format!("{slot:?}: {action}"));
        }
    }
    // Every key of the pad, for a gesture, a pill and a shortcut with a name.
    let corner = gestures::in_region("corner").next().unwrap();
    let copy = For::App("emacs".into());
    for button in Pad::new(KeysFor::New, "").buttons {
        let Button::Key(key) = button else { continue };
        let keys = format!("Ctrl+{key}");
        let doing = Doing::Shortcut(keys.clone());
        files.set_gesture(&corner, &doing).unwrap();
        files.add_to_list(Which::Shell, ON_BAR, key).unwrap();
        files.set_keys("Copy", &copy, Choice::Keys(keys)).unwrap();
    }
    for choice in [Choice::Nothing, Choice::Same] {
        files.set_keys("Copy", &For::Terminals, choice).unwrap();
        check(&files, "keys");
    }
    let floating = |files: &Files| {
        let text = std::fs::read_to_string(files.dir(Which::Tapwm).join("config.toml"));
        Config::parse(&text.unwrap()).0.floating_apps
    };
    files
        .add_to_list(FLOATING.which, FLOATING.key, "maps")
        .unwrap();
    assert_eq!(floating(&files), ["maps"]);
    files.remove_region("corner").unwrap();
    check(&files, "no region");
    files.add_to_list(Which::Tapwm, "startup", "mako").unwrap();
    let picture = Val::Text("/a.jpg".into());
    files
        .set(Which::Tapwm, "wallpaper", Some(&picture))
        .unwrap();
    check(&files, "the rest");
}

#[test]
fn a_finger_changes_a_setting_in_the_settings_app() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().to_path_buf();
    let mut rig = Rig::new(1);
    let stream = UnixStream::connect(runtime_dir().join(&rig.app.socket_name)).unwrap();
    let app = std::thread::spawn(move || {
        let connection = Connection::from_socket(stream).unwrap();
        let _ = tap_settings::run(&connection, &base, Some(tap_settings::pages::Page::Screen));
    });
    // The first row is below the header and a heading, in a window that has no list beside it. A
    // setting of tapwm can always be used, whatever else is installed.
    let (x, y) = (f64::from(WIDTH) / 2.0, 72.0 + 48.0 + 30.0);
    rig.until("the window", |rig| rig.color_at(5, 5) == 0x252125);
    rig.settle();
    rig.down(0, x, y);
    rig.up(0);
    let path = dir.path().join("tapwm/config.toml");
    rig.until("the change", |_| path.exists());
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text, "auto-rotate = false\n");

    // Something else changes it back, and the next tap knows about it.
    std::fs::write(&path, "auto-rotate = true # mine\n").unwrap();
    rig.settle();
    rig.down(0, x, y);
    rig.up(0);
    rig.until("the second change", |_| {
        std::fs::read_to_string(&path).unwrap() == "auto-rotate = false # mine\n"
    });

    // The cross in the corner.
    rig.settle();
    rig.down(0, f64::from(WIDTH) - 30.0, 36.0);
    rig.up(0);
    rig.until("the end", |_| app.is_finished());
}

#[test]
fn a_wallpaper_that_is_not_there_is_reported() {
    let rig = Rig::new(1);
    let (config, problems) = Config::parse("wallpaper = '/nowhere/a.jpg'");
    assert_eq!(problems, Vec::<String>::new());
    let problem = rig.app.wallpaper_problem(&config).unwrap();
    assert!(problem.contains("/nowhere/a.jpg"), "{problem}");
    assert_eq!(rig.app.wallpaper_problem(&Config::default()), None);
}

#[test]
fn tapboard_takes_a_new_size_while_it_shows() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("config.toml");
    let mut rig = Rig::new(1);
    let watch = tapboard::config::Watch::new(&settings);
    start_tapboard_watching(&mut rig, Some(watch));
    let whole = rig.app.output_size().h;
    std::fs::write(&settings, "height = 150\ntheme = 'light'").unwrap();
    rig.until("the new height", |rig| rig.app.usable.size.h == whole - 150);
    let colors = tapboard::config::Config::default().light_colors;
    let [blue, green, red, _] = colors.background();
    let light = u32::from_be_bytes([0, red, green, blue]);
    rig.until("the light colors", |rig| rig.color_at(300, 398) == light);

    // The left end of a key with nothing written there.
    assert_ne!(rig.color_at(45, 265), light);
    std::fs::write(
        &settings,
        "height = 150\ntheme = 'light'\nside-margin = 100",
    )
    .unwrap();
    rig.until("the new margins", |rig| {
        rig.color_at(45, 265) == light && rig.color_at(115, 265) != light
    });
}

#[test]
fn the_panel_at_the_clock_makes_way_for_the_on_screen_keyboard() {
    let bus = pretend::Bus::new();
    let (radio, _services) = pretend::radio::Radio::start(&bus);
    *radio.wifi.lock().unwrap() = true;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, own_tapboard()).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    let settings = "tray = false\nnotifications = false\nsearch = false\ntablet-clock = true";
    let _bar = Bar::with_sources(&mut rig, settings, Bar::sources(Some(&bus)));
    let _red = rig.open(RED);
    rig.until("the window", |rig| rig.colors() == [RED]);
    rig.wait(Duration::from_millis(500));

    rig.tap((f64::from(WIDTH) - 40.0, ON_BAR));
    rig.until("the panel", |rig| rig.color_at(366, 300) != RED);
    rig.wait(Duration::from_millis(300));
    // The networks, and there the one that is hidden, whose name has to be typed.
    rig.tap((339.0, 160.0));
    // It is the second one as soon as the other one is found.
    rig.until("both networks", |rig| {
        let row = rig.row_at(164);
        row[210..300].iter().any(|color| color & 0xff > 0xa0)
    });
    let is_at_top = |rig: &mut Rig| rig.color_at(366, 12) != RED;
    assert!(!is_at_top(&mut rig));
    rig.tap((300.0, 174.0));
    // The keyboard is above the bar, and as wide as the screen.
    let has_keys = |rig: &mut Rig| rig.color_at(60, 300) != RED;
    rig.until("both", |rig| is_at_top(rig) && has_keys(rig));
    rig.wait(Duration::from_millis(300));
    // Back to the networks.
    rig.tap((181.0, 48.0));
    rig.until("the panel at the clock", |rig| !is_at_top(rig));
}
