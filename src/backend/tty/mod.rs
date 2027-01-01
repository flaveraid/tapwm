//! Drives the real screens and input devices from a text console.
//!
//! Device access goes through libseat, which talks to seatd, elogind or
//! systemd-logind, whichever is running. Nothing here depends on systemd.

mod devices;
mod monitors;

use std::{error::Error, mem, path::PathBuf};

use smithay::{
    backend::{
        allocator::{
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
            Fourcc,
        },
        drm::{
            compositor::{FrameFlags, PrimaryPlaneElement},
            exporter::gbm::GbmFramebufferExporter,
            output::{DrmOutput, DrmOutputManager},
            DrmDevice, DrmDeviceFd, DrmDeviceNotifier, DrmEvent, DrmEventMetadata, DrmNode,
            NodeType,
        },
        egl::{EGLContext, EGLDisplay},
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            element::RenderElement,
            gles::{GlesRenderer, GlesTexture},
            Color32F, ImportDma,
        },
        session::{libseat::LibSeatSession, Event as SessionEvent, Session},
        udev::{self, UdevBackend, UdevEvent},
    },
    reexports::{
        drm::control::{connector, Mode as DrmMode},
        input::{Device as InputDevice, Libinput},
        rustix::fs::OFlags,
    },
    utils::DeviceFd,
    wayland::dmabuf::DmabufFeedbackBuilder,
};
use tracing::{info, warn};

use super::{Backend, Drawn};
use crate::{
    capture::{self, Canvases, Shot, Taken},
    closing::Pictures,
    explicit_sync::Held,
    monitors::MonitorId,
    presentation::Shown,
    render::{self, PointerIn},
    scene::Scene,
    state::App,
};

pub use monitors::check_monitors;
use monitors::connected;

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
    /// Serial number from EDID, when provided.
    serial: Option<String>,
    /// `None` when disabled via `wlr-output-management` so its CRTC can be reused.
    drm: Option<DrmOutput<Allocator, Exporter, (), DrmDeviceFd>>,
    /// All modes reported by this connector.
    modes: Vec<DrmMode>,
    /// Current or last-selected DRM mode.
    mode: DrmMode,
    pictures: Pictures<GlesTexture>,
    /// What the frame on its way to the screen is drawn from.
    held: Held,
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
    app.protocols
        .dmabuf
        .create_global_with_default_feedback::<App>(&app.display, &feedback);

    app.offer_explicit_sync(card.fd.clone());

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
        .insert_source(card.events, |event, details, app| {
            app.screen_event(event, details.as_ref());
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
    if app.monitors.tablet().output.is_none() {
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

impl App {
    fn screen_event(&mut self, event: DrmEvent, details: Option<&DrmEventMetadata>) {
        let now = self.now();
        let Some(Backend::Tty(tty)) = &mut self.backend else {
            return;
        };
        match event {
            DrmEvent::VBlank(crtc) => {
                let mut screens = tty.screens.iter_mut();
                let Some(screen) = screens
                    .find(|screen| screen.drm.as_ref().is_some_and(|drm| drm.crtc() == crtc))
                else {
                    // It was unplugged or disabled in the meantime.
                    return;
                };
                // The display waited for the graphics card, so that is done as well.
                screen.held = Held::default();
                if let Some(drm) = &screen.drm {
                    if let Err(err) = drm.frame_submitted() {
                        warn!(%err, "could not finish a frame");
                    }
                }
                let id = screen.id;
                self.frame_shown(id, Shown::by_display(details, now));
                self.monitors.set_frame_pending(id, false);
            }
            DrmEvent::Error(err) => warn!(%err, "display error"),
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
                for screen in &mut tty.screens {
                    // The display may not report on the last frame any more.
                    screen.held = Held::default();
                }
                self.monitors.forget_waiting();
                self.touch_cancelled();
                self.touchpad_cancelled();
                self.pen_left(self.now());
            }
            SessionEvent::ActivateSession => {
                info!("session resumed");
                if tty.libinput.resume().is_err() {
                    warn!("could not reopen input devices");
                }
                if let Err(err) = tty.manager.activate(true) {
                    warn!(%err, "could not take the screen back");
                }
                for screen in &tty.screens {
                    if let Some(drm) = &screen.drm {
                        drm.reset_buffers();
                    }
                }
                tty.active = true;
                for screen in tty
                    .screens
                    .iter()
                    .filter(|screen| screen.drm.is_some() && screen.gamma.is_some())
                {
                    if let Err(err) = tty.apply_gamma(screen) {
                        warn!(%err, "could not set the colours of the screen again");
                    }
                }
                let ids: Vec<_> = tty.screens.iter().map(|screen| screen.id).collect();
                for id in ids {
                    self.monitors.set_frame_pending(id, false);
                }
                check_monitors(self);
                self.monitors.redraw_all();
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

    fn screen(&self, id: MonitorId) -> Option<&Screen> {
        self.screens.iter().find(|screen| screen.id == id)
    }

    pub fn record(&mut self, scene: &Scene, shot: &Shot) -> Result<Option<Taken>, Box<dyn Error>> {
        let screen = find(&mut self.screens, scene.monitor.id)?;
        let renderer = &mut self.renderer;
        capture::record(
            scene,
            renderer,
            &mut screen.pictures,
            &mut self.canvases,
            shot,
        )
    }

    pub fn draw(&mut self, scene: &Scene) -> Result<Drawn, Box<dyn Error>> {
        let screen = find(&mut self.screens, scene.monitor.id)?;
        if !self.active || screen.drm.is_none() {
            return Ok(Drawn::Not);
        }
        if scene.is_off {
            screen.turn_off()?;
            return Ok(Drawn::Not);
        }
        let renderer = &mut self.renderer;
        let pictures = &mut screen.pictures;
        let elements = render::elements(scene, renderer, pictures, PointerIn::Picture, true);
        screen.show(renderer, &elements, scene.colors.background)
    }
}

fn find(screens: &mut [Screen], id: MonitorId) -> Result<&mut Screen, &'static str> {
    let mut screens = screens.iter_mut();
    screens.find(|s| s.id == id).ok_or("no such screen")
}

impl Screen {
    fn turn_off(&mut self) -> Result<(), Box<dyn Error>> {
        if !self.off {
            if let Some(drm) = &self.drm {
                drm.with_compositor(|compositor| {
                    // The next frame has to be drawn in full, which turns it on again.
                    compositor.reset_buffers();
                    compositor.clear()
                })?;
            }
            self.held = Held::default();
            self.off = true;
        }
        Ok(())
    }

    fn show(
        &mut self,
        renderer: &mut GlesRenderer,
        elements: &[impl RenderElement<GlesRenderer>],
        background: Color32F,
    ) -> Result<Drawn, Box<dyn Error>> {
        self.off = false;
        let Some(drm) = &mut self.drm else {
            return Ok(Drawn::Not);
        };
        let mut frame = drm
            .render_frame(renderer, elements, background, FrameFlags::DEFAULT)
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
        let is_empty = frame.is_empty;
        let states = mem::take(&mut frame.states);
        drop(frame);
        if is_empty {
            // Nothing visible changed, so the display will not report back.
            return Ok(Drawn::Unannounced(states));
        }
        self.held = Held::by(renderer, elements);
        drm.queue_frame(()).map_err(|err| format!("{err}"))?;
        Ok(Drawn::Queued(states))
    }
}
