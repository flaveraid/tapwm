//! Wayland protocol event handlers for [`State`].

use wayland_client::{
    delegate_noop,
    globals::GlobalListContents,
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_callback::{self, WlCallback},
        wl_compositor::WlCompositor,
        wl_output::{self, WlOutput},
        wl_pointer::{self, WlPointer},
        wl_region::WlRegion,
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
        wl_shm::WlShm,
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
        wl_touch::{self, WlTouch},
    },
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
};
#[cfg(feature = "gpu")]
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
    zwp_linux_dmabuf_feedback_v1::{self, ZwpLinuxDmabufFeedbackV1},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};
use wayland_protocols::wp::{
    alpha_modifier::v1::client::{
        wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1,
        wp_alpha_modifier_v1::WpAlphaModifierV1,
    },
    single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::ZwlrLayerShellV1,
    zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};

use super::{is_page, is_panel, State};
use crate::{
    page::Page,
    panel::Plan,
    view::{Part, MOUSE},
};

impl Dispatch<WlTouch, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlTouch,
        event: wl_touch::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let now = state.now();
        let config = state.config.clone();
        match event {
            wl_touch::Event::Down {
                time,
                surface,
                id,
                x,
                y,
                ..
            } => {
                let Some((view, part)) = state.find(&surface) else {
                    return;
                };
                state.fingers.insert(id, (view, part));
                if let (Part::Bubble, Some(bubble)) = (part, &mut state.bubble) {
                    return bubble.down(id, (x, y));
                }
                if is_panel(part) {
                    let down = |plan: &mut Plan| plan.down(id, (x, y), time.into(), now);
                    return state.on_panel(part, down);
                }
                if is_page(part) {
                    let down = |page: &mut Page| page.down(id, (x, y), time.into(), now);
                    return state.on_page(view, part, qh, down);
                }
                if let Some(view) = state.view(view) {
                    view.down(part, id, (x, y), time.into(), now, &config);
                }
            }
            wl_touch::Event::Motion { time, id, x, y } => {
                if let Some((view, part)) = state.fingers.get(&id).copied() {
                    if let (Part::Bubble, Some(bubble)) = (part, &mut state.bubble) {
                        return bubble.motion(id, (x, y));
                    }
                    if part == Part::Panel {
                        let motion = |plan: &mut Plan| plan.motion(id, (x, y), time.into());
                        return state.on_panel(part, motion);
                    }
                    if is_page(part) {
                        let motion = |page: &mut Page| page.motion(id, (x, y), time.into());
                        return state.on_page(view, part, qh, motion);
                    }
                    if let Some(view) = state.view(view) {
                        view.motion(part, id, (x, y), time.into(), now, &config);
                    }
                }
            }
            wl_touch::Event::Up { time, id, .. } => {
                if let Some((view, part)) = state.fingers.remove(&id) {
                    if part == Part::Bubble {
                        let act = state.bubble.as_mut().and_then(|bubble| bubble.up(id));
                        return state.bubble_used(act);
                    }
                    if part == Part::Panel {
                        return state.on_panel(part, |plan| plan.up(id, time.into()));
                    }
                    if is_page(part) {
                        return state.on_page(view, part, qh, |page| page.up(id, time.into()));
                    }
                    if let Some(view) = state.view(view) {
                        view.up(part, id, time.into(), now, &config);
                    }
                }
            }
            wl_touch::Event::Cancel => state.cancel_touches(),
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        /// From linux/input-event-codes.h.
        const LEFT_BUTTON: u32 = 0x110;
        const RIGHT_BUTTON: u32 = 0x111;
        let now = state.now();
        let config = state.config.clone();
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                state.mouse_on = state.find(&surface);
                state.mouse_moved(Some((surface_x, surface_y)), now, &config);
            }
            wl_pointer::Event::Leave { .. } => {
                state.mouse_moved(None, now, &config);
                state.mouse_on = None;
            }
            wl_pointer::Event::Motion {
                time,
                surface_x,
                surface_y,
            } => {
                let pos = (surface_x, surface_y);
                state.mouse_moved(Some(pos), now, &config);
                if let (Some((_, Part::Bubble)), Some(bubble)) = (state.mouse_on, &mut state.bubble)
                {
                    return bubble.motion(MOUSE, pos);
                }
                if let Some((_, part @ Part::Panel)) = state.mouse_on {
                    let motion = |plan: &mut Plan| plan.motion(MOUSE, pos, time.into());
                    return state.on_panel(part, motion);
                }
                if let Some((view, part)) = state.mouse_on.filter(|(_, part)| is_page(*part)) {
                    let motion = |page: &mut Page| page.motion(MOUSE, pos, time.into());
                    return state.on_page(view, part, qh, motion);
                }
                // On the covers, the mouse does not move anything.
                let Some((view, part @ (Part::Bar | Part::Menu))) = state.mouse_on else {
                    return;
                };
                if let Some(view) = state.view(view) {
                    view.motion(part, MOUSE, pos, time.into(), now, &config);
                }
            }
            wl_pointer::Event::Button {
                time,
                button,
                state: is_down,
                ..
            } => {
                let pressed = is_down == WEnum::Value(wl_pointer::ButtonState::Pressed);
                let (pos, at) = (state.mouse_at, time.into());
                let Some((view, part)) = state.mouse_on else {
                    return;
                };
                if let (Part::Bubble, Some(bubble)) = (part, &mut state.bubble) {
                    match (button, pressed) {
                        (LEFT_BUTTON, true) => bubble.down(MOUSE, pos),
                        (LEFT_BUTTON, false) => {
                            let act = bubble.up(MOUSE);
                            state.bubble_used(act);
                        }
                        (_, true) => bubble.close(),
                        _ => {}
                    }
                    return;
                }
                if is_panel(part) {
                    let what = |plan: &mut Plan| match (button, pressed) {
                        (LEFT_BUTTON, true) => plan.down(MOUSE, pos, at, now),
                        (LEFT_BUTTON, false) => plan.up(MOUSE, at),
                        (RIGHT_BUTTON, true) => plan.second_button(),
                        _ => Vec::new(),
                    };
                    if part == Part::Panel || pressed {
                        state.on_panel(part, what);
                    }
                    return;
                }
                if is_page(part) {
                    let what = |page: &mut Page| match (button, pressed) {
                        (LEFT_BUTTON, true) => page.down(MOUSE, pos, at, now),
                        (LEFT_BUTTON, false) => page.up(MOUSE, at),
                        (RIGHT_BUTTON, true) => page.second_button(pos),
                        _ => Vec::new(),
                    };
                    return state.on_page(view, part, qh, what);
                }
                let Some(view) = state.view(view) else { return };
                match (part, button) {
                    (Part::Bar, LEFT_BUTTON) => view.mouse_button(pressed, at, now, &config),
                    (Part::Bar, RIGHT_BUTTON) if pressed => view.second_button(&config),
                    (Part::Menu, LEFT_BUTTON) if pressed => {
                        view.down(part, MOUSE, pos, at, now, &config);
                    }
                    (Part::Menu, LEFT_BUTTON) => view.up(part, MOUSE, at, now, &config),
                    (Part::MenuCover, _) if pressed => view.close_popup(),
                    _ => {}
                }
            }
            wl_pointer::Event::Axis { value, .. } => {
                let Some((view, part)) = state.mouse_on else {
                    return;
                };
                if is_page(part) {
                    return state.on_page(view, part, qh, |page| page.wheel(value));
                }
                match (part, state.view(view)) {
                    (Part::Bar, Some(view)) => view.wheel(value, now),
                    (Part::Panel, _) => state.on_panel(part, |plan| plan.wheel(value)),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(has),
        } = event
        else {
            return;
        };
        if !has.contains(wl_seat::Capability::Touch) {
            if let Some(touch) = state.touch.take() {
                touch.release();
                state.cancel_touches();
            }
        } else if state.touch.is_none() {
            state.touch = Some(seat.get_touch(qh, ()));
        }
        if !has.contains(wl_seat::Capability::Pointer) {
            if let Some(pointer) = state.pointer.take() {
                pointer.release();
            }
        } else if state.pointer.is_none() {
            state.pointer = Some(seat.get_pointer(qh, ()));
        }
        state.has_keys = has.contains(wl_seat::Capability::Keyboard);
        if state.has_keys {
            state.listen(qh);
        } else {
            state.stop_listening();
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, (u32, Part)> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        (id, part): &(u32, Part),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                if is_panel(*part) {
                    if let Some(panel) = &mut state.panel {
                        panel.configured(*part, serial, width, height);
                    }
                } else if let (Part::Bubble, Some(bubble)) = (part, &mut state.bubble) {
                    bubble.configured(serial);
                } else if is_page(*part) {
                    if let Some(page) = state.page(*id, *part) {
                        page.card.configured(serial);
                    }
                } else if let Some(view) = state.view(*id) {
                    view.configured(*part, serial, width, height);
                }
            }
            zwlr_layer_surface_v1::Event::Closed => match (part, state.view(*id)) {
                (Part::Bar, _) => state.remove_view(*id),
                (Part::Panel | Part::PanelCover, _) => state.drop_panel(),
                (Part::Bubble, _) => state.drop_bubble(),
                (Part::Finder, _) => state.drop_search(),
                (Part::New, _) => state.drop_pages(|page| !page.finder.is_over && page.view == *id),
                (Part::Menu | Part::MenuCover, Some(view)) => view.close_popup(),
                _ => {}
            },
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Scale { factor } = event {
            let scale = factor.max(1) as u32;
            if let Some(view) = state.view(*id) {
                view.set_scale(scale);
            }
        }
    }
}

impl Dispatch<WlBuffer, u32> for State {
    fn event(
        state: &mut Self,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            if let Some(panel) = &mut state.panel {
                panel.buffer_released(buffer);
            }
            if let Some(bubble) = &mut state.bubble {
                bubble.buffer_released(buffer);
            }
            for page in &mut state.pages {
                page.buffer_released(buffer);
            }
            if let Some(view) = state.view(*id) {
                view.buffer_released(buffer);
            }
        }
    }
}

/// The screen is ready for the next frame.
impl Dispatch<WlCallback, (u32, Part)> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        (id, part): &(u32, Part),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (Part::Panel, Some(panel)) = (part, &mut state.panel) {
            panel.frame_done();
        } else if let (Part::Bubble, Some(bubble)) = (part, &mut state.bubble) {
            bubble.frame_done();
        } else if is_page(*part) {
            if let Some(page) = state.page(*id, *part) {
                page.card.frame_done();
            }
        } else if let (wl_callback::Event::Done { .. }, Some(view)) = (event, state.view(*id)) {
            view.frame_done(*part);
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == WlOutput::interface().name => {
                state.add_output(registry, name, version, qh);
            }
            wl_registry::Event::GlobalRemove { name } => state.remove_view(name),
            _ => {}
        }
    }
}

delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlRegion);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ZwlrLayerShellV1);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: WpSinglePixelBufferManagerV1);
delegate_noop!(State: WpAlphaModifierV1);
delegate_noop!(State: WpAlphaModifierSurfaceV1);
#[cfg(feature = "gpu")]
delegate_noop!(State: ignore ZwpLinuxDmabufV1);
#[cfg(feature = "gpu")]
delegate_noop!(State: ignore ZwpLinuxBufferParamsV1);

#[cfg(feature = "gpu")]
impl Dispatch<ZwpLinuxDmabufFeedbackV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpLinuxDmabufFeedbackV1,
        event: zwp_linux_dmabuf_feedback_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Some(feedback) = state.globals.dmabuf_feedback.borrow_mut().as_mut() {
            feedback.handle_event(event);
        }
    }
}
