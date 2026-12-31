//! `ext-image-copy-capture-v1` and capture-source protocol handlers.

use std::sync::{atomic::AtomicBool, Mutex};

use smithay::{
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
        wayland_server::{
            backend::ClientId, protocol::wl_buffer::WlBuffer, Client, DataInit, Dispatch,
            DisplayHandle, Resource, WEnum,
        },
    },
    utils::{Physical, Rectangle, Size},
    wayland::foreign_toplevel_list::ForeignToplevelHandle,
};

use super::{
    claim_frame, few, Area, Frame, GraphicsCard, NewRequest, Outdated, Owner, Session, Source,
    FORMAT, FRAME_REUSED, GPU_FORMAT, MOST_AREAS,
};
use crate::state::App;

pub(super) fn announce(
    session: &ExtImageCopyCaptureSessionV1,
    size: Size<i32, Physical>,
    graphics_card: Option<&GraphicsCard>,
) {
    session.buffer_size(size.w as u32, size.h as u32);
    session.shm_format(FORMAT);
    if let Some(GraphicsCard { device, modifiers }) = graphics_card {
        let modifiers = modifiers.iter().map(|modifier| u64::from(*modifier));
        session.dmabuf_device(device.to_ne_bytes().to_vec());
        session.dmabuf_format(
            GPU_FORMAT as u32,
            modifiers.flat_map(u64::to_ne_bytes).collect(),
        );
    }
    session.done();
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
            let monitor = app.monitors.with_output(&output);
            data_init.init(
                source,
                monitor.and_then(|monitor| app.whole_screen(monitor.id)),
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
                let size = source
                    .as_ref()
                    .and_then(|source| source.size(&app.monitors));
                let Some(size) = size else {
                    resource.stopped();
                    return;
                };
                announce(&resource, size, app.capture.graphics_card.as_ref());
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
    outdated: Mutex<Vec<Area>>,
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
                outdated: Mutex::default(),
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
            frame::Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } => {
                if x < 0 || y < 0 || width <= 0 || height <= 0 {
                    let message = "that is not an area";
                    resource.post_error(frame::Error::InvalidBufferDamage, message);
                    return;
                }
                if let Ok(mut outdated) = data.outdated.lock() {
                    let area = Rectangle::new((x, y).into(), (width, height).into());
                    outdated.push(area);
                    // Do not let a program pile them up.
                    if outdated.len() > MOST_AREAS {
                        *outdated = few(std::mem::take(&mut outdated));
                    }
                }
            }
            frame::Request::Capture => {
                if !claim_frame(&data.used) {
                    resource.post_error(frame::Error::AlreadyCaptured, FRAME_REUSED);
                    return;
                }
                let buffer = data.buffer.lock().ok().and_then(|mut buffer| buffer.take());
                let Some(buffer) = buffer else {
                    resource.post_error(frame::Error::NoBuffer, "there is no buffer");
                    return;
                };
                let now = app.now();
                let outdated = data.outdated.lock().map(|mut o| std::mem::take(&mut *o));
                let sessions = &mut app.capture.sessions;
                let session = sessions.iter_mut().find(|s| s.resource == data.session);
                let Some((session, source)) = session.and_then(|s| {
                    let source = s.source.clone()?;
                    Some((s, source))
                }) else {
                    resource.failed(FailureReason::Stopped);
                    return;
                };
                let pointer = session.pointer;
                let wait = std::mem::replace(&mut session.started, true);
                let owner = Owner::Session(data.session.clone());
                app.capture.queue(
                    owner,
                    now,
                    NewRequest {
                        outdated: outdated.map_or(Outdated::Everything, Outdated::Areas),
                        frame: Frame::Ext(resource.clone()),
                        buffer,
                        source,
                        pointer,
                        wait,
                    },
                );
            }
            _ => {}
        }
    }
}
