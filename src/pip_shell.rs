//! The protocol by which apps say that a window is picture-in-picture (xx-pip).
//!
//! It is experimental, and Smithay does not have it. Such a window builds on an
//! `xdg_surface`, as normal ones do. Smithay only expects its own kinds of windows there, so
//! what concerns a picture-in-picture window is handled here before it gets that far.

use smithay::{
    reexports::{
        wayland_protocols::xdg::shell::server::{
            xdg_popup::XdgPopup,
            xdg_positioner::XdgPositioner,
            xdg_surface::{self, XdgSurface},
            xdg_toplevel::XdgToplevel,
            xdg_wm_base::{self, XdgWmBase},
        },
        wayland_server::{
            backend::{ClientId, ObjectId},
            delegate_dispatch, delegate_global_dispatch,
            protocol::wl_surface::WlSurface,
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
        },
    },
    utils::Rectangle,
    wayland::{
        compositor::{give_role, with_states},
        shell::xdg::{
            SurfaceCachedState, XdgPositionerUserData, XdgShellState, XdgShellSurfaceUserData,
            XdgSurfaceUserData, XdgWmBaseUserData,
        },
    },
};

use crate::{layers::has_content, pip::Edges, state::App};
use protocol::{
    xx_pip_shell_v1::{self, XxPipShellV1},
    xx_pip_v1::{self, XxPipV1},
};

/// Generated from the description of the protocol.
pub mod protocol {
    #![allow(missing_docs, non_camel_case_types, non_upper_case_globals)]
    #![allow(unused, clippy::all)]

    use smithay::reexports::{
        wayland_protocols::xdg::shell::server::*, wayland_server, wayland_server::protocol::*,
    };

    pub mod __interfaces {
        use smithay::reexports::{
            wayland_protocols::xdg::shell::server::__interfaces::*,
            wayland_server::protocol::__interfaces::*,
        };
        wayland_scanner::generate_interfaces!("protocols/xx-pip-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("protocols/xx-pip-v1.xml");
}

const ROLE: &str = "xx_pip_v1";

/// Smithay does not tell which surface an `xdg_surface` was made for.
#[derive(Debug, Default)]
pub struct XdgSurfaces(Vec<(ObjectId, WlSurface)>);

impl XdgSurfaces {
    fn surface_of(&self, xdg: &XdgSurface) -> Option<&WlSurface> {
        let mut known = self.0.iter();
        known.find(|(id, _)| *id == xdg.id()).map(|(_, s)| s)
    }

    /// Note that a program has just made one for this surface.
    fn made_for(&mut self, surface: WlSurface, client: &Client, display: &DisplayHandle) {
        let mut newest = None;
        let result = display
            .backend_handle()
            .with_all_objects_for(client.id(), |id| {
                let is_one = id.interface().name == XdgSurface::interface().name;
                if is_one && !self.0.iter().any(|(known, _)| *known == id) {
                    newest = Some(id);
                }
            });
        // An error means that the program is already gone.
        if let (Ok(()), Some(id)) = (result, newest) {
            self.0.push((id, surface));
        }
    }
}

pub fn create_global(display: &DisplayHandle) {
    display.create_global::<App, XxPipShellV1, _>(1, ());
}

impl GlobalDispatch<XxPipShellV1, ()> for App {
    fn bind(
        _app: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<XxPipShellV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<XxPipShellV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        shell: &XxPipShellV1,
        request: xx_pip_shell_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use xx_pip_shell_v1::Error;
        let xx_pip_shell_v1::Request::GetPip { id, xdg_surface } = request else {
            // The only other one is to destroy it.
            return;
        };
        let role = data_init.init(id, ());
        let Some(surface) = app.xdg_surfaces.surface_of(&xdg_surface).cloned() else {
            return;
        };
        if give_role(&surface, ROLE).is_err() || app.is_pip(&surface) {
            shell.post_error(Error::Role, "the surface already has a role");
        } else if has_content(&surface) {
            shell.post_error(
                Error::AlreadyConstructed,
                "the surface already has a buffer",
            );
        } else {
            app.new_pip(role, xdg_surface, surface);
        }
    }
}

impl Dispatch<XxPipV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        role: &XxPipV1,
        request: xx_pip_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use xx_pip_v1::{Error, Request};
        match request {
            Request::Move { serial, .. } => app.pip_move_requested(role, serial.into()),
            Request::Resize { serial, edges, .. } => {
                let edges = edges.into_result().ok();
                match edges.map(|edge| Edges::from_bits(edge as u32)) {
                    Some(edges) => app.pip_resize_requested(role, serial.into(), edges),
                    None => role.post_error(Error::InvalidResizeEdge, "there is no such edge"),
                }
            }
            Request::SetAppId { app_id } => app.name_pip(role, app_id),
            Request::SetOrigin { origin } if app.pip_surface(role) == Some(&origin) => {
                role.post_error(Error::InvalidOrigin, "a window cannot come from itself");
            }
            // It does not fly out of its app's window, so where that was does not matter.
            _ => {}
        }
    }

    fn destroyed(app: &mut Self, _: ClientId, role: &XxPipV1, _data: &()) {
        app.remove_pip(role);
    }
}

impl Dispatch<XdgWmBase, XdgWmBaseUserData> for App {
    fn request(
        app: &mut Self,
        client: &Client,
        wm_base: &XdgWmBase,
        request: xdg_wm_base::Request,
        data: &XdgWmBaseUserData,
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let surface = match &request {
            xdg_wm_base::Request::GetXdgSurface { surface, .. } => Some(surface.clone()),
            _ => None,
        };
        <XdgShellState as Dispatch<XdgWmBase, XdgWmBaseUserData, App>>::request(
            app, client, wm_base, request, data, display, data_init,
        );
        if let Some(surface) = surface {
            app.xdg_surfaces.made_for(surface, client, display);
        }
    }

    fn destroyed(app: &mut Self, client: ClientId, wm_base: &XdgWmBase, data: &XdgWmBaseUserData) {
        <XdgShellState as Dispatch<XdgWmBase, XdgWmBaseUserData, App>>::destroyed(
            app, client, wm_base, data,
        );
    }
}

impl Dispatch<XdgSurface, XdgSurfaceUserData> for App {
    fn request(
        app: &mut Self,
        client: &Client,
        xdg: &XdgSurface,
        request: xdg_surface::Request,
        data: &XdgSurfaceUserData,
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use xdg_surface::{Error, Request};
        let surface = app.xdg_surfaces.surface_of(xdg);
        if let Some(surface) = surface.filter(|surface| app.is_pip(surface)).cloned() {
            match request {
                Request::SetWindowGeometry {
                    x,
                    y,
                    width,
                    height,
                } => {
                    if width <= 0 || height <= 0 {
                        xdg.post_error(Error::InvalidSize, "a window cannot be that small");
                        return;
                    }
                    let geometry = Rectangle::new((x, y).into(), (width, height).into());
                    with_states(&surface, |states| {
                        let mut state = states.cached_state.get::<SurfaceCachedState>();
                        state.pending().geometry = Some(geometry);
                    });
                    return;
                }
                Request::AckConfigure { serial } => {
                    if !app.pip_acknowledged(&surface, serial.into()) {
                        xdg.post_error(Error::InvalidSerial, "nothing was sent with this serial");
                    }
                    return;
                }
                _ => {}
            }
        }
        <XdgShellState as Dispatch<XdgSurface, XdgSurfaceUserData, App>>::request(
            app, client, xdg, request, data, display, data_init,
        );
    }

    fn destroyed(app: &mut Self, _: ClientId, xdg: &XdgSurface, _data: &XdgSurfaceUserData) {
        app.xdg_surfaces.0.retain(|(id, _)| *id != xdg.id());
    }
}

// The same as `delegate_xdg_shell!`, but for the two above.
delegate_global_dispatch!(App: [XdgWmBase: ()] => XdgShellState);
delegate_dispatch!(App: [XdgPositioner: XdgPositionerUserData] => XdgShellState);
delegate_dispatch!(App: [XdgPopup: XdgShellSurfaceUserData] => XdgShellState);
delegate_dispatch!(App: [XdgToplevel: XdgShellSurfaceUserData] => XdgShellState);
