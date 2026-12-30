//! Drives the real screens and input devices from a text console.
//!
//! Device access goes through libseat, which talks to seatd, elogind or
//! systemd-logind, whichever is running. Nothing here depends on systemd.

use std::{error::Error, path::PathBuf};

use smithay::{
    backend::{
        allocator::{
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
            Fourcc,
        },
        drm::{
            compositor::{FrameFlags, PrimaryPlaneElement},
            exporter::gbm::GbmFramebufferExporter,
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
            DrmDevice, DrmDeviceFd, DrmDeviceNotifier, DrmEvent, DrmEventMetadata as EventMetadata,
            DrmEventTime as EventTime, DrmNode, NodeType,
        },
        egl::{EGLContext, EGLDisplay},
        input::InputEvent,
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            element::RenderElement,
            gles::{GlesRenderer, GlesTexture},
            Color32F, ImportDma,
        },
        session::{libseat::LibSeatSession, Event as SessionEvent, Session},
        udev::{self, UdevBackend, UdevEvent},
    },
    input::keyboard::LedState,
    output::{Mode, PhysicalProperties, Subpixel},
    reexports::{
        drm::control::{connector, crtc, property, Device as _, ModeTypeFlags},
        input::{
            event::keyboard::{KeyState, KeyboardEventTrait},
            event::{
                switch::{Switch, SwitchState},
                DeviceEvent, EventTrait, SwitchEvent,
            },
            ClickMethod, Device as InputDevice, DeviceCapability, Event as LibinputEvent, Libinput,
        },
        rustix::fs::OFlags,
    },
    utils::DeviceFd,
    wayland::dmabuf::DmabufFeedbackBuilder,
};
use tap_profile::{Time, Track, IN_TIME, LATE};
use tracing::{info, warn};

use super::Backend;
use crate::{
    capture::{self, Canvases, Shot, Source, Taken},
    closing::Pictures,
    config::{RightClick, Touchpad},
    monitors::MonitorId,
    power_button,
    render::{self, Drawable, PointerIn},
    screen::plain_ramps,
    state::App,
    timing::Timed,
};

type Allocator = GbmAllocator<DrmDeviceFd>;
type Exporter = GbmFramebufferExporter<DrmDeviceFd>;

const COLOR_FORMATS: [Fourcc; 2] = [Fourcc::Xrgb8888, Fourcc::Argb8888];

pub struct Tty {
    pub session: LibSeatSession,
    pub renderer: GlesRenderer,
    /// Pictures for recordings of any screen.
    pub canvases: Canvases<GlesTexture>,
    // Dropped before the manager so they are released in order.
    screens: Vec<Screen>,
    manager: DrmOutputManager<Allocator, Exporter, (), DrmDeviceFd>,
    libinput: Libinput,
    touchpads: Vec<InputDevice>,
    /// These may have lights, such as the one for Caps Lock.
    keyboards: Vec<InputDevice>,
    /// False while another virtual terminal is showing.
    active: bool,
}

struct Screen {
    id: MonitorId,
    connector: connector::Handle,
    /// What the monitor calls itself, to notice when it is another one.
    model: Option<String>,
    drm: DrmOutput<Allocator, Exporter, (), DrmDeviceFd>,
    pictures: Pictures<GlesTexture>,
    /// When drawing the frame began that shows next, while someone records.
    began: Option<Time>,
    /// It was told to turn off.
    off: bool,
    /// Colours that a night light has set.
    gamma: Option<Vec<u16>>,
}

/// A graphics card with a connected screen.
struct Card {
    fd: DrmDeviceFd,
    device: DrmDevice,
    events: DrmDeviceNotifier,
}

/// The value of a property of a connector.
fn property_of(
    device: &DrmDevice,
    connector: connector::Handle,
    name: &[u8],
) -> Option<(property::Info, property::RawValue)> {
    let properties = device.get_properties(connector).ok()?;
    let mut found = properties
        .iter()
        .filter_map(|(id, value)| Some((device.get_property(*id).ok()?, *value)));
    found.find(|(info, _)| info.name().to_bytes() == name)
}

/// Some tablets have a panel that was made for a phone and is built in sideways.
fn panel_side_up(device: &DrmDevice, connector: connector::Handle) -> Option<&'static str> {
    let (info, value) = property_of(device, connector, b"panel orientation")?;
    let kind = info.value_type();
    let property::Value::Enum(Some(side)) = kind.convert_value(value) else {
        return None;
    };
    match side.name().to_bytes() {
        b"Upside Down" => Some("bottom-up"),
        b"Left Side Up" => Some("left-up"),
        b"Right Side Up" => Some("right-up"),
        _ => None,
    }
}

/// What a monitor calls itself.
fn model(device: &DrmDevice, connector: connector::Handle) -> Option<String> {
    let (info, value) = property_of(device, connector, b"EDID")?;
    let property::Value::Blob(blob) = info.value_type().convert_value(value) else {
        return None;
    };
    model_in_edid(&device.get_property_blob(blob).ok()?)
}

/// The data that a monitor describes itself with has four fields of 18 bytes, one of which
/// can be its name.
fn model_in_edid(edid: &[u8]) -> Option<String> {
    let mut fields = edid.get(54..126)?.chunks_exact(18);
    let name = fields.find(|field| field.starts_with(&[0, 0, 0, 0xfc]))?;
    let name = String::from_utf8_lossy(&name[5..]);
    let name = name.lines().next()?.trim();
    let is_fine = !name.is_empty() && !name.contains(char::is_control);
    is_fine.then(|| name.to_string())
}

/// The screens that are plugged in. The tablet's own panel comes first.
fn connected(device: &DrmDevice) -> Result<Vec<connector::Info>, Box<dyn Error>> {
    let mut connected: Vec<connector::Info> = device
        .resource_handles()?
        .connectors()
        .iter()
        .filter_map(|handle| device.get_connector(*handle, true).ok())
        .filter(|info| info.state() == connector::State::Connected && !info.modes().is_empty())
        .collect();
    connected.sort_by_key(|info| !is_built_in(info.interface()));
    Ok(connected)
}

pub fn init(app: &mut App) -> Result<(), Box<dyn Error>> {
    let (mut session, session_events) = LibSeatSession::new().map_err(|err| {
        format!("could not open a seat ({err}). Is seatd, elogind or systemd-logind running?")
    })?;
    let seat = session.seat();

    let card = open_card(&mut session, &seat)?;
    let gbm = GbmDevice::new(card.fd.clone())?;
    let renderer = create_renderer(gbm.clone())?;
    let node = DrmNode::from_file(&card.fd)?;
    let render_node = node.node_with_type(NodeType::Render).and_then(Result::ok);

    let formats = renderer.dmabuf_formats();
    let feedback =
        DmabufFeedbackBuilder::new(render_node.unwrap_or(node).dev_id(), formats).build()?;
    app.capture.offer_graphics_card(
        render_node.unwrap_or(node).dev_id(),
        renderer.egl_context().dmabuf_render_formats().iter(),
    );
    app.dmabuf_state
        .create_global_with_default_feedback::<App>(&app.display, &feedback);

    let manager = DrmOutputManager::new(
        card.device,
        GbmAllocator::new(
            gbm.clone(),
            GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
        ),
        GbmFramebufferExporter::new(gbm.clone(), render_node),
        Some(gbm),
        COLOR_FORMATS,
        renderer.egl_context().dmabuf_render_formats().clone(),
    );
    let mut libinput = Libinput::new_with_udev(LibinputSessionInterface::from(session.clone()));
    libinput
        .udev_assign_seat(&seat)
        .map_err(|()| "could not open input devices")?;

    app.loop_handle
        .insert_source(card.events, |event, metadata, app| {
            app.screen_event(event, metadata.as_ref());
        })
        .map_err(|err| err.error)?;
    app.loop_handle
        .insert_source(
            LibinputInputBackend::new(libinput.clone()),
            |event, _, app| {
                app.device_event(event);
            },
        )
        .map_err(|err| err.error)?;
    app.loop_handle
        .insert_source(session_events, |event, _, app| app.session_event(event))
        .map_err(|err| err.error)?;

    app.backend = Some(Backend::Tty(Box::new(Tty {
        session,
        renderer,
        canvases: Canvases::default(),
        screens: Vec::new(),
        manager,
        libinput,
        touchpads: Vec::new(),
        keyboards: Vec::new(),
        active: true,
    })));
    check_monitors(app);
    if app.monitor.output.is_none() {
        return Err("no screen could be used".into());
    }
    match UdevBackend::new(&seat) {
        Ok(cards) => {
            app.loop_handle
                .insert_source(cards, |event, (), app| {
                    if matches!(event, UdevEvent::Changed { .. }) {
                        check_monitors(app);
                    }
                })
                .map_err(|err| err.error)?;
        }
        Err(err) => warn!(%err, "monitors that are plugged in later will not be noticed"),
    }
    app.handle_waiting_devices();
    app.check_keyboards();
    Ok(())
}

/// Look for screens that were plugged in or unplugged.
pub fn check_monitors(app: &mut App) {
    let Some(Backend::Tty(tty)) = &app.backend else {
        return;
    };
    if !tty.active {
        // This is done when this virtual terminal shows again.
        return;
    }
    let device = tty.manager.device();
    let connected = match connected(device) {
        Ok(connected) => connected,
        Err(err) => {
            warn!(%err, "could not look for monitors");
            return;
        }
    };
    let is_there = |screen: &Screen| {
        let mut connected = connected.iter();
        connected.any(|info| info.handle() == screen.connector)
            && model(device, screen.connector) == screen.model
    };
    let gone = tty.screens.iter().filter(|screen| !is_there(screen));
    let gone: Vec<_> = gone.map(|screen| screen.id).collect();
    let remove = |app: &mut App| {
        for id in &gone {
            // The last one is kept, so that there always is one.
            if app.remove_output(*id) {
                if let Some(Backend::Tty(tty)) = &mut app.backend {
                    tty.screens.retain(|screen| screen.id != *id);
                }
            }
        }
    };
    remove(app);
    let mut is_new = false;
    for connector in &connected {
        match add_monitor(app, connector) {
            Ok(added) => is_new |= added,
            Err(err) => {
                let name = connector_name(connector);
                app.report(&format!("Monitor {name} cannot be used: {err}"));
            }
        }
    }
    if is_new {
        // The one that was the last may go now.
        let left = |app: &App| match &app.backend {
            Some(Backend::Tty(tty)) => tty.screens.iter().any(|screen| gone.contains(&screen.id)),
            _ => false,
        };
        if left(app) {
            remove(app);
        }
    }
}

/// Use a screen. Returns false if it is in use.
fn add_monitor(app: &mut App, connector: &connector::Info) -> Result<bool, Box<dyn Error>> {
    let Some(Backend::Tty(tty)) = &app.backend else {
        return Ok(false);
    };
    let mut screens = tty.screens.iter();
    if screens.any(|screen| screen.connector == connector.handle()) {
        return Ok(false);
    }
    let modes = connector.modes();
    let mode = modes
        .iter()
        .find(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
        .or(modes.first())
        .copied()
        .ok_or("it reports no modes")?;
    let crtc = tty.free_crtc(connector)?;
    let device = tty.manager.device();
    let model = model(device, connector.handle());
    let side_up = panel_side_up(device, connector.handle());

    let is_first = app.monitor.output.is_none();
    let (width, height) = connector.size().unwrap_or((0, 0));
    let id = app.add_output(
        connector_name(connector),
        PhysicalProperties {
            size: (width as i32, height as i32).into(),
            subpixel: Subpixel::Unknown,
            make: "Unknown".into(),
            model: model.clone().unwrap_or_else(|| "Unknown".into()),
        },
        Mode::from(mode),
    );
    if let Some(side_up) = side_up.filter(|_| is_first) {
        app.set_panel_rotation(side_up);
    }
    let output = app.output_of(id).cloned().ok_or("no output")?;
    let Some(Backend::Tty(tty)) = &mut app.backend else {
        return Ok(false);
    };
    let drm = tty.manager.initialize_output(
        crtc,
        mode,
        &[connector.handle()],
        &output,
        None,
        &mut tty.renderer,
        &DrmOutputRenderElements::<GlesRenderer, Drawable<GlesRenderer>>::new(),
    );
    match drm {
        Ok(drm) => {
            tty.screens.push(Screen {
                id,
                connector: connector.handle(),
                model,
                drm,
                pictures: Pictures::default(),
                began: None,
                off: false,
                gamma: None,
            });
            Ok(true)
        }
        Err(err) => {
            app.remove_output(id);
            Err(err.into())
        }
    }
}

#[allow(unsafe_code)]
fn create_renderer(gbm: GbmDevice<DrmDeviceFd>) -> Result<GlesRenderer, Box<dyn Error>> {
    // SAFETY: the display holds its own handle to the GBM device, which keeps
    // it open for as long as the display exists.
    let display = unsafe { EGLDisplay::new(gbm)? };
    let context = EGLContext::new(&display)?;
    // SAFETY: the context was just created and is not used anywhere else.
    Ok(unsafe { GlesRenderer::new(context)? })
}

/// Find the first graphics card with a screen attached, starting with the one
/// the system booted on.
fn open_card(session: &mut LibSeatSession, seat: &str) -> Result<Card, Box<dyn Error>> {
    let mut paths: Vec<PathBuf> = udev::primary_gpu(seat)?.into_iter().collect();
    for path in udev::all_gpus(seat)? {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    for path in &paths {
        match try_card(session, path) {
            Ok(card) => {
                info!(?path, "using graphics card");
                return Ok(card);
            }
            Err(err) => warn!(?path, %err, "skipping graphics card"),
        }
    }
    Err("no graphics card with a connected screen was found".into())
}

fn try_card(session: &mut LibSeatSession, path: &std::path::Path) -> Result<Card, Box<dyn Error>> {
    let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
    let fd = DrmDeviceFd::new(DeviceFd::from(session.open(path, flags)?));
    let (device, events) = DrmDevice::new(fd.clone(), true)?;

    if connected(&device)?.is_empty() {
        return Err("no screen is connected".into());
    }
    Ok(Card { fd, device, events })
}

fn is_built_in(interface: connector::Interface) -> bool {
    matches!(
        interface,
        connector::Interface::EmbeddedDisplayPort
            | connector::Interface::LVDS
            | connector::Interface::DSI
    )
}

fn connector_name(info: &connector::Info) -> String {
    format!("{}-{}", info.interface().as_str(), info.interface_id())
}

/// Only touchpads can be tapped to click.
fn is_touchpad(device: &InputDevice) -> bool {
    device.config_tap_finger_count() > 0
}

fn configure_touchpad(device: &mut InputDevice, settings: &Touchpad) {
    let click = match settings.right_click {
        RightClick::Corner => ClickMethod::ButtonAreas,
        RightClick::TwoFingers => ClickMethod::Clickfinger,
    };
    let results = [
        (
            "tap-to-click",
            device.config_tap_set_enabled(settings.tap_to_click),
        ),
        (
            "tap-and-drag",
            device.config_tap_set_drag_enabled(settings.tap_and_drag),
        ),
        (
            "natural-scrolling",
            device.config_scroll_set_natural_scroll_enabled(settings.natural_scrolling),
        ),
        (
            "disable-while-typing",
            device.config_dwt_set_enabled(settings.disable_while_typing),
        ),
        ("right-click", device.config_click_set_method(click)),
        (
            "pointer-speed",
            device.config_accel_set_speed(settings.pointer_speed),
        ),
    ];
    for (setting, result) in results {
        if result.is_err() {
            // Touchpads with separate buttons have no right-click areas, for
            // example, so this is not worth a warning.
            info!(touchpad = %device.name(), "touchpad does not support {setting}");
        }
    }
}

/// A device's name and what it can do.
fn describe(device: &InputDevice) -> String {
    let switch = [Switch::TabletMode, Switch::Lid]
        .into_iter()
        .filter(|switch| device.switch_has_switch(*switch).unwrap_or(false))
        .map(|switch| match switch {
            Switch::Lid => "lid switch",
            _ => "tablet mode switch",
        });
    let others = [
        (has_letters(device), "keyboard with letters"),
        (
            device.has_capability(DeviceCapability::Touch),
            "touchscreen",
        ),
        (device.has_capability(DeviceCapability::Pointer), "pointer"),
    ];
    let kinds: Vec<_> = others
        .into_iter()
        .filter_map(|(yes, kind)| yes.then_some(kind))
        .chain(switch)
        .collect();
    format!("{} ({})", device.name(), kinds.join(", "))
}

/// Whether a key code is a letter, from linux/input-event-codes.h.
fn is_letter(code: u32) -> bool {
    matches!(code, 16..=25 | 30..=38 | 44..=50)
}

/// Whether this is a keyboard to type on, rather than volume buttons.
fn has_letters(device: &InputDevice) -> bool {
    // Codes from linux/input-event-codes.h: Q, A, Z and space.
    device.has_capability(DeviceCapability::Keyboard)
        && [16, 30, 44, 57]
            .iter()
            .all(|key| device.keyboard_has_key(*key) == Ok(true))
}

impl App {
    fn screen_event(&mut self, event: DrmEvent, metadata: Option<&EventMetadata>) {
        let Some(Backend::Tty(tty)) = &mut self.backend else {
            return;
        };
        match event {
            DrmEvent::VBlank(crtc) => {
                let mut screens = tty.screens.iter_mut();
                let Some(screen) = screens.find(|screen| screen.drm.crtc() == crtc) else {
                    // It was unplugged in the meantime.
                    return;
                };
                if let Err(err) = screen.drm.frame_submitted() {
                    warn!(%err, "could not finish a frame");
                }
                let (id, began) = (screen.id, screen.began.take());
                self.set_frame_pending(id, false);
                if let Some(began) = began {
                    self.note_frame(id, began, metadata);
                }
            }
            DrmEvent::Error(err) => warn!(%err, "display error"),
        }
    }

    /// Tell `tap-profile` when a frame got on the screen.
    fn note_frame(&self, id: MonitorId, began: Time, metadata: Option<&EventMetadata>) {
        let shown = match metadata.map(|metadata| metadata.time) {
            Some(EventTime::Monotonic(time)) => time.as_nanos() as Time,
            _ => tap_profile::now(),
        };
        let mode = self.output_of(id).and_then(|output| output.current_mode());
        // In thousandths of a hertz.
        let refresh = mode.map_or(60_000, |mode| mode.refresh.max(1_000));
        let period = 1_000_000_000_000 / refresh as Time;
        // The next refresh is always less than this away.
        let is_late = shown.saturating_sub(began) > period;
        let name = if is_late { LATE } else { IN_TIME };
        tap_profile::add(Track::Screen, name, began, shown.max(began));
    }

    fn device_event(&mut self, event: InputEvent<LibinputInputBackend>) {
        self.power.check_clocks();
        match event {
            InputEvent::DeviceAdded { device } => self.device_added(device),
            InputEvent::DeviceRemoved { device } => self.device_removed(&device),
            InputEvent::SwitchToggle { event } => {
                let on = event.switch_state() == SwitchState::On;
                match event.switch() {
                    Some(Switch::TabletMode) => self.keyboard_folded(on),
                    Some(Switch::Lid) => self.lid_moved(on),
                    _ => {}
                }
            }
            InputEvent::Keyboard { event } if event.key() == power_button::KEY => {
                self.power_button(event.key_state() == KeyState::Pressed);
            }
            event => {
                if let InputEvent::Keyboard { event } = &event {
                    // Not key_code(), which counts from 8 like X11 did.
                    if is_letter(event.key()) {
                        self.keyboard_used(event.device().sysname());
                    }
                }
                if let InputEvent::PointerMotion { event } = &event {
                    if is_touchpad(&event.device()) {
                        self.cover_in_use();
                    }
                }
                self.process_input(event);
            }
        }
    }

    fn device_added(&mut self, mut device: InputDevice) {
        if is_touchpad(&device) {
            configure_touchpad(&mut device, &self.config.touchpad);
            if let Some(Backend::Tty(tty)) = &mut self.backend {
                tty.touchpads.push(device.clone());
            }
        }
        if device.has_capability(DeviceCapability::Keyboard) {
            device.led_update(self.keyboard.led_state().into());
            if let Some(Backend::Tty(tty)) = &mut self.backend {
                tty.keyboards.push(device.clone());
            }
        }
        self.report(&format!("Device connected: {}", describe(&device)));
        if has_letters(&device) {
            let name = device.name();
            if self.config.ignore_keyboards.iter().any(|n| *n == name) {
                return;
            }
            self.keyboard_added(device.sysname().to_string());
        }
    }

    fn device_removed(&mut self, device: &InputDevice) {
        self.report(&format!("Device removed: {}", describe(device)));
        if device.has_capability(DeviceCapability::Touch) {
            self.touch_cancelled();
        }
        if is_touchpad(device) {
            if let Some(Backend::Tty(tty)) = &mut self.backend {
                tty.touchpads.retain(|touchpad| touchpad != device);
            }
            self.touchpad_cancelled();
        }
        if let Some(Backend::Tty(tty)) = &mut self.backend {
            tty.keyboards.retain(|keyboard| keyboard != device);
        }
        self.keyboard_removed(device.sysname());
        if device.switch_has_switch(Switch::TabletMode) == Ok(true) {
            self.cover_removed();
        }
    }

    /// Handle devices that were found while opening the seat. libinput queues
    /// these without waking the event loop, so they would otherwise wait for the
    /// first touch or key press.
    fn handle_waiting_devices(&mut self) {
        let Some(Backend::Tty(tty)) = &mut self.backend else {
            return;
        };
        let events: Vec<_> = tty.libinput.by_ref().collect();
        for event in events {
            match event {
                LibinputEvent::Device(DeviceEvent::Added(event)) => {
                    self.device_added(event.device());
                }
                LibinputEvent::Device(DeviceEvent::Removed(event)) => {
                    self.device_removed(&event.device());
                }
                LibinputEvent::Switch(SwitchEvent::Toggle(event))
                    if event.switch() == Some(Switch::TabletMode) =>
                {
                    self.keyboard_folded(event.switch_state() == SwitchState::On);
                }
                _ => {}
            }
        }
    }

    /// Another virtual terminal was switched to, or back from.
    fn session_event(&mut self, event: SessionEvent) {
        let Some(Backend::Tty(tty)) = &mut self.backend else {
            return;
        };
        match event {
            SessionEvent::PauseSession => {
                info!("session paused");
                tty.active = false;
                tty.libinput.suspend();
                tty.manager.pause();
                self.touch_cancelled();
                self.touchpad_cancelled();
            }
            SessionEvent::ActivateSession => {
                info!("session resumed");
                if tty.libinput.resume().is_err() {
                    warn!("could not reopen input devices");
                }
                if let Err(err) = tty.manager.activate(false) {
                    warn!(%err, "could not take the screen back");
                }
                tty.active = true;
                for screen in tty.screens.iter().filter(|screen| screen.gamma.is_some()) {
                    if let Err(err) = tty.apply_gamma(screen) {
                        warn!(%err, "could not set the colours of the screen again");
                    }
                }
                let ids: Vec<_> = tty.screens.iter().map(|screen| screen.id).collect();
                for id in ids {
                    self.set_frame_pending(id, false);
                }
                check_monitors(self);
                self.redraw_all();
                self.switch_screen(true);
                self.handle_waiting_devices();
                self.check_keyboards_soon();
            }
        }
    }
}

impl Tty {
    pub fn is_paused(&self) -> bool {
        !self.active
    }

    /// Turn the lights on the keyboards on or off, such as the one for Caps Lock.
    pub fn show_locks(&mut self, lights: LedState) {
        for keyboard in &mut self.keyboards {
            keyboard.led_update(lights.into());
        }
    }

    /// Apply changed settings to touchpads that are already connected.
    pub fn configure_touchpads(&mut self, settings: &Touchpad) {
        for touchpad in &mut self.touchpads {
            configure_touchpad(touchpad, settings);
        }
    }

    fn screen(&self, id: MonitorId) -> Option<&Screen> {
        self.screens.iter().find(|screen| screen.id == id)
    }

    /// Something to drive one more screen with.
    fn free_crtc(&self, connector: &connector::Info) -> Result<crtc::Handle, Box<dyn Error>> {
        let device = self.manager.device();
        let resources = device.resource_handles()?;
        let is_free = |crtc: &crtc::Handle| self.screens.iter().all(|s| s.drm.crtc() != *crtc);
        let mut usable = connector
            .encoders()
            .iter()
            .filter_map(|handle| device.get_encoder(*handle).ok())
            .flat_map(|encoder| resources.filter_crtcs(encoder.possible_crtcs()));
        usable
            .find(is_free)
            .ok_or_else(|| "the graphics card cannot drive any more screens".into())
    }

    /// How finely the colours can be set, or `None` if they cannot.
    pub fn gamma_size(&self, id: MonitorId) -> Option<u32> {
        self.gamma_size_of(self.screen(id)?)
    }

    fn gamma_size_of(&self, screen: &Screen) -> Option<u32> {
        let info = self.manager.device().get_crtc(screen.drm.crtc()).ok()?;
        Some(info.gamma_length()).filter(|size| *size > 1)
    }

    /// Set red, green and blue ramps, or the normal colours again.
    pub fn set_gamma(
        &mut self,
        id: MonitorId,
        ramps: Option<Vec<u16>>,
    ) -> Result<(), Box<dyn Error>> {
        let mut screens = self.screens.iter_mut();
        let screen = screens.find(|screen| screen.id == id);
        screen.ok_or("the monitor is gone")?.gamma = ramps;
        self.screen(id).map_or(Ok(()), |s| self.apply_gamma(s))
    }

    fn apply_gamma(&self, screen: &Screen) -> Result<(), Box<dyn Error>> {
        let size = self
            .gamma_size_of(screen)
            .ok_or("the display has fixed colours")?;
        let ramps = screen.gamma.clone().unwrap_or_else(|| plain_ramps(size));
        let size = size as usize;
        if !self.active || ramps.len() != 3 * size {
            // It is applied when this virtual terminal shows again.
            return Ok(());
        }
        let (red, rest) = ramps.split_at(size);
        let (green, blue) = rest.split_at(size);
        let device = self.manager.device();
        Ok(device.set_gamma(screen.drm.crtc(), red, green, blue)?)
    }

    pub fn capture(
        &mut self,
        app: &App,
        source: &Source,
        pointer: bool,
    ) -> Result<Vec<u8>, Box<dyn Error>> {
        let screen = find(&mut self.screens, app.monitor.id)?;
        let renderer = &mut self.renderer;
        capture::draw::<_, GlesTexture>(app, renderer, &mut screen.pictures, source, pointer)
    }

    pub fn record(&mut self, app: &App, shot: &Shot) -> Result<Option<Taken>, Box<dyn Error>> {
        let screen = find(&mut self.screens, app.monitor.id)?;
        let renderer = &mut self.renderer;
        capture::record(
            app,
            renderer,
            &mut screen.pictures,
            &mut self.canvases,
            shot,
        )
    }

    pub fn draw(&mut self, app: &mut App) -> Result<bool, Box<dyn Error>> {
        let screen = find(&mut self.screens, app.monitor.id)?;
        if !self.active {
            return Ok(false);
        }
        if app.screen.is_off() {
            screen.turn_off()?;
            return Ok(false);
        }
        screen.began = tap_profile::is_on().then(tap_profile::now);
        self.renderer.timed("frame", |renderer| {
            let pictures = &mut screen.pictures;
            let elements = render::elements(app, renderer, pictures, PointerIn::Picture, true);
            screen.show(app, renderer, &elements, app.colors.background)
        })?;
        Ok(true)
    }

    pub fn draw_mirror(&mut self, app: &mut App, id: MonitorId) -> Result<(), Box<dyn Error>> {
        if !self.active {
            return Ok(());
        }
        if app.screen.is_off() {
            return find(&mut self.screens, id)?.turn_off();
        }
        let began = tap_profile::is_on().then(tap_profile::now);
        let screens = &mut self.screens;
        self.renderer.timed("frame", |renderer| {
            let pictures = &mut find(screens, app.monitor.id)?.pictures;
            let elements = render::elements(app, renderer, pictures, PointerIn::Picture, true);
            let output = app.output_of(id).and_then(|output| output.current_mode());
            let size = output.ok_or("the monitor is gone")?.size;
            let elements = render::mirror(app, elements, size);
            let screen = find(screens, id)?;
            screen.began = began;
            screen.show(app, renderer, &elements, Color32F::BLACK)
        })
    }
}

fn find(screens: &mut [Screen], id: MonitorId) -> Result<&mut Screen, &'static str> {
    let mut screens = screens.iter_mut();
    screens.find(|s| s.id == id).ok_or("no such screen")
}

impl Screen {
    fn turn_off(&mut self) -> Result<(), Box<dyn Error>> {
        if !self.off {
            self.drm.with_compositor(|compositor| {
                // The next frame has to be drawn in full, which turns it on again.
                compositor.reset_buffers();
                compositor.clear()
            })?;
            self.off = true;
        }
        Ok(())
    }

    fn show(
        &mut self,
        app: &mut App,
        renderer: &mut GlesRenderer,
        elements: &[impl RenderElement<GlesRenderer>],
        background: Color32F,
    ) -> Result<(), Box<dyn Error>> {
        self.off = false;
        let drm = &mut self.drm;
        let frame = renderer.timed("compose", |renderer| {
            drm.render_frame(renderer, elements, background, FrameFlags::DEFAULT)
                .map_err(|err| format!("{err}"))
        })?;
        if frame.needs_sync() {
            let _span = tap_profile::span("wait for graphics");
            // The display cannot wait for the GPU by itself, so wait here.
            // Otherwise a half-drawn frame would be shown.
            if let PrimaryPlaneElement::Swapchain(primary) = &frame.primary_element {
                if primary.sync.wait().is_err() {
                    warn!("interrupted while waiting for the GPU");
                }
            }
        }
        let empty = frame.is_empty;
        drop(frame);
        if empty {
            // Nothing visible changed, so the display will not report back.
            self.began = None;
            app.wait_one_frame(self.id);
        } else {
            let _span = tap_profile::span("show");
            self.drm.queue_frame(()).map_err(|err| format!("{err}"))?;
            app.set_frame_pending(self.id, true);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitors_tell_their_name() {
        let mut edid = vec![0; 128];
        assert_eq!(model_in_edid(&edid), None);
        edid[72..90].copy_from_slice(b"\0\0\0\xfc\0DELL U2720Q\n ");
        assert_eq!(model_in_edid(&edid).as_deref(), Some("DELL U2720Q"));
        assert_eq!(model_in_edid(&edid[..60]), None);
    }
}
