//! Minimal Wayland test client driving protocols used by the integration tests.

use std::{
    net::Shutdown,
    os::{fd::AsFd, unix::net::UnixStream},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::Duration,
};

use tapwm::App;
use wayland_client::{
    delegate_noop, event_created_child,
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region,
        wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface, wl_touch,
    },
    Connection, Dispatch, QueueHandle, WEnum,
};
use wayland_protocols::ext::{
    data_control::v1::client::{
        ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
        ext_data_control_manager_v1::ExtDataControlManagerV1,
        ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
        ext_data_control_source_v1::ExtDataControlSourceV1,
    },
    image_capture_source::v1::client::{
        ext_image_capture_source_v1::ExtImageCaptureSourceV1,
        ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
        ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
        ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
    },
    session_lock::v1::client::{
        ext_session_lock_manager_v1::ExtSessionLockManagerV1,
        ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
        ext_session_lock_v1::{self, ExtSessionLockV1},
    },
};
use wayland_protocols::wp::{
    alpha_modifier::v1::client::{
        wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1,
        wp_alpha_modifier_v1::WpAlphaModifierV1,
    },
    commit_timing::v1::client::{
        wp_commit_timer_v1::WpCommitTimerV1, wp_commit_timing_manager_v1::WpCommitTimingManagerV1,
    },
    fifo::v1::client::{wp_fifo_manager_v1::WpFifoManagerV1, wp_fifo_v1::WpFifoV1},
    keyboard_shortcuts_inhibit::zv1::client::{
        zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
        zwp_keyboard_shortcuts_inhibitor_v1::{self, ZwpKeyboardShortcutsInhibitorV1},
    },
    pointer_constraints::zv1::client::{
        zwp_confined_pointer_v1::{self, ZwpConfinedPointerV1},
        zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
        zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
    },
    pointer_gestures::zv1::client::{
        zwp_pointer_gesture_hold_v1::{self, ZwpPointerGestureHoldV1},
        zwp_pointer_gesture_pinch_v1::{self, ZwpPointerGesturePinchV1},
        zwp_pointer_gesture_swipe_v1::{self, ZwpPointerGestureSwipeV1},
        zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
    },
    presentation_time::client::{
        wp_presentation::WpPresentation,
        wp_presentation_feedback::{self, WpPresentationFeedback},
    },
    relative_pointer::zv1::client::{
        zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
    },
    single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
    tablet::zv2::client::{
        zwp_tablet_manager_v2::ZwpTabletManagerV2,
        zwp_tablet_pad_v2::ZwpTabletPadV2,
        zwp_tablet_seat_v2::{self, ZwpTabletSeatV2},
        zwp_tablet_tool_v2::{self, ZwpTabletToolV2},
        zwp_tablet_v2::ZwpTabletV2,
    },
    text_input::zv3::client::{
        zwp_text_input_manager_v3::ZwpTextInputManagerV3,
        zwp_text_input_v3::{self, ZwpTextInputV3},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols::xdg::{
    activation::v1::client::{
        xdg_activation_token_v1::{self, XdgActivationTokenV1},
        xdg_activation_v1::XdgActivationV1,
    },
    dialog::v1::client::{xdg_dialog_v1::XdgDialogV1, xdg_wm_dialog_v1::XdgWmDialogV1},
    foreign::{
        zv1::client::{zxdg_imported_v1::ZxdgImportedV1, zxdg_importer_v1::ZxdgImporterV1},
        zv2::client::{
            zxdg_exported_v2::{self, ZxdgExportedV2},
            zxdg_exporter_v2::ZxdgExporterV2,
        },
    },
    shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
    toplevel_icon::v1::client::{
        xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1,
        xdg_toplevel_icon_v1::XdgToplevelIconV1,
    },
};
use wayland_protocols_misc::{
    zwp_input_method_v2::client::{
        zwp_input_method_keyboard_grab_v2::{self, ZwpInputMethodKeyboardGrabV2},
        zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
        zwp_input_method_v2::{self, ZwpInputMethodV2},
        zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
    },
    zwp_virtual_keyboard_v1::client::{
        zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
        zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
    },
};
use wayland_protocols_wlr::{
    foreign_toplevel::v1::client::{
        zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
        zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
    },
    layer_shell::v1::client::{
        zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
        zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
    },
    output_power_management::v1::client::{
        zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1,
        zwlr_output_power_v1::{self, ZwlrOutputPowerV1},
    },
    screencopy::v1::client::{
        zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
        zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
    },
};

use super::rig::runtime_dir;

/// As Linux counts keys.
pub(super) const ENTER: u32 = 28;

pub(super) type Task = Box<dyn FnOnce(&mut ClientState, &QueueHandle<ClientState>) + Send>;

#[derive(Default)]
pub(super) struct Log {
    /// Something for the client to do.
    pub(super) task: Option<Task>,
    pub(super) events: Vec<String>,
    pub(super) size: (i32, i32),
    pub(super) focused: bool,
    pub(super) modifiers: u32,
    /// Keys as "modifiers +code" when pressed or "-code" when let go.
    pub(super) keys: Vec<String>,
    /// Open windows as a taskbar sees them: title, and whether it is active.
    pub(super) windows: Vec<(ZwlrForeignToplevelHandleV1, String, bool)>,
    /// A lock screen should unlock.
    pub(super) unlock: bool,
    /// A window for the taskbar to switch to.
    pub(super) switch_to: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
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
pub(super) enum Dialog {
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
pub(super) static EXPORTED: Mutex<String> = Mutex::new(String::new());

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

pub(super) struct Client {
    pub(super) log: Arc<Mutex<Log>>,
    stop: Arc<AtomicBool>,
    stream: UnixStream,
    thread: Option<JoinHandle<()>>,
}

pub(super) struct ClientState {
    pub(super) color: u32,
    pub(super) log: Arc<Mutex<Log>>,
    pub(super) compositor: Option<wl_compositor::WlCompositor>,
    pub(super) shm: Option<wl_shm::WlShm>,
    pub(super) wm_base: Option<xdg_wm_base::XdgWmBase>,
    pub(super) layer_shell: Option<ZwlrLayerShellV1>,
    pub(super) toplevels: Option<ZwlrForeignToplevelManagerV1>,
    pub(super) seat: Option<wl_seat::WlSeat>,
    /// The first one is the tablet's.
    pub(super) outputs: Vec<wl_output::WlOutput>,
    pub(super) lock_manager: Option<ExtSessionLockManagerV1>,
    pub(super) lock: Option<ExtSessionLockV1>,
    pub(super) lock_surfaces: Vec<(ExtSessionLockSurfaceV1, wl_surface::WlSurface)>,
    pub(super) kind: Kind,
    pub(super) presentation: Option<WpPresentation>,
    pub(super) fifos: Option<WpFifoManagerV1>,
    /// What `queue` uses.
    pub(super) fifo: Option<WpFifoV1>,
    pub(super) timers: Option<WpCommitTimingManagerV1>,
    /// What `draw_at` uses.
    pub(super) timer: Option<WpCommitTimerV1>,
    pub(super) single_pixels: Option<WpSinglePixelBufferManagerV1>,
    pub(super) viewporter: Option<WpViewporter>,
    pub(super) alpha_modifier: Option<WpAlphaModifierV1>,
    /// What `fade` uses.
    pub(super) opacity: Option<WpAlphaModifierSurfaceV1>,
    pub(super) dialogs: Option<XdgWmDialogV1>,
    pub(super) icons: Option<XdgToplevelIconManagerV1>,
    pub(super) constraints: Option<ZwpPointerConstraintsV1>,
    pub(super) relative: Option<ZwpRelativePointerManagerV1>,
    pub(super) shortcuts: Option<ZwpKeyboardShortcutsInhibitManagerV1>,
    pub(super) inhibitor: Option<ZwpKeyboardShortcutsInhibitorV1>,
    /// What `hold_pointer` uses.
    pub(super) mouse: Option<wl_pointer::WlPointer>,
    pub(super) locked: Option<ZwpLockedPointerV1>,
    pub(super) activation: Option<XdgActivationV1>,
    pub(super) exporter: Option<ZxdgExporterV2>,
    pub(super) toplevel: Option<xdg_toplevel::XdgToplevel>,
    /// Of the last finger that landed.
    pub(super) touch_serial: u32,
    pub(super) importer: Option<ZxdgImporterV1>,
    pub(super) surface: Option<wl_surface::WlSurface>,
    pub(super) layer: Option<ZwlrLayerSurfaceV1>,
    pub(super) shell: Shell,
}

/// What `Kind::Shell` uses.
#[derive(Default)]
pub(super) struct Shell {
    pub(super) power: Option<ZwlrOutputPowerManagerV1>,
    pub(super) clipboard: Option<ExtDataControlManagerV1>,
    pub(super) screenshots: Option<ZwlrScreencopyManagerV1>,
    /// Only take pictures when something changed.
    pub(super) wait: bool,
    pub(super) picture: Option<std::fs::File>,
    pub(super) recorder: Option<ExtImageCopyCaptureManagerV1>,
    pub(super) sources: Option<ExtOutputImageCaptureSourceManagerV1>,
    pub(super) recording: Option<ExtImageCopyCaptureSessionV1>,
    /// What the recording is written to, as wide as the screen.
    pub(super) buffer: Option<(wl_buffer::WlBuffer, std::fs::File)>,
    pub(super) text: Option<ZwpTextInputV3>,
    pub(super) input_method: Option<ZwpInputMethodV2>,
    pub(super) grab: Option<ZwpInputMethodKeyboardGrabV2>,
    pub(super) keyboard: Option<ZwpVirtualKeyboardV1>,
}

impl Client {
    pub(super) fn start(app: &App, color: u32) -> Self {
        Self::start_as(app, color, Kind::Window)
    }

    pub(super) fn start_as(app: &App, color: u32, kind: Kind) -> Self {
        Self::connect(&runtime_dir().join(&app.socket_name), color, kind)
    }

    pub(super) fn connect(socket: &Path, color: u32, kind: Kind) -> Self {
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

    pub(super) fn events(&self) -> Vec<String> {
        self.log.lock().unwrap().events.clone()
    }

    pub(super) fn size(&self) -> (i32, i32) {
        self.log.lock().unwrap().size
    }

    /// Windows seen by a taskbar.
    pub(super) fn windows(&self) -> Vec<(String, bool)> {
        let log = self.log.lock().unwrap();
        log.windows.iter().map(|w| (w.1.clone(), w.2)).collect()
    }

    pub(super) fn run(
        &self,
        task: impl FnOnce(&mut ClientState, &QueueHandle<ClientState>) + Send + 'static,
    ) {
        self.log.lock().unwrap().task = Some(Box::new(task));
    }

    pub(super) fn focused(&self) -> bool {
        self.log.lock().unwrap().focused
    }

    /// Drop the connection without any goodbye, as a crashing app would.
    pub(super) fn kill(&mut self) {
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
    pub(super) fn draw(&self, qh: &QueueHandle<Self>) {
        let state = self;
        let (w, h) = state.log.lock().unwrap().size;
        let buffer = state.buffer(state.color, (w, h), qh);
        let surface = state.surface.as_ref().unwrap();
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, w, h);
        surface.commit();
    }

    /// Draw this color once the last one that was queued has been on the screen.
    pub(super) fn queue(&mut self, color: u32, qh: &QueueHandle<Self>) {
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
    pub(super) fn draw_at(
        &mut self,
        color: u32,
        (seconds, nanos): (u64, u32),
        qh: &QueueHandle<Self>,
    ) {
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
    pub(super) fn fill(&self, [r, g, b, a]: [u32; 4], qh: &QueueHandle<Self>) {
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
    pub(super) fn fade(&mut self, factor: Option<u32>, qh: &QueueHandle<Self>) {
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
    pub(super) fn take_shortcuts(&mut self, qh: &QueueHandle<Self>) {
        let (surface, seat) = (self.surface.as_ref().unwrap(), self.seat.as_ref().unwrap());
        let shortcuts = self.shortcuts.as_ref().unwrap();
        self.inhibitor = Some(shortcuts.inhibit_shortcuts(surface, seat, qh, ()));
    }

    /// Lock the mouse pointer, or keep it within a part of the window, and watch how it moves.
    pub(super) fn hold_pointer(
        &mut self,
        area: Option<[i32; 4]>,
        life: Lifetime,
        qh: &QueueHandle<Self>,
    ) {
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
    pub(super) fn set_icon(&self, color: Option<u32>, qh: &QueueHandle<Self>) {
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

    pub(super) fn buffer(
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
    pub(super) fn note(&self, event: String) {
        self.log.lock().unwrap().events.push(event);
    }
}

pub(super) fn write_at(text: &ZwpTextInputV3, x: i32, y: i32) {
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
