//! Tells panels how many screenfuls there are and which one is showing, and lets them
//! switch (the ext-workspace protocol).
//!
//! tapwm has one strip and no workspaces. But what an indicator for them shows, a row of
//! dots with one lit, is just what is useful here, so each screenful counts as one,
//! and so does the empty screen after the last window while it shows.

use smithay::reexports::{
    wayland_protocols::ext::workspace::v1::server::{
        ext_workspace_group_handle_v1::{self as group, ExtWorkspaceGroupHandleV1},
        ext_workspace_handle_v1::{self as handle, ExtWorkspaceHandleV1},
        ext_workspace_manager_v1::{self as manager, ExtWorkspaceManagerV1},
    },
    wayland_server::{
        backend::ClientId, protocol::wl_output::WlOutput, Client, DataInit, Dispatch,
        DisplayHandle, GlobalDispatch, New, Resource,
    },
};
use tracing::debug;

use crate::{
    limits::{may, Feature},
    state::App,
};

/// A panel that listens.
#[derive(Debug)]
struct Listener {
    manager: ExtWorkspaceManagerV1,
    group: ExtWorkspaceGroupHandleV1,
    /// Numbered from the left.
    handles: Vec<ExtWorkspaceHandleV1>,
    /// What to switch to once it says so.
    wanted: Option<usize>,
}

/// Screenfuls as last announced, and who is listening.
#[derive(Debug)]
pub struct Workspaces {
    listeners: Vec<Listener>,
    count: usize,
    active: usize,
}

impl Workspaces {
    pub fn new(display: &DisplayHandle) -> Self {
        display.create_global::<App, ExtWorkspaceManagerV1, _>(1, ());
        Self {
            listeners: Vec::new(),
            count: 1,
            active: 0,
        }
    }

    pub fn output_bound(&self, output: &WlOutput) {
        for listener in &self.listeners {
            if listener.group.id().same_client_as(&output.id()) {
                listener.group.output_enter(output);
                listener.manager.done();
            }
        }
    }
}

impl Listener {
    /// Bring it up to date. `before` is which one it thinks is showing.
    fn update(
        &mut self,
        display: &DisplayHandle,
        count: usize,
        active: usize,
        before: Option<usize>,
    ) {
        for handle in self.handles.drain(count.min(self.handles.len())..) {
            self.group.workspace_leave(&handle);
            handle.removed();
        }
        let known = self.handles.len();
        for index in known..count {
            let Some(handle) = self.create(display) else {
                return;
            };
            self.manager.workspace(&handle);
            handle.name((index + 1).to_string());
            handle.coordinates((index as u32).to_ne_bytes().to_vec());
            handle.capabilities(handle::WorkspaceCapabilities::Activate);
            self.group.workspace_enter(&handle);
            self.handles.push(handle);
        }
        for (index, handle) in self.handles.iter().enumerate() {
            let is_new = index >= known;
            if is_new || (index == active) != (Some(index) == before) {
                handle.state(if index == active {
                    handle::State::Active
                } else {
                    handle::State::empty()
                });
            }
        }
        self.manager.done();
    }

    fn create(&self, display: &DisplayHandle) -> Option<ExtWorkspaceHandleV1> {
        let client = self.manager.client()?;
        let version = self.manager.version();
        client
            .create_resource::<_, _, App>(display, version, ())
            .inspect_err(|err| debug!(%err, "could not announce a workspace"))
            .ok()
    }
}

impl App {
    /// Bring panels up to date with the strip.
    pub fn update_workspaces(&mut self) {
        let count = self.strip.page_count();
        let active = self.strip.focused_page();
        let workspaces = &mut self.workspaces;
        if (count, active) == (workspaces.count, workspaces.active) {
            return;
        }
        let before = std::mem::replace(&mut workspaces.active, active);
        workspaces.count = count;
        for listener in &mut workspaces.listeners {
            listener.update(&self.display, count, active, Some(before));
        }
    }

    fn go_to_page(&mut self, page: usize) {
        let now = self.now();
        self.strip.focus_page(page, now);
        self.focused_layer = None;
        self.leave_overview();
        self.needs_redraw = true;
    }
}

impl GlobalDispatch<ExtWorkspaceManagerV1, ()> for App {
    fn bind(
        app: &mut Self,
        display: &DisplayHandle,
        client: &Client,
        resource: New<ExtWorkspaceManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(resource, ());
        let group = client.create_resource::<_, _, App>(display, manager.version(), ());
        let group: ExtWorkspaceGroupHandleV1 = match group {
            Ok(group) => group,
            Err(err) => {
                debug!(%err, "could not announce the workspaces");
                return;
            }
        };
        manager.workspace_group(&group);
        group.capabilities(group::GroupCapabilities::empty());
        for output in app.output.iter().flat_map(|o| o.client_outputs(client)) {
            group.output_enter(&output);
        }
        let mut listener = Listener {
            manager,
            group,
            handles: Vec::new(),
            wanted: None,
        };
        let Workspaces { count, active, .. } = app.workspaces;
        listener.update(display, count, active, None);
        app.workspaces.listeners.push(listener);
    }
    fn can_view(client: Client, _data: &()) -> bool {
        may(&client, Feature::Windows)
    }
}

impl Dispatch<ExtWorkspaceManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ExtWorkspaceManagerV1,
        request: manager::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let listeners = &mut app.workspaces.listeners;
        match request {
            manager::Request::Commit => {
                let listener = listeners.iter_mut().find(|l| l.manager == *resource);
                if let Some(page) = listener.and_then(|listener| listener.wanted.take()) {
                    app.go_to_page(page);
                }
            }
            manager::Request::Stop => {
                listeners.retain(|listener| listener.manager != *resource);
                resource.finished();
            }
            _ => {}
        }
    }

    fn destroyed(app: &mut Self, _client: ClientId, resource: &ExtWorkspaceManagerV1, _data: &()) {
        let listeners = &mut app.workspaces.listeners;
        listeners.retain(|listener| listener.manager != *resource);
    }
}

impl Dispatch<ExtWorkspaceGroupHandleV1, ()> for App {
    /// It can only be destroyed. New screenfuls come from opening windows.
    fn request(
        _app: &mut Self,
        _client: &Client,
        _resource: &ExtWorkspaceGroupHandleV1,
        _request: group::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ExtWorkspaceHandleV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ExtWorkspaceHandleV1,
        request: handle::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let handle::Request::Activate = request {
            for listener in &mut app.workspaces.listeners {
                let index = listener.handles.iter().position(|h| h == resource);
                if index.is_some() {
                    listener.wanted = index;
                }
            }
        }
    }
}
