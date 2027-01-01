//! Icons that apps send for their windows (the xdg-toplevel-icon protocol).
//!
//! Smithay keeps the buffers that an app sends. Most apps give those up as soon as they have set
//! the icon, so this copies the pixels right then. The copy becomes the icon of the window with
//! its next commit.

use smithay::{
    delegate_xdg_toplevel_icon,
    desktop::Window,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel::XdgToplevel,
        wayland_server::{
            protocol::{wl_buffer::WlBuffer, wl_shm::Format, wl_surface::WlSurface},
            DisplayHandle,
        },
    },
    wayland::{
        compositor::{with_states, Cacheable},
        shm::{with_buffer_contents, BufferData},
        xdg_toplevel_icon::{
            ToplevelIconCachedState, XdgToplevelIconHandler, XdgToplevelIconManager,
        },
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

pub fn create_global(display: &DisplayHandle) -> XdgToplevelIconManager {
    let mut manager = XdgToplevelIconManager::new::<App>(display);
    manager.add_icon_size(PREFERRED);
    manager
}

/// What the app of a window sent as its icon.
pub fn window_icon(window: &Window) -> Option<WindowIcon> {
    with_states(window.toplevel()?.wl_surface(), |states| {
        states.cached_state.get::<Attached>().current().0.clone()
    })
}

impl XdgToplevelIconHandler for App {
    fn set_icon(&mut self, _toplevel: XdgToplevel, surface: WlSurface) {
        with_states(&surface, |states| {
            let mut sent = states.cached_state.get::<ToplevelIconCachedState>();
            // Taking it lets go of the app's memory.
            let sent = std::mem::take(sent.pending());
            let picture = best(sent.buffers()).and_then(copy);
            let icon = WindowIcon::new(sent.icon_name().unwrap_or_default(), picture);
            states.cached_state.get::<Attached>().pending().0 = icon;
        });
    }
}

delegate_xdg_toplevel_icon!(App);

/// The smallest buffer that is as large as the icon that is kept, or else the largest.
fn best(buffers: &[(WlBuffer, i32)]) -> Option<&WlBuffer> {
    let sized = buffers.iter().filter_map(|(buffer, _)| {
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
