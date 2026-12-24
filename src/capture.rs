//! Screenshots and recordings (the wlr-screencopy and ext-image-copy-capture
//! protocols).
//!
//! These show what is on screen, so a locked screen gives a picture of the lock
//! screen. Windows cannot be captured one by one while it is locked.

use std::{
    collections::HashSet,
    error::Error,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            damage::OutputDamageTracker, Bind, ExportMem, ImportAll, ImportMem, Offscreen,
            Renderer, Texture,
        },
    },
    desktop::Window,
    reexports::{
        wayland_protocols::ext::{
            image_capture_source::v1::server::{
                ext_foreign_toplevel_image_capture_source_manager_v1::{
                    self as toplevel_source, ExtForeignToplevelImageCaptureSourceManagerV1,
                },
                ext_image_capture_source_v1::{self as source, ExtImageCaptureSourceV1},
                ext_output_image_capture_source_manager_v1::{
                    self as output_source, ExtOutputImageCaptureSourceManagerV1,
                },
            },
            image_copy_capture::v1::server::{
                ext_image_copy_capture_cursor_session_v1::{
                    self as cursor_session, ExtImageCopyCaptureCursorSessionV1,
                },
                ext_image_copy_capture_frame_v1::{
                    self as frame, ExtImageCopyCaptureFrameV1, FailureReason,
                },
                ext_image_copy_capture_manager_v1::{
                    self as manager, ExtImageCopyCaptureManagerV1, Options,
                },
                ext_image_copy_capture_session_v1::{
                    self as session, ExtImageCopyCaptureSessionV1,
                },
            },
        },
        wayland_protocols_wlr::screencopy::v1::server::{
            zwlr_screencopy_frame_v1::{self as wlr_frame, Flags, ZwlrScreencopyFrameV1},
            zwlr_screencopy_manager_v1::{self as wlr_manager, ZwlrScreencopyManagerV1},
        },
        wayland_server::{
            backend::ClientId,
            protocol::{wl_buffer::WlBuffer, wl_shm},
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
        },
    },
    utils::{Buffer, IsAlive, Physical, Rectangle, Size, Transform},
    wayland::{
        foreign_toplevel_list::ForeignToplevelHandle,
        shm::{with_buffer_contents_mut, BufferData},
    },
};
use tracing::warn;

use crate::{
    closing::{KeepTexture, Pictures},
    limits::{may, Feature},
    monitors::MonitorId,
    render::{self, PointerIn},
    state::App,
};

/// The one format that is offered. Every renderer can read it back.
const FORMAT: wl_shm::Format = wl_shm::Format::Xrgb8888;
const BYTES: i32 = 4;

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
    fn monitor(&self, app: &App) -> Option<MonitorId> {
        match self {
            Self::Screen(monitor, _) => app.output_of(*monitor).map(|_| *monitor),
            Self::Window(window) => app.monitor_of(window),
        }
    }

    fn size(&self, app: &App) -> Option<Size<i32, Physical>> {
        let monitor = self.monitor(app)?;
        let size = match self {
            Self::Screen(_, area) => area.size,
            Self::Window(window) if window.alive() => {
                let scale = app.output_of(monitor)?.current_scale().fractional_scale();
                window.geometry().size.to_physical_precise_round(scale)
            }
            Self::Window(_) => return None,
        };
        (size.w > 0 && size.h > 0).then_some(size)
    }
}

/// Which protocol asked for a picture.
#[derive(Debug, Clone, PartialEq)]
enum Frame {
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

    fn ready(&self, size: Size<i32, Physical>, turn: Transform, now: Duration) {
        let (high, low) = ((now.as_secs() >> 32) as u32, now.as_secs() as u32);
        match self {
            Self::Wlr(frame, with_damage) => {
                frame.flags(Flags::empty());
                if *with_damage {
                    frame.damage(0, 0, size.w as u32, size.h as u32);
                }
                frame.ready(high, low, now.subsec_nanos());
            }
            Self::Ext(frame) => {
                frame.transform(turn.into());
                frame.damage(0, 0, size.w, size.h);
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
    pointer: bool,
    /// Wait until something changed.
    wait: bool,
}

/// A program that keeps taking pictures.
#[derive(Debug)]
struct Session {
    resource: ExtImageCopyCaptureSessionV1,
    source: Option<Source>,
    /// As the program was last told.
    size: Size<i32, Physical>,
    pointer: bool,
    started: bool,
}

#[derive(Debug, Default)]
pub struct Capture {
    requests: Vec<Request>,
    sessions: Vec<Session>,
    /// The screens that were drawn since the last pictures were taken.
    pub changed: HashSet<MonitorId>,
}

impl Capture {
    pub fn create_globals(display: &DisplayHandle) {
        display.create_global::<App, ZwlrScreencopyManagerV1, _>(3, ());
        display.create_global::<App, ExtImageCopyCaptureManagerV1, _>(1, ());
        display.create_global::<App, ExtOutputImageCaptureSourceManagerV1, _>(1, ());
        display.create_global::<App, ExtForeignToplevelImageCaptureSourceManagerV1, _>(1, ());
    }
}

/// Draw `source`, which is on this screen, into memory and return it as rows without gaps.
pub fn draw<R, T>(
    app: &App,
    renderer: &mut R,
    pictures: &mut Pictures<R::TextureId>,
    source: &Source,
    pointer: bool,
) -> Result<Vec<u8>, Box<dyn Error>>
where
    R: Renderer + ImportAll + ImportMem + KeepTexture + ExportMem + Offscreen<T> + Bind<T>,
    R::TextureId: Texture + Clone + Send + 'static,
    R::Error: Send + Sync + 'static,
{
    let output = app.output.as_ref().ok_or("no output")?;
    let scale = output.current_scale().fractional_scale();
    let (elements, whole, area, turn) = match source {
        Source::Screen(_, area) => {
            let pointer = if pointer {
                PointerIn::Picture
            } else {
                PointerIn::Nothing
            };
            let whole = output.current_mode().ok_or("no mode")?.size;
            let elements = render::elements(app, renderer, pictures, pointer, false);
            (elements, whole, *area, app.rotation.current())
        }
        Source::Window(window) => {
            let size = source.size(app).ok_or("the window is gone")?;
            let elements = render::window_elements(renderer, window, scale.into());
            let area = Rectangle::from_size(size);
            (elements, size, area, Transform::Normal)
        }
    };
    let in_buffer = |size: Size<i32, Physical>| Size::<i32, Buffer>::from((size.w, size.h));
    let mut picture = renderer.create_buffer(Fourcc::Xrgb8888, in_buffer(whole))?;
    let mut target = renderer.bind(&mut picture)?;
    OutputDamageTracker::new(whole, scale, turn).render_output(
        renderer,
        &mut target,
        0,
        &elements,
        app.colors.background,
    )?;
    let area = Rectangle::new((area.loc.x, area.loc.y).into(), in_buffer(area.size));
    let mapping = renderer.copy_framebuffer(&target, area, Fourcc::Xrgb8888)?;
    Ok(renderer.map_texture(&mapping)?.to_vec())
}

fn fits(data: &BufferData, size: Size<i32, Physical>) -> bool {
    (data.width, data.height) == (size.w, size.h)
        && data.format == FORMAT
        && data.stride >= size.w * BYTES
}

/// Copy a picture into a program's buffer. Returns false if it does not fit.
#[allow(unsafe_code)]
fn write(buffer: &WlBuffer, size: Size<i32, Physical>, pixels: &[u8]) -> bool {
    let row = (size.w * BYTES) as usize;
    with_buffer_contents_mut(buffer, |start, length, data| {
        if !fits(&data, size) || pixels.len() != row * size.h as usize {
            return false;
        }
        let (Ok(offset), stride) = (usize::try_from(data.offset), data.stride as usize) else {
            return false;
        };
        for (y, line) in pixels.chunks_exact(row).enumerate() {
            let at = offset + y * stride;
            if at + row > length {
                return false;
            }
            // SAFETY: `at + row` is within the `length` bytes that `start` points to,
            // as was just checked. The program may change them at the same time, so
            // this makes no reference to them and only writes. `line` is our own
            // memory, so the two do not overlap.
            unsafe { std::ptr::copy_nonoverlapping(line.as_ptr(), start.add(at), row) };
        }
        true
    })
    .unwrap_or(false)
}

impl App {
    /// Take the pictures that programs are waiting for. Run after drawing.
    pub fn take_pictures(&mut self) {
        self.update_sessions();
        let changed = std::mem::take(&mut self.capture.changed);
        let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.capture.requests)
            .into_iter()
            .filter(|request| request.frame.is_alive())
            .partition(|request| {
                let monitor = request.source.monitor(self);
                // Those of screens and windows that are gone fail.
                !request.wait || monitor.is_none_or(|monitor| changed.contains(&monitor))
            });
        self.capture.requests = later;
        for request in now {
            let monitor = request.source.monitor(self);
            let result = monitor.and_then(|monitor| {
                self.on(monitor, |app| {
                    let turn = match request.source {
                        Source::Screen(..) => app.rotation.current(),
                        Source::Window(_) => Transform::Normal,
                    };
                    app.take_picture(&request).map(|size| (size, turn))
                })
            });
            match result.unwrap_or(Err(FailureReason::Stopped)) {
                Ok((size, turn)) => {
                    request.frame.ready(size, turn, self.now());
                }
                Err(reason) => request.frame.failed(reason),
            }
        }
    }

    fn take_picture(&mut self, request: &Request) -> Result<Size<i32, Physical>, FailureReason> {
        let window = matches!(request.source, Source::Window(_));
        if window && self.lock.is_locked() {
            return Err(FailureReason::Unknown);
        }
        let size = request.source.size(self).ok_or(FailureReason::Stopped)?;
        // Taken out so that it can borrow the rest of the state.
        let mut backend = self.backend.take().ok_or(FailureReason::Unknown)?;
        let drawn = backend.capture(self, &request.source, request.pointer);
        self.backend = Some(backend);
        let pixels = drawn.map_err(|err| {
            warn!(%err, "could not take a picture of the screen");
            FailureReason::Unknown
        })?;
        if write(&request.buffer, size, &pixels) {
            Ok(size)
        } else {
            Err(FailureReason::BufferConstraints)
        }
    }

    fn whole_screen(&self, monitor: MonitorId) -> Option<Source> {
        let size = self.output_of(monitor)?.current_mode()?.size;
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
            match source.size(self) {
                Some(size) if size != session.size => {
                    session.size = size;
                    announce(&session.resource, size);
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

    fn new_wlr_frame(
        &mut self,
        id: New<ZwlrScreencopyFrameV1>,
        monitor: Option<MonitorId>,
        area: Option<Rectangle<i32, Physical>>,
        pointer: bool,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let whole = monitor.and_then(|monitor| self.whole_screen(monitor));
        let turn = monitor.and_then(|id| self.on(id, |app| app.rotation.current()));
        let turn = turn.unwrap_or(Transform::Normal);
        let area = match (whole, area) {
            (Some(Source::Screen(_, all)), Some(area)) => {
                let turned = turn.transform_size(all.size);
                all.intersection(turn.invert().transform_rect_in(area, &turned))
            }
            (Some(Source::Screen(_, all)), None) => Some(all),
            _ => None,
        };
        let area = area.filter(|area| !area.is_empty());
        let data = WlrFrame {
            monitor: monitor.unwrap_or(self.here),
            area: area.unwrap_or_default(),
            pointer,
            used: AtomicBool::new(false),
        };
        let frame = data_init.init(id, data);
        let Some(size) = area.map(|area| area.size) else {
            frame.failed();
            return;
        };
        let (w, h) = (size.w as u32, size.h as u32);
        frame.buffer(FORMAT, w, h, w * BYTES as u32);
        if frame.version() >= wlr_frame::EVT_BUFFER_DONE_SINCE {
            frame.buffer_done();
        }
    }
}

fn announce(session: &ExtImageCopyCaptureSessionV1, size: Size<i32, Physical>) {
    session.buffer_size(size.w as u32, size.h as u32);
    session.shm_format(FORMAT);
    session.done();
}

// ---- wlr-screencopy ----

#[derive(Debug)]
pub struct WlrFrame {
    monitor: MonitorId,
    area: Rectangle<i32, Physical>,
    pointer: bool,
    used: AtomicBool,
}

/// The managers have nothing to say when a program connects.
macro_rules! plain_global {
    ($($interface:ty),*) => {$(
        impl GlobalDispatch<$interface, ()> for App {
            fn bind(
                _app: &mut Self,
                _display: &DisplayHandle,
                _client: &Client,
                resource: New<$interface>,
                _data: &(),
                data_init: &mut DataInit<'_, Self>,
            ) {
                data_init.init(resource, ());
            }

            fn can_view(client: Client, _data: &()) -> bool {
                may(&client, Feature::Screenshots)
            }
        }
    )*};
}
plain_global!(
    ZwlrScreencopyManagerV1,
    ExtImageCopyCaptureManagerV1,
    ExtOutputImageCaptureSourceManagerV1,
    ExtForeignToplevelImageCaptureSourceManagerV1
);

impl Dispatch<ZwlrScreencopyManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        _resource: &ZwlrScreencopyManagerV1,
        request: wlr_manager::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wlr_manager::Request::CaptureOutput {
                frame,
                overlay_cursor,
                output,
            } => {
                let monitor = app.monitor_for(&output);
                app.new_wlr_frame(frame, monitor, None, overlay_cursor != 0, data_init);
            }
            wlr_manager::Request::CaptureOutputRegion {
                frame,
                overlay_cursor,
                x,
                y,
                width,
                height,
                output,
            } => {
                let monitor = app.monitor_for(&output);
                let scale = monitor
                    .and_then(|monitor| app.output_of(monitor))
                    .map_or(1.0, |o| o.current_scale().fractional_scale());
                let area = Rectangle::new((x, y).into(), (width.max(0), height.max(0)).into())
                    .to_f64()
                    .to_physical_precise_round(scale);
                let pointer = overlay_cursor != 0;
                app.new_wlr_frame(frame, monitor, Some(area), pointer, data_init);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, WlrFrame> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ZwlrScreencopyFrameV1,
        request: wlr_frame::Request,
        data: &WlrFrame,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let (buffer, wait) = match request {
            wlr_frame::Request::Copy { buffer } => (buffer, false),
            wlr_frame::Request::CopyWithDamage { buffer } => (buffer, true),
            _ => return,
        };
        if data.used.swap(true, Ordering::Relaxed) {
            resource.post_error(wlr_frame::Error::AlreadyUsed, "this frame was used before");
            return;
        }
        app.capture.requests.push(Request {
            frame: Frame::Wlr(resource.clone(), wait),
            buffer,
            source: Source::Screen(data.monitor, data.area),
            pointer: data.pointer,
            wait,
        });
    }
}

// ---- ext-image-copy-capture ----

type ExtSource = Option<Source>;

impl Dispatch<ExtOutputImageCaptureSourceManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        _resource: &ExtOutputImageCaptureSourceManagerV1,
        request: output_source::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let output_source::Request::CreateSource { source, output } = request {
            let monitor = app.monitor_for(&output);
            data_init.init(
                source,
                monitor.and_then(|monitor| app.whole_screen(monitor)),
            );
        }
    }
}

impl Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        _resource: &ExtForeignToplevelImageCaptureSourceManagerV1,
        request: toplevel_source::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let toplevel_source::Request::CreateSource {
            source,
            toplevel_handle,
        } = request
        {
            let handle = ForeignToplevelHandle::from_resource(&toplevel_handle);
            let window = handle.and_then(|handle| app.toplevels.window(&handle));
            data_init.init(source, window.map(Source::Window));
        }
    }
}

impl Dispatch<ExtImageCaptureSourceV1, ExtSource> for App {
    fn request(
        _app: &mut Self,
        _client: &Client,
        _resource: &ExtImageCaptureSourceV1,
        _request: source::Request,
        _data: &ExtSource,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        // It can only be destroyed.
    }
}

impl Dispatch<ExtImageCopyCaptureManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        _resource: &ExtImageCopyCaptureManagerV1,
        request: manager::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            manager::Request::CreateSession {
                session,
                source,
                options,
            } => {
                let source = source.data::<ExtSource>().cloned().flatten();
                let resource = data_init.init(session, ());
                let size = source.as_ref().and_then(|source| source.size(app));
                let Some(size) = size else {
                    resource.stopped();
                    return;
                };
                announce(&resource, size);
                app.capture.sessions.push(Session {
                    resource,
                    source,
                    size,
                    pointer: matches!(options, WEnum::Value(o) if o.contains(Options::PaintCursors)),
                    started: false,
                });
            }
            // tapwm draws the pointer into the picture, and does not offer it on its
            // own.
            manager::Request::CreatePointerCursorSession { session, .. } => {
                data_init.init(session, ());
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, ()> for App {
    fn request(
        _app: &mut Self,
        _client: &Client,
        _resource: &ExtImageCopyCaptureCursorSessionV1,
        request: cursor_session::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let cursor_session::Request::GetCaptureSession { session } = request {
            data_init.init(session, ()).stopped();
        }
    }
}

/// The session that a frame belongs to, and the buffer to use.
#[derive(Debug)]
pub struct ExtFrame {
    session: ExtImageCopyCaptureSessionV1,
    buffer: Mutex<Option<WlBuffer>>,
    used: AtomicBool,
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for App {
    fn request(
        _app: &mut Self,
        _client: &Client,
        resource: &ExtImageCopyCaptureSessionV1,
        request: session::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let session::Request::CreateFrame { frame } = request {
            let data = ExtFrame {
                session: resource.clone(),
                buffer: Mutex::new(None),
                used: AtomicBool::new(false),
            };
            data_init.init(frame, data);
        }
    }

    fn destroyed(
        app: &mut Self,
        _client: ClientId,
        resource: &ExtImageCopyCaptureSessionV1,
        _data: &(),
    ) {
        let sessions = &mut app.capture.sessions;
        sessions.retain(|session| session.resource != *resource);
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ExtFrame> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ExtImageCopyCaptureFrameV1,
        request: frame::Request,
        data: &ExtFrame,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            frame::Request::AttachBuffer { buffer } => {
                if let Ok(mut attached) = data.buffer.lock() {
                    *attached = Some(buffer);
                }
            }
            frame::Request::Capture => {
                if data.used.swap(true, Ordering::Relaxed) {
                    let message = "this frame was used before";
                    resource.post_error(frame::Error::AlreadyCaptured, message);
                    return;
                }
                let buffer = data.buffer.lock().ok().and_then(|mut buffer| buffer.take());
                let Some(buffer) = buffer else {
                    resource.post_error(frame::Error::NoBuffer, "there is no buffer");
                    return;
                };
                let sessions = &mut app.capture.sessions;
                let session = sessions.iter_mut().find(|s| s.resource == data.session);
                let Some((session, source)) = session.and_then(|s| {
                    let source = s.source.clone()?;
                    Some((s, source))
                }) else {
                    resource.failed(FailureReason::Stopped);
                    return;
                };
                app.capture.requests.push(Request {
                    frame: Frame::Ext(resource.clone()),
                    buffer,
                    source,
                    pointer: session.pointer,
                    wait: std::mem::replace(&mut session.started, true),
                });
            }
            // The whole picture is always written.
            _ => {}
        }
    }
}
