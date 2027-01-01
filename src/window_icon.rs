//! Icons that apps send for their windows (the xdg-toplevel-icon protocol).
//!
//! Most apps give up their buffers as soon as they have set the icon, so this copies the pixels
//! right then. The copy becomes the icon of the window with its next commit.
//!
//! Smithay 0.7 has this protocol too, but it ends apps that destroy a buffer after the icon, which
//! is allowed.

use std::sync::{Mutex, MutexGuard, PoisonError};

use smithay::{
    desktop::Window,
    reexports::{
        wayland_protocols::xdg::toplevel_icon::v1::server::{
            xdg_toplevel_icon_manager_v1::{self, XdgToplevelIconManagerV1},
            xdg_toplevel_icon_v1::{self, XdgToplevelIconV1},
        },
        wayland_server::{
            backend::ClientId,
            protocol::{wl_buffer::WlBuffer, wl_shm::Format},
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
        },
    },
    wayland::{
        compositor::{with_states, Cacheable},
        shm::{with_buffer_contents, BufferData},
    },
};
use tapdraw::{
    tiny_skia::{Pixmap, PremultipliedColorU8},
    WindowIcon,
};

use crate::state::App;

/// The size that apps are asked for, in logical pixels. It is the largest one in the overview.
const PREFERRED: i32 = 128;
/// Larger pictures are not even looked at.
const LARGEST: i32 = 1024;
/// Bytes of a pixel.
const BYTES: usize = 4;

/// The icon of a window, which changes when the window commits.
#[derive(Debug, Clone, Default)]
struct Attached(Option<WindowIcon>);

impl Cacheable for Attached {
    fn commit(&mut self, _display: &DisplayHandle) -> Self {
        self.clone()
    }

    fn merge_into(self, into: &mut Self, _display: &DisplayHandle) {
        *into = self;
    }
}

/// The icons that apps have not let go of.
#[derive(Debug, Default)]
pub struct WindowIcons(Vec<XdgToplevelIconV1>);

impl WindowIcons {
    pub fn create_global(display: &DisplayHandle) {
        display.create_global::<App, XdgToplevelIconManagerV1, _>(1, ());
    }

    /// An app has to keep the buffers for as long as the icon.
    pub fn buffer_destroyed(&self, buffer: &WlBuffer) {
        let has_it = |icon: &&XdgToplevelIconV1| {
            let draft = icon.data::<Draft>();
            draft.is_some_and(|draft| draft.parts().buffers.contains(buffer))
        };
        for icon in self.0.iter().filter(has_it) {
            let error = xdg_toplevel_icon_v1::Error::NoBuffer;
            icon.post_error(error, "a buffer was destroyed before the icon");
        }
    }
}

/// What an app has put together.
#[derive(Debug, Default)]
pub struct Draft(Mutex<Parts>);

#[derive(Debug, Default)]
struct Parts {
    name: String,
    buffers: Vec<WlBuffer>,
    /// It was given to a window, so it cannot change any more.
    is_final: bool,
}

impl Draft {
    fn parts(&self) -> MutexGuard<'_, Parts> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn finish(&self) -> Option<WindowIcon> {
        let mut parts = self.parts();
        parts.is_final = true;
        WindowIcon::new(&parts.name, best(&parts.buffers).and_then(copy))
    }
}

/// What the app of a window sent as its icon.
pub fn window_icon(window: &Window) -> Option<WindowIcon> {
    with_states(window.toplevel()?.wl_surface(), |states| {
        states.cached_state.get::<Attached>().current().0.clone()
    })
}

impl GlobalDispatch<XdgToplevelIconManagerV1, ()> for App {
    fn bind(
        _app: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        manager: New<XdgToplevelIconManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(manager, ());
        manager.icon_size(PREFERRED);
        manager.done();
    }
}

impl Dispatch<XdgToplevelIconManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        _manager: &XdgToplevelIconManagerV1,
        request: xdg_toplevel_icon_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_toplevel_icon_manager_v1::Request::CreateIcon { id } => {
                let icon = data_init.init(id, Draft::default());
                app.window_icons.0.push(icon);
            }
            xdg_toplevel_icon_manager_v1::Request::SetIcon { toplevel, icon } => {
                let icon = icon.and_then(|icon| icon.data::<Draft>()?.finish());
                if let Some(toplevel) = app.protocols.xdg_shell.get_toplevel(&toplevel) {
                    with_states(toplevel.wl_surface(), |states| {
                        states.cached_state.get::<Attached>().pending().0 = icon;
                    });
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgToplevelIconV1, Draft> for App {
    fn request(
        _app: &mut Self,
        _client: &Client,
        icon: &XdgToplevelIconV1,
        request: xdg_toplevel_icon_v1::Request,
        draft: &Draft,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use xdg_toplevel_icon_v1::{Error, Request};
        if let Request::Destroy = request {
            return;
        }
        let mut parts = draft.parts();
        if parts.is_final {
            icon.post_error(Error::Immutable, "the icon already belongs to a window");
            return;
        }
        match request {
            Request::SetName { icon_name } => parts.name = icon_name,
            Request::AddBuffer { buffer, .. } => {
                let is_square = |data: BufferData| data.width == data.height;
                let fits = with_buffer_contents(&buffer, |_, _, data| is_square(data));
                if fits.unwrap_or(false) {
                    parts.buffers.push(buffer);
                } else {
                    icon.post_error(Error::InvalidBuffer, "it must be square and from wl_shm");
                }
            }
            _ => {}
        }
    }

    fn destroyed(app: &mut Self, _: ClientId, icon: &XdgToplevelIconV1, _draft: &Draft) {
        app.window_icons.0.retain(|known| known != icon);
    }
}

/// The smallest buffer that is as large as the icon that is kept, or else the largest. Of two in
/// the same size, the last one counts.
fn best(buffers: &[WlBuffer]) -> Option<&WlBuffer> {
    let sized = buffers.iter().rev().filter_map(|buffer| {
        let side = with_buffer_contents(buffer, |_, _, data| data.width).ok()?;
        (1..=LARGEST).contains(&side).then_some((buffer, side))
    });
    let enough = WindowIcon::SIDE as i32;
    let best = sized.min_by_key(|(_, side)| (*side < enough, (side - enough).abs()));
    best.map(|(buffer, _)| buffer)
}

/// Copy the picture out of the memory of an app.
fn copy(buffer: &WlBuffer) -> Option<Pixmap> {
    let (bytes, data) = with_buffer_contents(buffer, read).ok()??;
    let mut picture = Pixmap::new(data.width as u32, data.height as u32)?;
    let opaque = data.format == Format::Xrgb8888;
    for (to, from) in picture
        .pixels_mut()
        .iter_mut()
        .zip(bytes.chunks_exact(BYTES))
    {
        let alpha = if opaque { 255 } else { from[3] };
        // Apps can get this wrong, but no color can be stronger than the alpha.
        let [b, g, r] = [from[0], from[1], from[2]].map(|part| part.min(alpha));
        *to = PremultipliedColorU8::from_rgba(r, g, b, alpha)?;
    }
    Some(picture)
}

/// The bytes of a picture, without what is between its rows.
#[allow(unsafe_code)]
fn read(start: *const u8, length: usize, data: BufferData) -> Option<(Vec<u8>, BufferData)> {
    if !matches!(data.format, Format::Argb8888 | Format::Xrgb8888) {
        return None;
    }
    let number = |value: i32| usize::try_from(value).ok();
    let row = number(data.width)?.checked_mul(BYTES)?;
    let (height, stride) = (number(data.height)?, number(data.stride)?);
    let offset = number(data.offset)?;
    let mut bytes = vec![0; row.checked_mul(height)?];
    for (y, line) in bytes.chunks_exact_mut(row).enumerate() {
        let at = y.checked_mul(stride)?.checked_add(offset)?;
        if at.checked_add(row)? > length {
            return None;
        }
        // SAFETY: `at + row` is within the `length` bytes that `start` points to, as was just
        // checked. The app may change them at the same time, so this makes no reference to them
        // and only copies. `line` is our own memory and `row` long, so the two do not overlap.
        unsafe { std::ptr::copy_nonoverlapping(start.add(at), line.as_mut_ptr(), row) };
    }
    Some((bytes, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pictures_inside_the_memory_are_read() {
        let memory: Vec<u8> = (0..40).collect();
        let data = BufferData {
            offset: 4,
            width: 2,
            height: 2,
            stride: 12,
            format: Format::Argb8888,
        };
        let read = |data| read(memory.as_ptr(), memory.len(), data).map(|(bytes, _)| bytes);
        let rows: Vec<u8> = (4..12).chain(16..24).collect();
        assert_eq!(read(data), Some(rows));
        for wrong in [
            BufferData { offset: 24, ..data },
            BufferData { offset: -4, ..data },
            BufferData { stride: 32, ..data },
            BufferData {
                stride: -12,
                ..data
            },
            BufferData { height: 4, ..data },
            BufferData {
                format: Format::Rgb565,
                ..data
            },
        ] {
            assert_eq!(read(wrong), None, "{wrong:?}");
        }
    }
}
