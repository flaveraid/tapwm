//! `wlr-screencopy-unstable-v1` protocol handlers.

use std::sync::atomic::AtomicBool;

use smithay::{
    reexports::{
        wayland_protocols_wlr::screencopy::v1::server::{
            zwlr_screencopy_frame_v1::{self as wlr_frame, ZwlrScreencopyFrameV1},
            zwlr_screencopy_manager_v1::{self as wlr_manager, ZwlrScreencopyManagerV1},
        },
        wayland_server::{Client, DataInit, Dispatch, DisplayHandle, New, Resource},
    },
    utils::{Physical, Rectangle, Transform},
};

use super::{
    claim_frame, Frame, NewRequest, Outdated, Owner, Source, BYTES, FORMAT, FRAME_REUSED,
    GPU_FORMAT,
};
use crate::{monitors::MonitorId, state::App};

impl App {
    fn new_wlr_frame(
        &mut self,
        manager: &ZwlrScreencopyManagerV1,
        id: New<ZwlrScreencopyFrameV1>,
        monitor: Option<MonitorId>,
        area: Option<Rectangle<i32, Physical>>,
        pointer: bool,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let whole = monitor.and_then(|monitor| self.whole_screen(monitor));
        let turn = monitor.and_then(|id| self.monitors.get(id));
        let turn = turn.map(|monitor| monitor.rotation.current());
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
            monitor: monitor.unwrap_or_else(|| self.monitors.in_use().id),
            manager: manager.clone(),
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
        if self.capture.graphics_card.is_some()
            && frame.version() >= wlr_frame::EVT_LINUX_DMABUF_SINCE
        {
            frame.linux_dmabuf(GPU_FORMAT as u32, w, h);
        }
        if frame.version() >= wlr_frame::EVT_BUFFER_DONE_SINCE {
            frame.buffer_done();
        }
    }
}

// ---- wlr-screencopy ----

#[derive(Debug)]
pub struct WlrFrame {
    monitor: MonitorId,
    manager: ZwlrScreencopyManagerV1,
    area: Rectangle<i32, Physical>,
    pointer: bool,
    used: AtomicBool,
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        manager: &ZwlrScreencopyManagerV1,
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
                let monitor = app.monitors.with_output(&output).map(|monitor| monitor.id);
                let pointer = overlay_cursor != 0;
                app.new_wlr_frame(manager, frame, monitor, None, pointer, data_init);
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
                let monitor = app.monitors.with_output(&output).map(|monitor| monitor.id);
                let scale = monitor
                    .and_then(|monitor| app.monitors.output_of(monitor))
                    .map_or(1.0, |o| o.current_scale().fractional_scale());
                let area = Rectangle::new((x, y).into(), (width.max(0), height.max(0)).into())
                    .to_f64()
                    .to_physical_precise_round(scale);
                let pointer = overlay_cursor != 0;
                app.new_wlr_frame(manager, frame, monitor, Some(area), pointer, data_init);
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
        if !claim_frame(&data.used) {
            resource.post_error(wlr_frame::Error::AlreadyUsed, FRAME_REUSED);
            return;
        }
        let owner = Owner::Manager {
            manager: data.manager.clone(),
            monitor: data.monitor,
            area: data.area,
            pointer: data.pointer,
        };
        app.capture.queue(
            owner,
            app.now(),
            NewRequest {
                // This protocol has no way to say what is in the buffer.
                outdated: Outdated::Everything,
                frame: Frame::Wlr(resource.clone(), wait),
                buffer,
                source: Source::Screen(data.monitor, data.area),
                pointer: data.pointer,
                wait,
            },
        );
    }
}
