//! What programs do with the surface of their lock screen after taking the lock
//! screen off it.
//!
//! Dux empties it right after unlocking, which is fine by then. Smithay goes on
//! checking it as a lock screen, which may not be empty, and would disconnect the
//! program. That takes the whole shell down.

use std::sync::{Mutex, PoisonError};

use smithay::{
    reexports::{
        wayland_protocols::ext::session_lock::v1::server::ext_session_lock_surface_v1::{
            ExtSessionLockSurfaceV1, Request,
        },
        wayland_server::{
            backend::ClientId, protocol::wl_surface::WlSurface, Client, DataInit, Dispatch,
            DisplayHandle, Resource,
        },
    },
    wayland::{
        compositor::{
            add_post_commit_hook, add_pre_commit_hook, with_states, BufferAssignment, CachedState,
            SurfaceAttributes,
        },
        session_lock::{ExtLockSurfaceUserData, SessionLockManagerState},
    },
};

use crate::state::App;

/// Marks a surface that was a lock screen.
#[derive(Default)]
struct Former(Mutex<FormerState>);

#[derive(Default)]
struct FormerState {
    /// It is not a lock screen any more.
    former: bool,
    /// The change that is being kept from Smithay's check.
    buffer: Option<BufferAssignment>,
}

/// Must be called before the surface gets its role, so that this runs before
/// Smithay's check.
pub fn allow_former_lock_surfaces(surface: &WlSurface) {
    add_pre_commit_hook::<App, _>(surface, |_app, _display, surface| {
        with_former(surface, |former, attributes| {
            former.buffer = attributes.pending().buffer.take();
        });
    });
    add_post_commit_hook::<App, _>(surface, |_app, _display, surface| {
        with_former(surface, |former, attributes| {
            if let Some(buffer) = former.buffer.take() {
                attributes.current().buffer = Some(buffer);
            }
        });
    });
}

/// Does nothing for all other surfaces.
fn with_former(
    surface: &WlSurface,
    change: impl FnOnce(&mut FormerState, &mut CachedState<SurfaceAttributes>),
) {
    with_states(surface, |states| {
        let Some(former) = states.data_map.get::<Former>() else {
            return;
        };
        let mut former = former.0.lock().unwrap_or_else(PoisonError::into_inner);
        if former.former {
            change(&mut former, &mut states.cached_state.get());
        }
    });
}

fn set_former(surface: &WlSurface, former: bool) {
    with_states(surface, |states| {
        let mark = states.data_map.get_or_insert_threadsafe(Former::default);
        let mut mark = mark.0.lock().unwrap_or_else(PoisonError::into_inner);
        mark.former = former;
    });
}

/// Which surface each lock screen is on. Smithay knows, but does not tell.
#[derive(Debug, Default)]
pub struct LockSurfaces(Vec<(Option<ExtSessionLockSurfaceV1>, WlSurface)>);

impl LockSurfaces {
    pub fn add(&mut self, surface: &WlSurface) {
        set_former(surface, false);
        self.0.retain(|(_, other)| other.is_alive());
        self.0.push((None, surface.clone()));
    }

    /// The first request on a lock screen shows which one it is, because programs
    /// use them in the order they made them. Mixing up two of the same program
    /// would only skip a check.
    fn identify(&mut self, lock: &ExtSessionLockSurfaceV1) -> Option<usize> {
        let known = |(known, _): &(Option<_>, _)| known.as_ref() == Some(lock);
        if let Some(index) = self.0.iter().position(known) {
            return Some(index);
        }
        let client = lock.client();
        let index = self
            .0
            .iter()
            .position(|(known, surface)| known.is_none() && surface.client() == client)?;
        self.0[index].0 = Some(lock.clone());
        Some(index)
    }

    fn remove(&mut self, lock: &ExtSessionLockSurfaceV1) {
        if let Some(index) = self.identify(lock) {
            let (_, surface) = self.0.remove(index);
            if surface.is_alive() {
                set_former(&surface, true);
            }
        }
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, ExtLockSurfaceUserData> for App {
    fn request(
        app: &mut Self,
        client: &Client,
        resource: &ExtSessionLockSurfaceV1,
        request: Request,
        data: &ExtLockSurfaceUserData,
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        app.lock.surfaces.identify(resource);
        <SessionLockManagerState as Dispatch<_, _, App>>::request(
            app, client, resource, request, data, display, data_init,
        );
    }

    fn destroyed(
        app: &mut Self,
        _client: ClientId,
        resource: &ExtSessionLockSurfaceV1,
        _data: &ExtLockSurfaceUserData,
    ) {
        app.lock.surfaces.remove(resource);
    }
}
