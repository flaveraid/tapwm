//! Drives the real screen and input devices from a text console.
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
            DrmDevice, DrmDeviceFd, DrmDeviceNotifier, DrmEvent, DrmNode, NodeType,
        },
        egl::{EGLContext, EGLDisplay},
        input::InputEvent,
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            gles::{GlesRenderer, GlesTexture},
            ImportDma,
        },
        session::{libseat::LibSeatSession, Event as SessionEvent, Session},
        udev,
    },
    output::{Mode, PhysicalProperties, Subpixel},
    reexports::{
        drm::control::{connector, crtc, property, Device as _, Mode as DrmMode, ModeTypeFlags},
        input::{
            event::keyboard::KeyboardEventTrait,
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
use tracing::{info, warn};

use super::Backend;
use crate::{
    capture::{self, Canvases, Shot, Source, Taken},
    closing::Pictures,
    config::{RightClick, Touchpad},
    render::{self, Drawable, PointerIn},
    screen::plain_ramps,
    state::App,
};

type Allocator = GbmAllocator<DrmDeviceFd>;
type Exporter = GbmFramebufferExporter<DrmDeviceFd>;

const COLOR_FORMATS: [Fourcc; 2] = [Fourcc::Xrgb8888, Fourcc::Argb8888];

pub struct Tty {
    pub session: LibSeatSession,
    pub renderer: GlesRenderer,
    pictures: Pictures<GlesTexture>,
    pub canvases: Canvases<GlesTexture>,
    // Dropped before the manager so the screen is released in order.
    screen: DrmOutput<Allocator, Exporter, (), DrmDeviceFd>,
    manager: DrmOutputManager<Allocator, Exporter, (), DrmDeviceFd>,
    libinput: Libinput,
    touchpads: Vec<InputDevice>,
    /// False while another virtual terminal is showing.
    active: bool,
    /// The display was told to turn off.
    off: bool,
    /// Colours that a night light has set.
    gamma: Option<Vec<u16>>,
}

/// A graphics card with a connected screen.
struct Card {
    fd: DrmDeviceFd,
    device: DrmDevice,
    events: DrmDeviceNotifier,
    connector: connector::Info,
    crtc: crtc::Handle,
    mode: DrmMode,
}

impl Card {
    /// Some tablets have a panel that was made for a phone and is built in sideways.
    fn panel_side_up(&self) -> Option<&'static str> {
        let properties = self.device.get_properties(self.connector.handle()).ok()?;
        for (id, value) in &properties {
            let info = self.device.get_property(*id).ok()?;
            if info.name().to_bytes() != b"panel orientation" {
                continue;
            }
            let kind = info.value_type();
            let property::Value::Enum(Some(side)) = kind.convert_value(*value) else {
                return None;
            };
            return match side.name().to_bytes() {
                b"Upside Down" => Some("bottom-up"),
                b"Left Side Up" => Some("left-up"),
                b"Right Side Up" => Some("right-up"),
                _ => None,
            };
        }
        None
    }
}

pub fn init(app: &mut App) -> Result<(), Box<dyn Error>> {
    let (mut session, session_events) = LibSeatSession::new().map_err(|err| {
        format!("could not open a seat ({err}). Is seatd, elogind or systemd-logind running?")
    })?;
    let seat = session.seat();

    let card = open_card(&mut session, &seat)?;
    let gbm = GbmDevice::new(card.fd.clone())?;
    let mut renderer = create_renderer(gbm.clone())?;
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

    let (width, height) = card.connector.size().unwrap_or((0, 0));
    app.add_output(
        connector_name(&card.connector),
        PhysicalProperties {
            size: (width as i32, height as i32).into(),
            subpixel: Subpixel::Unknown,
            make: "Unknown".into(),
            model: "Unknown".into(),
        },
        Mode::from(card.mode),
    );
    if let Some(side_up) = card.panel_side_up() {
        app.set_panel_rotation(side_up);
    }
    let output = app.output.clone().ok_or("no output")?;

    let mut manager = DrmOutputManager::new(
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
    let screen = manager.initialize_output(
        card.crtc,
        card.mode,
        &[card.connector.handle()],
        &output,
        None,
        &mut renderer,
        &DrmOutputRenderElements::<GlesRenderer, Drawable<GlesRenderer>>::new(),
    )?;

    let mut libinput = Libinput::new_with_udev(LibinputSessionInterface::from(session.clone()));
    libinput
        .udev_assign_seat(&seat)
        .map_err(|()| "could not open input devices")?;

    app.loop_handle
        .insert_source(card.events, |event, _, app| app.screen_event(event))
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
        pictures: Pictures::default(),
        canvases: Canvases::default(),
        screen,
        manager,
        libinput,
        touchpads: Vec::new(),
        active: true,
        off: false,
        gamma: None,
    })));
    app.handle_waiting_devices();
    app.check_keyboards();
    Ok(())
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

    let resources = device.resource_handles()?;
    let mut connected: Vec<connector::Info> = resources
        .connectors()
        .iter()
        .filter_map(|handle| device.get_connector(*handle, true).ok())
        .filter(|info| info.state() == connector::State::Connected && !info.modes().is_empty())
        .collect();
    // The tablet's own panel comes first, then anything plugged in.
    connected.sort_by_key(|info| !is_built_in(info.interface()));
    let connector = connected
        .into_iter()
        .next()
        .ok_or("no screen is connected")?;

    let mode = connector
        .modes()
        .iter()
        .find(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
        .or(connector.modes().first())
        .copied()
        .ok_or("the screen reports no modes")?;
    let crtc = connector
        .encoders()
        .iter()
        .filter_map(|handle| device.get_encoder(*handle).ok())
        .find_map(|encoder| {
            resources
                .filter_crtcs(encoder.possible_crtcs())
                .into_iter()
                .next()
        })
        .ok_or("the screen has no usable display controller")?;

    Ok(Card {
        fd,
        device,
        events,
        connector,
        crtc,
        mode,
    })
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
    fn screen_event(&mut self, event: DrmEvent) {
        let Some(Backend::Tty(tty)) = &mut self.backend else {
            return;
        };
        match event {
            DrmEvent::VBlank(_) => {
                if let Err(err) = tty.screen.frame_submitted() {
                    warn!(%err, "could not finish a frame");
                }
                self.frame_pending = false;
            }
            DrmEvent::Error(err) => warn!(%err, "display error"),
        }
    }

    fn device_event(&mut self, event: InputEvent<LibinputInputBackend>) {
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
                if tty.gamma.is_some() {
                    if let Err(err) = tty.apply_gamma() {
                        warn!(%err, "could not set the colours of the screen again");
                    }
                }
                self.frame_pending = false;
                self.needs_redraw = true;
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

    /// Apply changed settings to touchpads that are already connected.
    pub fn configure_touchpads(&mut self, settings: &Touchpad) {
        for touchpad in &mut self.touchpads {
            configure_touchpad(touchpad, settings);
        }
    }

    fn turn_off(&mut self) -> Result<(), Box<dyn Error>> {
        if !self.off {
            self.screen.with_compositor(|compositor| {
                // The next frame has to be drawn in full, which turns it on again.
                compositor.reset_buffers();
                compositor.clear()
            })?;
            self.off = true;
        }
        Ok(())
    }

    /// How finely the colours can be set, or `None` if they cannot.
    pub fn gamma_size(&self) -> Option<u32> {
        let info = self.manager.device().get_crtc(self.screen.crtc()).ok()?;
        Some(info.gamma_length()).filter(|size| *size > 1)
    }

    /// Set red, green and blue ramps, or the normal colours again.
    pub fn set_gamma(&mut self, ramps: Option<Vec<u16>>) -> Result<(), Box<dyn Error>> {
        self.gamma = ramps;
        self.apply_gamma()
    }

    fn apply_gamma(&self) -> Result<(), Box<dyn Error>> {
        let size = self.gamma_size().ok_or("the display has fixed colours")?;
        let ramps = self.gamma.clone().unwrap_or_else(|| plain_ramps(size));
        let size = size as usize;
        if !self.active || ramps.len() != 3 * size {
            // It is applied when this virtual terminal shows again.
            return Ok(());
        }
        let (red, rest) = ramps.split_at(size);
        let (green, blue) = rest.split_at(size);
        let device = self.manager.device();
        Ok(device.set_gamma(self.screen.crtc(), red, green, blue)?)
    }

    pub fn capture(
        &mut self,
        app: &App,
        source: &Source,
        pointer: bool,
    ) -> Result<Vec<u8>, Box<dyn Error>> {
        let renderer = &mut self.renderer;
        capture::draw::<_, GlesTexture>(app, renderer, &mut self.pictures, source, pointer)
    }

    pub fn record(&mut self, app: &App, shot: &Shot) -> Result<Option<Taken>, Box<dyn Error>> {
        let renderer = &mut self.renderer;
        capture::record(app, renderer, &mut self.pictures, &mut self.canvases, shot)
    }

    pub fn draw(&mut self, app: &mut App) -> Result<bool, Box<dyn Error>> {
        if !self.active {
            return Ok(false);
        }
        if app.screen.is_off() {
            self.turn_off()?;
            return Ok(false);
        }
        self.off = false;
        let elements = render::elements(
            app,
            &mut self.renderer,
            &mut self.pictures,
            PointerIn::Picture,
            true,
        );
        let frame = self
            .screen
            .render_frame(
                &mut self.renderer,
                &elements,
                app.colors.background,
                FrameFlags::DEFAULT,
            )
            .map_err(|err| format!("{err}"))?;
        if frame.needs_sync() {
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
            app.wait_one_frame();
        } else {
            self.screen
                .queue_frame(())
                .map_err(|err| format!("{err}"))?;
            app.frame_pending = true;
        }
        Ok(true)
    }
}
