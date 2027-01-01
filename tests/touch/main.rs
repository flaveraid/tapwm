//! Runs the whole compositor in memory with real Wayland clients and pretend
//! fingers, then checks what is on screen and what the clients were told.

use std::{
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
        pointer::{AxisFrame, GesturePinchUpdateEvent, RelativeMotionEvent},
        SeatHandler,
    },
    reexports::calloop::EventLoop,
    utils::{Serial, SERIAL_COUNTER},
    wayland::seat::WaylandFocus,
};
use tapwm::{
    backend::{self, Backend},
    config::{ActionKind, Command, Config},
    input::{Shortcut, TouchpadGesture},
    monitors::MonitorId,
    overview_buttons::{Button, Shown},
    shortcuts::{Outcome, Target},
    App, Options,
};
use wayland_client::{
    delegate_noop, event_created_child,
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region,
        wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface, wl_touch,
    },
    Connection, Dispatch, QueueHandle, WEnum,
};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, ExtSessionLockV1},
};
use wayland_protocols::wp::alpha_modifier::v1::client::{
    wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1, wp_alpha_modifier_v1::WpAlphaModifierV1,
};
use wayland_protocols::wp::commit_timing::v1::client::{
    wp_commit_timer_v1::WpCommitTimerV1, wp_commit_timing_manager_v1::WpCommitTimingManagerV1,
};
use wayland_protocols::wp::fifo::v1::client::{
    wp_fifo_manager_v1::WpFifoManagerV1, wp_fifo_v1::WpFifoV1,
};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
    zwp_keyboard_shortcuts_inhibitor_v1::{self, ZwpKeyboardShortcutsInhibitorV1},
};
use wayland_protocols::wp::pointer_constraints::zv1::client::{
    zwp_confined_pointer_v1::{self, ZwpConfinedPointerV1},
    zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
    zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
};
use wayland_protocols::wp::pointer_gestures::zv1::client::{
    zwp_pointer_gesture_hold_v1::{self, ZwpPointerGestureHoldV1},
    zwp_pointer_gesture_pinch_v1::{self, ZwpPointerGesturePinchV1},
    zwp_pointer_gesture_swipe_v1::{self, ZwpPointerGestureSwipeV1},
    zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
};
use wayland_protocols::wp::presentation_time::client::{
    wp_presentation::WpPresentation,
    wp_presentation_feedback::{self, WpPresentationFeedback},
};
use wayland_protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
    zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
};
use wayland_protocols::wp::security_context::v1::client::{
    wp_security_context_manager_v1::WpSecurityContextManagerV1,
    wp_security_context_v1::WpSecurityContextV1,
};
use wayland_protocols::wp::single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1;
use wayland_protocols::wp::tablet::zv2::client::{
    zwp_tablet_manager_v2::ZwpTabletManagerV2,
    zwp_tablet_pad_v2::ZwpTabletPadV2,
    zwp_tablet_seat_v2::{self, ZwpTabletSeatV2},
    zwp_tablet_tool_v2::{self, ZwpTabletToolV2},
    zwp_tablet_v2::ZwpTabletV2,
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ZwpTextInputV3},
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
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
use wayland_protocols::xdg::toplevel_icon::v1::client::{
    xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1, xdg_toplevel_icon_v1::XdgToplevelIconV1,
};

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
    /// Shows 100 by 30 pixels of suggestions for a text field, and takes its keys. It has
    /// no use for Enter, so it types that itself.
    InputMethod,
    /// 100 pixels high at the bottom, keeps the keyboard to itself.
    Launcher,
    /// Takes room at the bottom, as an on-screen keyboard does.
    Keys,
    /// 40 pixels high at the top, windows make room for it.
    Panel,
    /// The same, but takes a while to draw.
    SlowPanel,
    /// Fills the screen, below everything.
    Wallpaper,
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
    /// The same as `Fixed`, but it asks for pens.
    Drawing,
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
    presentation: Option<WpPresentation>,
    fifos: Option<WpFifoManagerV1>,
    /// What `queue` uses.
    fifo: Option<WpFifoV1>,
    timers: Option<WpCommitTimingManagerV1>,
    /// What `draw_at` uses.
    timer: Option<WpCommitTimerV1>,
    single_pixels: Option<WpSinglePixelBufferManagerV1>,
    viewporter: Option<WpViewporter>,
    alpha_modifier: Option<WpAlphaModifierV1>,
    /// What `fade` uses.
    opacity: Option<WpAlphaModifierSurfaceV1>,
    dialogs: Option<XdgWmDialogV1>,
    icons: Option<XdgToplevelIconManagerV1>,
    constraints: Option<ZwpPointerConstraintsV1>,
    relative: Option<ZwpRelativePointerManagerV1>,
    shortcuts: Option<ZwpKeyboardShortcutsInhibitManagerV1>,
    inhibitor: Option<ZwpKeyboardShortcutsInhibitorV1>,
    /// What `hold_pointer` uses.
    mouse: Option<wl_pointer::WlPointer>,
    locked: Option<ZwpLockedPointerV1>,
    activation: Option<XdgActivationV1>,
    exporter: Option<ZxdgExporterV2>,
    toplevel: Option<xdg_toplevel::XdgToplevel>,
    /// Of the last finger that landed.
    touch_serial: u32,
    importer: Option<ZxdgImporterV1>,
    surface: Option<wl_surface::WlSurface>,
    layer: Option<ZwlrLayerSurfaceV1>,
    shell: Shell,
}

/// What `Kind::Shell` uses.
#[derive(Default)]
struct Shell {
    power: Option<ZwlrOutputPowerManagerV1>,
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
    text: Option<ZwpTextInputV3>,
    input_method: Option<ZwpInputMethodV2>,
    grab: Option<ZwpInputMethodKeyboardGrabV2>,
    keyboard: Option<ZwpVirtualKeyboardV1>,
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
        presentation: None,
        fifos: None,
        fifo: None,
        timers: None,
        timer: None,
        single_pixels: None,
        viewporter: None,
        alpha_modifier: None,
        opacity: None,
        dialogs: None,
        icons: None,
        constraints: None,
        relative: None,
        shortcuts: None,
        inhibitor: None,
        mouse: None,
        locked: None,
        activation: None,
        exporter: None,
        toplevel: None,
        touch_serial: 0,
        importer: None,
        surface: None,
        layer: None,
        shell: Shell::default(),
    };
    queue.roundtrip(&mut state).unwrap();
    let surface = state.compositor.as_ref().unwrap().create_surface(&qh, ());
    if let Kind::Taskbar | Kind::Shell = kind {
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
            Kind::Dialog(Dialog::Fixed | Dialog::TitleBar | Dialog::Drawing) => {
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
            Kind::Wallpaper => (Layer::Background, Anchor::Top | Anchor::Bottom, 0),
            Kind::Launcher => (Layer::Overlay, Anchor::Bottom, 100),
            Kind::Keys => (Layer::Top, Anchor::Bottom, 120),
            _ => (Layer::Top, Anchor::Top, 40),
        };
        let shell = state.layer_shell.as_ref().unwrap();
        let layer = shell.get_layer_surface(&surface, None, layer, "test".into(), &qh, ());
        layer.set_anchor(edge | Anchor::Left | Anchor::Right);
        layer.set_size(0, height);
        match kind {
            Kind::Launcher => layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive),
            Kind::Wallpaper => layer.set_exclusive_zone(-1),
            _ => layer.set_exclusive_zone(height as i32),
        }
        state.layer = Some(layer);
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
            "wp_presentation" => state.presentation = Some(registry.bind(name, 2, qh, ())),
            "wp_fifo_manager_v1" => state.fifos = Some(registry.bind(name, 1, qh, ())),
            "wp_commit_timing_manager_v1" => {
                state.timers = Some(registry.bind(name, 1, qh, ()));
            }
            "wp_single_pixel_buffer_manager_v1" => {
                state.single_pixels = Some(registry.bind(name, 1, qh, ()));
            }
            "wp_viewporter" => state.viewporter = Some(registry.bind(name, 1, qh, ())),
            "wp_alpha_modifier_v1" => {
                state.alpha_modifier = Some(registry.bind(name, 1, qh, ()));
            }
            "xdg_wm_dialog_v1" => state.dialogs = Some(registry.bind(name, 1, qh, ())),
            "xdg_toplevel_icon_manager_v1" => state.icons = Some(registry.bind(name, 1, qh, ())),
            "zwp_pointer_constraints_v1" => {
                state.constraints = Some(registry.bind(name, 1, qh, ()));
            }
            "zwp_relative_pointer_manager_v1" => {
                state.relative = Some(registry.bind(name, 1, qh, ()));
            }
            "zwp_keyboard_shortcuts_inhibit_manager_v1" => {
                state.shortcuts = Some(registry.bind(name, 1, qh, ()));
            }
            "xdg_activation_v1" => state.activation = Some(registry.bind(name, 1, qh, ())),
            "zxdg_exporter_v2" => state.exporter = Some(registry.bind(name, 1, qh, ())),
            "zxdg_importer_v1" => state.importer = Some(registry.bind(name, 1, qh, ())),
            "zwlr_layer_shell_v1" => state.layer_shell = Some(registry.bind(name, 1, qh, ())),
            "wl_output" => state.outputs.push(registry.bind(name, 1, qh, ())),
            "ext_session_lock_manager_v1" => {
                state.lock_manager = Some(registry.bind(name, 1, qh, ()));
            }
            "wl_seat" => {
                state.seat = Some(registry.bind(name, 5, qh, ()));
            }
            "zwp_tablet_manager_v2" if matches!(state.kind, Kind::Dialog(Dialog::Drawing)) => {
                let manager: ZwpTabletManagerV2 = registry.bind(name, 1, qh, ());
                manager.get_tablet_seat(state.seat.as_ref().unwrap(), qh, ());
            }
            "zwp_pointer_gestures_v1" if matches!(state.kind, Kind::Window) => {
                let manager: ZwpPointerGesturesV1 = registry.bind(name, 3, qh, ());
                let pointer = state.seat.as_ref().unwrap().get_pointer(qh, ());
                manager.get_swipe_gesture(&pointer, qh, ());
                manager.get_pinch_gesture(&pointer, qh, ());
                manager.get_hold_gesture(&pointer, qh, ());
            }
            "zwlr_foreign_toplevel_manager_v1" if matches!(state.kind, Kind::Taskbar) => {
                state.toplevels = Some(registry.bind(name, 3, qh, ()));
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
        let buffer = state.buffer(state.color, (w, h), qh);
        let surface = state.surface.as_ref().unwrap();
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, w, h);
        surface.commit();
    }

    /// Draw this color once the last one that was queued has been on the screen.
    fn queue(&mut self, color: u32, qh: &QueueHandle<Self>) {
        let (fifos, surface) = (self.fifos.as_ref().unwrap(), self.surface.as_ref().unwrap());
        let fifo = self
            .fifo
            .get_or_insert_with(|| fifos.get_fifo(surface, qh, ()));
        fifo.wait_barrier();
        fifo.set_barrier();
        self.color = color;
        self.draw(qh);
    }

    /// Draw this color, but not before a time in seconds and nanoseconds.
    fn draw_at(&mut self, color: u32, (seconds, nanos): (u64, u32), qh: &QueueHandle<Self>) {
        let (timers, surface) = (
            self.timers.as_ref().unwrap(),
            self.surface.as_ref().unwrap(),
        );
        self.timer
            .get_or_insert_with(|| timers.get_timer(surface, qh, ()))
            .set_timestamp((seconds >> 32) as u32, seconds as u32, nanos);
        self.color = color;
        self.draw(qh);
    }

    /// Fill the surface with one stretched pixel, in parts of red, green, blue and alpha.
    fn fill(&self, [r, g, b, a]: [u32; 4], qh: &QueueHandle<Self>) {
        let (w, h) = self.log.lock().unwrap().size;
        let pixels = self.single_pixels.as_ref().unwrap();
        let buffer = pixels.create_u32_rgba_buffer(r, g, b, a, qh, ());
        let surface = self.surface.as_ref().unwrap();
        let viewport = self.viewporter.as_ref().unwrap();
        viewport.get_viewport(surface, qh, ()).set_destination(w, h);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, 1, 1);
        surface.commit();
    }

    /// Change the opacity of the surface without drawing it again. `None` stops changing it.
    fn fade(&mut self, factor: Option<u32>, qh: &QueueHandle<Self>) {
        let surface = self.surface.as_ref().unwrap();
        if let Some(factor) = factor {
            let modifier = self.alpha_modifier.as_ref().unwrap();
            self.opacity
                .get_or_insert_with(|| modifier.get_surface(surface, qh, ()))
                .set_multiplier(factor);
        } else if let Some(opacity) = self.opacity.take() {
            opacity.destroy();
        }
        surface.commit();
    }

    /// Ask for the keyboard shortcuts of tapwm.
    fn take_shortcuts(&mut self, qh: &QueueHandle<Self>) {
        let (surface, seat) = (self.surface.as_ref().unwrap(), self.seat.as_ref().unwrap());
        let shortcuts = self.shortcuts.as_ref().unwrap();
        self.inhibitor = Some(shortcuts.inhibit_shortcuts(surface, seat, qh, ()));
    }

    /// Lock the mouse pointer, or keep it within a part of the window, and watch how it moves.
    fn hold_pointer(&mut self, area: Option<[i32; 4]>, life: Lifetime, qh: &QueueHandle<Self>) {
        let mouse = self.mouse.get_or_insert_with(|| {
            let mouse = self.seat.as_ref().unwrap().get_pointer(qh, Watched);
            let relative = self.relative.as_ref().unwrap();
            relative.get_relative_pointer(&mouse, qh, ());
            mouse
        });
        let constraints = self.constraints.as_ref().unwrap();
        let surface = self.surface.as_ref().unwrap();
        if let Some([x, y, width, height]) = area {
            let region = self.compositor.as_ref().unwrap().create_region(qh, ());
            region.add(x, y, width, height);
            constraints.confine_pointer(surface, mouse, Some(&region), life, qh, ());
        } else {
            let lock = constraints.lock_pointer(surface, mouse, None, life, qh, ());
            // Replacing one that has ended must not take the new one away.
            if let Some(old) = self.locked.replace(lock) {
                old.destroy();
            }
        }
    }

    /// Give the window an icon of one color, or none, and let go of it at once.
    fn set_icon(&self, color: Option<u32>, qh: &QueueHandle<Self>) {
        let icons = self.icons.as_ref().unwrap();
        let sent = color.map(|color| {
            let icon = icons.create_icon(qh, ());
            let buffer = self.buffer(color, (32, 32), qh);
            icon.add_buffer(&buffer, 1);
            (icon, buffer)
        });
        let icon = sent.as_ref().map(|(icon, _)| icon);
        icons.set_icon(self.toplevel.as_ref().unwrap(), icon);
        if let Some((icon, buffer)) = sent {
            icon.destroy();
            buffer.destroy();
        }
        self.surface.as_ref().unwrap().commit();
    }

    fn buffer(
        &self,
        color: u32,
        (w, h): (i32, i32),
        qh: &QueueHandle<Self>,
    ) -> wl_buffer::WlBuffer {
        let state = self;
        let file = tempfile::tempfile().unwrap();
        // The renderer for tests can only fade what has an alpha channel.
        let color = color | 0xff00_0000;
        let pixels: Vec<u8> = (0..w * h).flat_map(|_| color.to_le_bytes()).collect();
        std::io::Write::write_all(&mut &file, &pixels).unwrap();
        let pool = state
            .shm
            .as_ref()
            .unwrap()
            .create_pool(file.as_fd(), w * h * 4, qh, ());
        pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, ())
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

impl Dispatch<ZwpPointerGestureSwipeV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwpPointerGestureSwipeV1,
        event: zwp_pointer_gesture_swipe_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_swipe_v1::Event;
        state.note(match event {
            Event::Begin { fingers, .. } => format!("swipe by {fingers}"),
            Event::End { cancelled, .. } => format!("swipe end {cancelled}"),
            Event::Update { dx, dy, .. } => format!("swipe {dx} {dy}"),
            _ => return,
        });
    }
}

impl Dispatch<ZwpPointerGesturePinchV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwpPointerGesturePinchV1,
        event: zwp_pointer_gesture_pinch_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_pinch_v1::Event;
        state.note(match event {
            Event::Begin { fingers, .. } => format!("pinch by {fingers}"),
            Event::End { cancelled, .. } => format!("pinch end {cancelled}"),
            Event::Update {
                dx,
                dy,
                scale,
                rotation,
                ..
            } => format!("pinch {dx} {dy} {scale} {rotation}"),
            _ => return,
        });
    }
}

impl Dispatch<ZwpPointerGestureHoldV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwpPointerGestureHoldV1,
        event: zwp_pointer_gesture_hold_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_hold_v1::Event;
        state.note(match event {
            Event::Begin { fingers, .. } => format!("hold by {fingers}"),
            Event::End { cancelled, .. } => format!("hold end {cancelled}"),
            _ => return,
        });
    }
}

impl Dispatch<ZwpTabletSeatV2, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &ZwpTabletSeatV2,
        _: zwp_tablet_seat_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(ClientState, ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (ZwpTabletV2, ()),
        zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (ZwpTabletToolV2, ()),
        zwp_tablet_seat_v2::EVT_PAD_ADDED_OPCODE => (ZwpTabletPadV2, ()),
    ]);
}

delegate_noop!(ClientState: ZwpPointerGesturesV1);
delegate_noop!(ClientState: ignore wl_pointer::WlPointer);
delegate_noop!(ClientState: ZwpPointerConstraintsV1);
delegate_noop!(ClientState: ZwpRelativePointerManagerV1);
delegate_noop!(ClientState: ZwpKeyboardShortcutsInhibitManagerV1);

impl Dispatch<ZwpKeyboardShortcutsInhibitorV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwpKeyboardShortcutsInhibitorV1,
        event: zwp_keyboard_shortcuts_inhibitor_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.note(match event {
            zwp_keyboard_shortcuts_inhibitor_v1::Event::Active => "has shortcuts".into(),
            _ => "lost shortcuts".into(),
        });
    }
}

/// A mouse pointer whose motion is noted.
struct Watched;

impl Dispatch<wl_pointer::WlPointer, Watched> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &Watched,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_pointer::Event::Motion { .. } = event {
            state.note("motion".into());
        }
    }
}

impl Dispatch<ZwpRelativePointerV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion {
            dx,
            dy,
            dx_unaccel,
            dy_unaccel,
            ..
        } = event
        {
            state.note(format!("by {dx} {dy}, raw {dx_unaccel} {dy_unaccel}"));
        }
    }
}

impl Dispatch<ZwpLockedPointerV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwpLockedPointerV1,
        event: zwp_locked_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.note(match event {
            zwp_locked_pointer_v1::Event::Locked => "locked".into(),
            _ => "unlocked".into(),
        });
    }
}

impl Dispatch<ZwpConfinedPointerV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwpConfinedPointerV1,
        event: zwp_confined_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.note(match event {
            zwp_confined_pointer_v1::Event::Confined => "confined".into(),
            _ => "unconfined".into(),
        });
    }
}
delegate_noop!(ClientState: ZwpTabletManagerV2);
delegate_noop!(ClientState: ignore ZwpTabletV2);
delegate_noop!(ClientState: ignore ZwpTabletPadV2);

impl Dispatch<ZwpTabletToolV2, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &ZwpTabletToolV2,
        event: zwp_tablet_tool_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_tablet_tool_v2::Event;
        let entry = match event {
            Event::ProximityIn { .. } => "near".into(),
            Event::ProximityOut => "far".into(),
            Event::Down { .. } => "down".into(),
            Event::Up => "up".into(),
            Event::Motion { x, y } => format!("at {x} {y}"),
            Event::Pressure { pressure } => format!("pressure {pressure}"),
            Event::Tilt { tilt_x, tilt_y } => format!("tilt {tilt_x} {tilt_y}"),
            Event::Button { button, state, .. } => {
                let pressed = state == WEnum::Value(zwp_tablet_tool_v2::ButtonState::Pressed);
                format!("button {}{button}", if pressed { '+' } else { '-' })
            }
            _ => return,
        };
        let events = &mut state.log.lock().unwrap().events;
        // The place comes along with all else that changes.
        if events.last() != Some(&entry) {
            events.push(entry);
        }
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

delegate_noop!(ClientState: ZwlrOutputPowerManagerV1);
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

delegate_noop!(ClientState: XdgWmDialogV1);
delegate_noop!(ClientState: XdgDialogV1);
delegate_noop!(ClientState: ignore XdgToplevelIconManagerV1);
delegate_noop!(ClientState: XdgToplevelIconV1);
delegate_noop!(ClientState: ZxdgExporterV2);
delegate_noop!(ClientState: ZxdgImporterV1);
impl Dispatch<WpPresentationFeedback, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_presentation_feedback::Event::Presented { refresh, flags, .. } => {
                let flags = flags.into_result().unwrap();
                state.note(format!("presented {refresh} {}", flags.bits()));
            }
            wp_presentation_feedback::Event::Discarded => state.note("discarded".into()),
            _ => {}
        }
    }
}
delegate_noop!(ClientState: ignore WpPresentation);
delegate_noop!(ClientState: WpFifoManagerV1);
delegate_noop!(ClientState: WpFifoV1);
delegate_noop!(ClientState: WpCommitTimingManagerV1);
delegate_noop!(ClientState: WpCommitTimerV1);
delegate_noop!(ClientState: WpSinglePixelBufferManagerV1);
delegate_noop!(ClientState: WpViewporter);
delegate_noop!(ClientState: WpAlphaModifierV1);
delegate_noop!(ClientState: WpAlphaModifierSurfaceV1);
delegate_noop!(ClientState: WpViewport);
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

    /// Whether the next frame of the screen in use will differ even if nothing else happens.
    fn is_moving(&self) -> bool {
        self.app.is_moving(self.app.monitors.in_use())
    }

    fn move_focus(&mut self, step: isize) {
        let now = self.app.now();
        self.app.monitors.in_use_mut().move_focus(step, now);
    }

    /// Give clients time to receive anything already sent, and let animations end.
    fn settle(&mut self) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(100) || self.is_moving() {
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
        self.app.settings.config.animations = config.animations;
        self.app
            .monitors
            .in_use_mut()
            .set_timings(&self.app.settings.config.animations);
    }

    fn open(&mut self, color: u32) -> Client {
        let client = Client::start(&self.app, color);
        self.until("window to fill the screen", |rig| {
            rig.colors() == [color] && !rig.app.monitors.in_use().strip.is_moving()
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
        self.pixels_of(self.app.monitors.tablet().id)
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
mod pen;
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
    let before = rig.app.monitors.in_use().usable.size.h;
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
        rig.app.monitors.in_use_mut().usable.size.h == before - 200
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
        let shown = rig
            .app
            .monitors
            .in_use()
            .overview_buttons(&rig.app.settings.config.overview, &rig.app.labels)
            .into_iter();
        let mut places = shown
            .filter(|shown| shown.button == wanted && shown.clip.contains(middle(shown)))
            .map(|shown| (shown.place, middle(&shown)));
        place = places.next();
        place.is_some() && !rig.app.monitors.in_use().overview.is_moving()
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
/// A pinch on a touchpad that got this large, and moved and turned a little.
fn zoomed(scale: f64) -> GesturePinchUpdateEvent {
    GesturePinchUpdateEvent {
        time: 0,
        delta: (1.0, 2.0).into(),
        scale,
        rotation: 10.0,
    }
}

fn open_dialog(rig: &mut Rig, color: u32, kind: Dialog) -> Client {
    let dialog = Client::start_as(&rig.app, color, Kind::Dialog(kind));
    rig.until("the dialog", |rig| {
        rig.color_at(300, 200) == color && dialog.focused() && !rig.is_moving()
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
        let way = smithay::utils::Point::from((x, y)) - self.app.input.pointer.current_location();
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
        self.app.shortcuts.terminals.library = tapdraw::Library::of(vec![dir.into()]);
        let app = self.open(RED);
        let terminal = Client::start_as(&self.app, GREEN, Kind::Of("org.example.Term"));
        self.until("the terminal", |_| terminal.focused());
        self.until("what it is", |rig| {
            matches!(
                rig.app.shortcuts.target,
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
    assert!(rig.app.monitors.in_use().overview.is_open());
    rig.until("the overview", |rig| {
        !rig.app.monitors.in_use().overview.is_moving()
    });
    rig.settle();
}
