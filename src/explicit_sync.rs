//! Explicit GPU sync (`linux-drm-syncobj`): apps say when a buffer is drawn, and are told when
//! tapwm no longer reads it.
//!
//! Smithay tells an app that its buffer is free once nothing holds a [`Buffer`]. The graphics
//! card may still be reading it then, so a frame keeps [`Held`] until it is done.

use smithay::{
    backend::{
        drm::DrmDeviceFd,
        renderer::{
            element::{RenderElement, UnderlyingStorage},
            sync::Fence,
            utils::Buffer,
            Renderer,
        },
    },
    delegate_drm_syncobj,
    reexports::wayland_server::{protocol::wl_surface::WlSurface, Resource},
    wayland::{
        compositor::{add_blocker, add_pre_commit_hook, with_states, CompositorHandler},
        dmabuf::get_dmabuf,
        drm_syncobj::{
            supports_syncobj_eventfd, DrmSyncobjCachedState, DrmSyncobjHandler, DrmSyncobjState,
        },
    },
};
use tracing::{info, warn};

use crate::state::App;

/// Buffers that the graphics card may still be reading.
#[derive(Debug, Default)]
pub struct Held {
    // Never read, but dropping the last copy of one tells its app that it is free.
    _buffers: Vec<Buffer>,
}

impl Held {
    /// The buffers that apps share with the graphics card. Others were copied when they were
    /// loaded, and holding those would make apps use more memory.
    pub fn by<R: Renderer>(renderer: &mut R, elements: &[impl RenderElement<R>]) -> Self {
        let buffers =
            elements
                .iter()
                .filter_map(|element| match element.underlying_storage(renderer) {
                    Some(UnderlyingStorage::Wayland(buffer)) if get_dmabuf(buffer).is_ok() => {
                        Some(buffer.clone())
                    }
                    _ => None,
                });
        Self {
            _buffers: buffers.collect(),
        }
    }
}

impl App {
    /// Offer it if the graphics card can tell the event loop that a buffer is drawn.
    pub fn offer_explicit_sync(&mut self, card: DrmDeviceFd) {
        if supports_syncobj_eventfd(&card) {
            let state = DrmSyncobjState::new::<Self>(&self.display, card);
            self.protocols.explicit_sync = Some(state);
        } else {
            info!("the graphics card does not support explicit sync, so apps use implicit sync");
        }
    }
}

/// Keep showing what a surface had until the graphics card has drawn its new buffer.
pub fn wait_for_buffers(surface: &WlSurface) {
    add_pre_commit_hook::<App, _>(surface, |app, _, surface| {
        let drawn = with_states(surface, |states| {
            let mut sync = states.cached_state.get::<DrmSyncobjCachedState>();
            sync.pending().acquire_point.clone()
        });
        let Some(drawn) = drawn.filter(|point| !point.is_signaled()) else {
            return;
        };
        let Some(client) = surface.client() else {
            return;
        };
        let (blocker, source) = match drawn.generate_blocker() {
            Ok(wait) => wait,
            Err(err) => {
                warn!(%err, "cannot wait for an app to draw");
                return;
            }
        };
        let source = app.loop_handle.insert_source(source, move |(), (), app| {
            let display = app.display.clone();
            app.client_compositor_state(&client)
                .blocker_cleared(app, &display);
            Ok(())
        });
        match source {
            Ok(_) => add_blocker(surface, blocker),
            Err(err) => warn!(%err, "cannot wait for an app to draw"),
        }
    });
}

impl DrmSyncobjHandler for App {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.protocols.explicit_sync.as_mut()
    }
}

delegate_drm_syncobj!(App);
