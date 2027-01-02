//! Screenshots and recordings (the wlr-screencopy and ext-image-copy-capture
//! protocols).
//!
//! These are refused while the screen is locked, so neither the lock screen nor
//! anything behind it can be captured then.
//!
//! Recording should cost little, so a program that asks again and again gets nothing until
//! something changed, only what changed is drawn again, and programs can hand in buffers on
//! the graphics card, which saves the way through main memory.

mod ext;
mod record;
mod wlr;

use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use smithay::{
    backend::allocator::{Format, Fourcc, Modifier},
    desktop::Window,
    reexports::{
        calloop::{
            generic::Generic,
            timer::{TimeoutAction, Timer},
            Interest, Mode, PostAction,
        },
        rustix::fs::Dev,
        wayland_protocols::ext::{
            image_capture_source::v1::server::{
                ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
                ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
            },
            image_copy_capture::v1::server::{
                ext_image_copy_capture_frame_v1::{ExtImageCopyCaptureFrameV1, FailureReason},
                ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
                ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
            },
        },
        wayland_protocols_wlr::screencopy::v1::server::{
            zwlr_screencopy_frame_v1::{Flags, ZwlrScreencopyFrameV1},
            zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
        },
        wayland_server::{
            protocol::{wl_buffer::WlBuffer, wl_shm},
            DisplayHandle, Resource,
        },
    },
    utils::{IsAlive, Physical, Rectangle, Size, Transform},
};
use tracing::warn;

use self::record::{few, is_suitable};
pub use self::record::{record, Canvases, Shot, Taken};
use crate::{
    monitors::{Monitor, MonitorId, Monitors},
    sandbox::is_trusted,
    state::App,
};

/// The one format that is offered. Every renderer can read it back.
pub(super) const FORMAT: wl_shm::Format = wl_shm::Format::Xrgb8888;
pub(super) const BYTES: i32 = 4;
/// The same for buffers on the graphics card.
pub(super) const GPU_FORMAT: Fourcc = Fourcc::Xrgb8888;

/// Forget what a program recorded when it has not asked for this long.
const FORGET_AFTER: Duration = Duration::from_secs(2);

/// Reading many small areas back from the graphics card takes longer than one large one.
pub(super) const MOST_AREAS: usize = 4;

/// An area of the picture, as the panel has it.
pub(super) type Area = Rectangle<i32, Physical>;

/// What to take a picture of.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// A part of the panel of a screen. Programs get it as the panel shows it, which is on its
    /// side when the screen is turned, and turn it back themselves.
    Screen(MonitorId, Rectangle<i32, Physical>),
    Window(Window),
}

impl Source {
    /// The screen to draw it for.
    pub fn monitor<'a>(&self, monitors: &'a Monitors) -> Option<&'a Monitor> {
        match self {
            Self::Screen(id, _) => monitors.get(*id),
            Self::Window(window) => monitors.holding(window),
        }
    }

    pub(super) fn size(&self, monitors: &Monitors) -> Option<Size<i32, Physical>> {
        self.size_on(self.monitor(monitors)?)
    }

    fn size_on(&self, monitor: &Monitor) -> Option<Size<i32, Physical>> {
        let size = match self {
            Self::Screen(_, area) => area.size,
            Self::Window(window) if window.alive() => {
                let scale = monitor.output.as_ref()?.current_scale().fractional_scale();
                window.geometry().size.to_physical_precise_round(scale)
            }
            Self::Window(_) => return None,
        };
        (size.w > 0 && size.h > 0).then_some(size)
    }
}

/// Which protocol asked for a picture.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Frame {
    Wlr(ZwlrScreencopyFrameV1, /* with damage */ bool),
    Ext(ExtImageCopyCaptureFrameV1),
}

impl Frame {
    fn is_alive(&self) -> bool {
        match self {
            Self::Wlr(frame, _) => frame.is_alive(),
            Self::Ext(frame) => frame.is_alive(),
        }
    }

    fn ready(&self, damage: &[Area], turn: Transform, now: Duration) {
        let (high, low) = ((now.as_secs() >> 32) as u32, now.as_secs() as u32);
        match self {
            Self::Wlr(frame, with_damage) => {
                frame.flags(Flags::empty());
                for Rectangle { loc, size } in damage.iter().filter(|_| *with_damage) {
                    frame.damage(loc.x as u32, loc.y as u32, size.w as u32, size.h as u32);
                }
                frame.ready(high, low, now.subsec_nanos());
            }
            Self::Ext(frame) => {
                frame.transform(turn.into());
                for Rectangle { loc, size } in damage {
                    frame.damage(loc.x, loc.y, size.w, size.h);
                }
                frame.presentation_time(high, low, now.subsec_nanos());
                frame.ready();
            }
        }
    }

    fn failed(&self, reason: FailureReason) {
        match self {
            Self::Wlr(frame, _) => frame.failed(),
            Self::Ext(frame) => frame.failed(reason),
        }
    }
}

#[derive(Debug)]
struct Request {
    frame: Frame,
    buffer: WlBuffer,
    source: Source,
    pub(super) pointer: bool,
    /// Wait until something changed.
    wait: bool,
    recording: u64,
    /// What the buffer is missing, apart from what changed since the last picture.
    outdated: Outdated,
}

/// Which part of a buffer has to be written even if nothing changed there.
#[derive(Debug, Clone, PartialEq)]
pub enum Outdated {
    Everything,
    Areas(Vec<Area>),
}

/// Whose pictures belong together, so that each only has to add what changed.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Owner {
    Session(ExtImageCopyCaptureSessionV1),
    /// wlr-screencopy has no sessions, so go by what is asked for.
    Manager {
        manager: ZwlrScreencopyManagerV1,
        monitor: MonitorId,
        area: Area,
        pointer: bool,
    },
}

#[derive(Debug)]
struct Recording {
    id: u64,
    owner: Owner,
    /// The screen that this was last compared to, and the number of frames drawn there then.
    seen: Option<(MonitorId, u64)>,
    used: Duration,
}

/// A program that keeps taking pictures.
#[derive(Debug)]
pub(super) struct Session {
    pub(super) resource: ExtImageCopyCaptureSessionV1,
    pub(super) source: Option<Source>,
    /// As the program was last told.
    pub(super) size: Size<i32, Physical>,
    pub(super) pointer: bool,
    pub(super) started: bool,
}

#[derive(Debug, Default)]
pub struct Capture {
    requests: Vec<Request>,
    pub(super) sessions: Vec<Session>,
    recordings: Vec<Recording>,
    last_id: u64,
    /// How many frames were drawn on each screen.
    frames: HashMap<MonitorId, u64>,
    pub(super) graphics_card: Option<GraphicsCard>,
    /// When programs stop asking, this is looked at again after a while.
    tidying_planned: bool,
}

/// Where programs can make buffers that need no way through main memory.
#[derive(Debug)]
pub(super) struct GraphicsCard {
    pub(super) device: Dev,
    pub(super) modifiers: Vec<Modifier>,
}

impl Capture {
    pub fn create_globals(display: &DisplayHandle) {
        display.create_global::<App, ZwlrScreencopyManagerV1, _>(3, ());
        display.create_global::<App, ExtImageCopyCaptureManagerV1, _>(1, ());
        display.create_global::<App, ExtOutputImageCaptureSourceManagerV1, _>(1, ());
        display.create_global::<App, ExtForeignToplevelImageCaptureSourceManagerV1, _>(1, ());
    }
}

impl Capture {
    /// Let programs use buffers on the graphics card, in those formats that it can draw to.
    pub fn offer_graphics_card<'a>(
        &mut self,
        device: Dev,
        formats: impl IntoIterator<Item = &'a Format>,
    ) {
        let modifiers: Vec<_> = formats
            .into_iter()
            .filter(|format| format.code == GPU_FORMAT)
            .map(|format| format.modifier)
            .collect();
        self.graphics_card = (!modifiers.is_empty()).then_some(GraphicsCard { device, modifiers });
    }

    /// The number of the recording that a new picture belongs to.
    fn recording(&mut self, owner: Owner, now: Duration) -> u64 {
        if let Some(known) = self.recordings.iter_mut().find(|r| r.owner == owner) {
            known.used = now;
            return known.id;
        }
        self.last_id += 1;
        self.recordings.push(Recording {
            id: self.last_id,
            owner,
            seen: None,
            used: now,
        });
        self.last_id
    }

    /// Note that a frame was drawn on a screen.
    pub fn drawn(&mut self, monitor: MonitorId) {
        *self.frames.entry(monitor).or_default() += 1;
    }

    /// Whether someone records just this window, whether or not it shows.
    pub fn records(&self, window: &Window) -> bool {
        let sources = self.sessions.iter().flat_map(|session| &session.source);
        let mut sources = sources.chain(self.requests.iter().map(|request| &request.source));
        sources.any(|source| matches!(source, Source::Window(w) if w == window))
    }

    /// Whether a frame was drawn since this recording was last compared to the screen.
    fn is_news(&mut self, id: u64, monitor: MonitorId) -> bool {
        let now = (monitor, self.frames.get(&monitor).copied().unwrap_or(0));
        let recording = self.recordings.iter_mut().find(|r| r.id == id);
        recording.is_none_or(|recording| recording.seen.replace(now) != Some(now))
    }

    /// Forget recordings that have ended. Returns whether there were any.
    fn tidy(&mut self, now: Duration) -> bool {
        let before = self.recordings.len();
        let requests = &self.requests;
        self.recordings.retain_mut(|recording| {
            if requests.iter().any(|r| r.recording == recording.id) {
                recording.used = now;
                return true;
            }
            match &recording.owner {
                Owner::Session(session) => session.is_alive(),
                Owner::Manager { manager, .. } => {
                    manager.is_alive() && now < recording.used + FORGET_AFTER
                }
            }
        });
        self.recordings.len() != before
    }
}

impl App {
    /// Take the pictures that programs are waiting for. Run after drawing.
    pub fn take_pictures(&mut self) {
        self.update_sessions();
        let mut news = HashMap::new();
        let mut served = Vec::new();
        for mut request in std::mem::take(&mut self.capture.requests) {
            if !request.frame.is_alive() {
                continue;
            }
            let Some(monitor) = request.source.monitor(&self.monitors).map(|m| m.id) else {
                // The screen or window is gone.
                request.frame.failed(FailureReason::Stopped);
                continue;
            };
            // Programs may ask for several pictures of the same thing at once.
            let id = request.recording;
            let is_news = *news
                .entry(id)
                .or_insert_with(|| self.capture.is_news(id, monitor));
            if request.wait && !is_news {
                self.capture.requests.push(request);
                continue;
            }
            request.wait &= !served.contains(&id);
            match self.take_picture(&request, monitor) {
                Ok(Some(taken)) => {
                    served.push(id);
                    self.hand_over(request.frame, taken);
                }
                Ok(None) => {
                    news.insert(id, false);
                    self.capture.requests.push(request);
                }
                Err(reason) => request.frame.failed(reason),
            }
        }
        let now = self.now();
        if self.capture.tidy(now) {
            let recordings = &self.capture.recordings;
            if let Some(backend) = &mut self.backend {
                backend.keep_recordings(|id| recordings.iter().any(|r| r.id == id));
            }
        }
        self.plan_tidying();
    }

    /// Come back when it is time to forget recordings that nothing else says the end of.
    fn plan_tidying(&mut self) {
        let mut owners = self.capture.recordings.iter().map(|r| &r.owner);
        let can_end = owners.any(|owner| matches!(owner, Owner::Manager { .. }));
        if self.capture.tidying_planned || !can_end {
            return;
        }
        let timer = Timer::from_duration(FORGET_AFTER);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.capture.tidying_planned = false;
            TimeoutAction::Drop
        });
        self.capture.tidying_planned = timer.is_ok();
    }

    /// Returns nothing if the program should wait until something changes.
    fn take_picture(
        &mut self,
        request: &Request,
        monitor: MonitorId,
    ) -> Result<Option<Taken>, FailureReason> {
        if self.lock.is_locked() {
            return Err(FailureReason::Unknown);
        }
        let size = request
            .source
            .size(&self.monitors)
            .ok_or(FailureReason::Stopped)?;
        if !is_suitable(&request.buffer, size) {
            return Err(FailureReason::BufferConstraints);
        }
        let shot = Shot {
            recording: request.recording,
            source: &request.source,
            pointer: request.pointer,
            wait: request.wait,
            buffer: &request.buffer,
            outdated: &request.outdated,
        };
        let now = self.now();
        let (backend, scene) = self.scene(monitor, now).ok_or(FailureReason::Unknown)?;
        backend.record(&scene, &shot).map_err(|err| {
            warn!(%err, "could not take a picture of the screen");
            FailureReason::Unknown
        })
    }

    /// Tell a program that its picture is ready, once the graphics card has drawn it.
    fn hand_over(&self, frame: Frame, taken: Taken) {
        let now = self.now();
        let Taken {
            damage,
            turn,
            sync,
            held,
        } = taken;
        if !sync.is_reached() {
            if let Some(fence) = sync.export() {
                let (frame, damage) = (frame.clone(), damage.clone());
                let source = Generic::new(fence, Interest::READ, Mode::Level);
                let waiting = self.loop_handle.insert_source(source, move |_, _, _| {
                    // Released along with this, now that the picture is drawn.
                    let _ = &held;
                    frame.ready(&damage, turn, now);
                    Ok(PostAction::Remove)
                });
                if waiting.is_ok() {
                    return;
                }
            }
            if sync.wait().is_err() {
                warn!("interrupted while waiting for the graphics card");
            }
        }
        frame.ready(&damage, turn, now);
    }

    pub(super) fn whole_screen(&self, monitor: MonitorId) -> Option<Source> {
        let size = self.monitors.output_of(monitor)?.current_mode()?.size;
        Some(Source::Screen(monitor, Rectangle::from_size(size)))
    }

    /// Tell programs about windows that changed size or closed.
    fn update_sessions(&mut self) {
        let mut sessions = std::mem::take(&mut self.capture.sessions);
        for session in &mut sessions {
            let Some(source) = &mut session.source else {
                continue;
            };
            if let Source::Screen(monitor, _) = source {
                if let Some(whole) = self.whole_screen(*monitor) {
                    *source = whole;
                }
            }
            match source.size(&self.monitors) {
                Some(size) if size != session.size => {
                    session.size = size;
                    ext::announce(&session.resource, size, self.capture.graphics_card.as_ref());
                }
                Some(_) => {}
                None => {
                    session.resource.stopped();
                    session.source = None;
                }
            }
        }
        self.capture.sessions = sessions;
    }
}

pub(super) const FRAME_REUSED: &str = "this frame was used before";

pub(super) fn claim_frame(used: &AtomicBool) -> bool {
    !used.swap(true, Ordering::Relaxed)
}

pub(super) struct NewRequest {
    pub(super) frame: Frame,
    pub(super) buffer: WlBuffer,
    pub(super) source: Source,
    pub(super) pointer: bool,
    pub(super) wait: bool,
    pub(super) outdated: Outdated,
}

impl Capture {
    pub(super) fn queue(&mut self, owner: Owner, now: Duration, req: NewRequest) {
        let recording = self.recording(owner, now);
        self.requests.push(Request {
            recording,
            frame: req.frame,
            buffer: req.buffer,
            source: req.source,
            pointer: req.pointer,
            wait: req.wait,
            outdated: req.outdated,
        });
    }
}

crate::state::plain_global!(
    ZwlrScreencopyManagerV1,
    ExtImageCopyCaptureManagerV1,
    ExtOutputImageCaptureSourceManagerV1,
    ExtForeignToplevelImageCaptureSourceManagerV1
    => |client| is_trusted(&client)
);
