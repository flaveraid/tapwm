//! Lets on-screen keyboards type (the virtual-keyboard protocol).
//!
//! Smithay does the work. This only tidies up the keymap on its way there.

use std::{
    fs::File,
    io::{self, Seek, Write},
    os::{fd::OwnedFd, unix::fs::FileExt},
};

use smithay::{
    reexports::{
        rustix::fs::{memfd_create, MemfdFlags},
        wayland_protocols_misc::zwp_virtual_keyboard_v1::server::{
            zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
            zwp_virtual_keyboard_v1::{Request, ZwpVirtualKeyboardV1},
        },
        wayland_server::{
            backend::ClientId, delegate_dispatch, delegate_global_dispatch, Client, DataInit,
            Dispatch, DisplayHandle,
        },
    },
    wayland::virtual_keyboard::{
        VirtualKeyboardManagerGlobalData, VirtualKeyboardManagerState, VirtualKeyboardUserData,
    },
};
use tracing::warn;

use crate::state::App;

/// Far more than any real keymap, which is about 60 kB.
const MAX_KEYMAP: u32 = 4 << 20;

type UserData = VirtualKeyboardUserData<App>;

delegate_global_dispatch!(App: [ZwpVirtualKeyboardManagerV1: VirtualKeyboardManagerGlobalData] => VirtualKeyboardManagerState);
delegate_dispatch!(App: [ZwpVirtualKeyboardManagerV1: ()] => VirtualKeyboardManagerState);

impl Dispatch<ZwpVirtualKeyboardV1, UserData> for App {
    fn request(
        app: &mut Self,
        client: &Client,
        resource: &ZwpVirtualKeyboardV1,
        request: Request,
        data: &UserData,
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let request = match request {
            Request::Keymap { format, fd, size } => match terminated_copy(fd, size) {
                Ok((fd, size)) => {
                    app.typing_clients.insert(client.id());
                    Request::Keymap { format, fd, size }
                }
                Err(err) => {
                    warn!(%err, "could not read the keymap of an on-screen keyboard");
                    return;
                }
            },
            request => request,
        };
        <VirtualKeyboardManagerState as Dispatch<ZwpVirtualKeyboardV1, UserData, App>>::request(
            app, client, resource, request, data, display, data_init,
        );
    }

    fn destroyed(
        app: &mut Self,
        client: ClientId,
        resource: &ZwpVirtualKeyboardV1,
        data: &UserData,
    ) {
        app.typing_clients.remove(&client);
        <VirtualKeyboardManagerState as Dispatch<ZwpVirtualKeyboardV1, UserData, App>>::destroyed(
            app, client, resource, data,
        );
    }
}

/// Copy a keymap and end it with exactly one zero byte.
///
/// Programs disagree on whether the size includes that byte. Smithay 0.7 always
/// drops the last one, which ruins the keymap from wvkbd.
fn terminated_copy(fd: OwnedFd, size: u32) -> io::Result<(OwnedFd, u32)> {
    let file = File::from(fd);
    // Reading anything else, such as a pipe, could block.
    if size > MAX_KEYMAP || !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut text = vec![0; size as usize];
    file.read_exact_at(&mut text, 0)?;
    while text.last() == Some(&0) {
        text.pop();
    }
    text.push(0);
    let mut copy = File::from(memfd_create("keymap", MemfdFlags::CLOEXEC)?);
    copy.write_all(&text)?;
    copy.rewind()?;
    Ok((copy.into(), text.len() as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymaps_end_with_one_zero() {
        for text in [&b"keymap"[..], b"keymap\0", b"keymap\0\0"] {
            let mut file = tempfile::tempfile().unwrap();
            file.write_all(text).unwrap();
            let (copy, size) = terminated_copy(file.into(), text.len() as u32).unwrap();
            let mut read = vec![0; size as usize];
            File::from(copy).read_exact_at(&mut read, 0).unwrap();
            assert_eq!(read, b"keymap\0");
        }
    }

    #[test]
    fn wrong_sizes_and_pipes_are_refused() {
        let file = tempfile::tempfile().unwrap();
        assert!(terminated_copy(file.into(), 100).is_err());
        let (pipe, _other_end) = io::pipe().unwrap();
        assert!(terminated_copy(pipe.into(), 100).is_err());
    }
}
