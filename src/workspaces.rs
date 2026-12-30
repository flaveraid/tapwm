//! Tells panels how many screenfuls there are and which one is showing, and lets them
//! switch (the ext-workspace protocol).
//!
//! tapwm has one strip for each screen and no workspaces. But what an indicator for them shows, a row of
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
    monitors::MonitorId,
    state::App,
};

/// A panel that listens.
#[derive(Debug)]
struct Listener {
    manager: ExtWorkspaceManagerV1,
    groups: Vec<Group>,
    /// What to switch to once it says so.
    wanted: Option<(MonitorId, usize)>,
}

/// What a panel knows about one screen.
#[derive(Debug)]
struct Group {
    monitor: MonitorId,
    group: ExtWorkspaceGroupHandleV1,
    /// Numbered from the left.
    handles: Vec<ExtWorkspaceHandleV1>,
    /// Which one it thinks is showing.
    active: Option<usize>,
}

/// The screenfuls of one screen.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pages {
    monitor: MonitorId,
    count: usize,
    active: usize,
}

/// Screenfuls as last announced, and who is listening.
#[derive(Debug)]
pub struct Workspaces {
    listeners: Vec<Listener>,
    pages: Vec<Pages>,
}

impl Workspaces {
    pub fn new(display: &DisplayHandle) -> Self {
        display.create_global::<App, ExtWorkspaceManagerV1, _>(1, ());
        Self {
            listeners: Vec::new(),
            pages: Vec::new(),
        }
    }

    /// A program has just found out about a monitor.
    pub fn output_bound(&self, output: &WlOutput, monitor: MonitorId) {
        for listener in &self.listeners {
            let mut groups = listener.groups.iter();
            let group = groups.find(|group| group.monitor == monitor);
            let Some(Group { group, .. }) = group else {
                continue;
            };
            if group.id().same_client_as(&output.id()) {
                group.output_enter(output);
                listener.manager.done();
            }
        }
    }
}

impl Listener {
    /// Bring it up to date.
    fn update(&mut self, app: &App, pages: &[Pages]) {
        self.groups.retain(|group| {
            let there = pages.iter().any(|p| p.monitor == group.monitor);
            if !there {
                group.remove();
            }
            there
        });
        for pages in pages {
            let known = self.groups.iter().position(|g| g.monitor == pages.monitor);
            let index = known.or_else(|| {
                self.groups.push(self.new_group(app, pages.monitor)?);
                Some(self.groups.len() - 1)
            });
            if let Some(index) = index {
                self.groups[index].update(&app.display, &self.manager, *pages);
            }
        }
        self.manager.done();
    }

    fn new_group(&self, app: &App, monitor: MonitorId) -> Option<Group> {
        let client = self.manager.client()?;
        let group = client
            .create_resource::<ExtWorkspaceGroupHandleV1, _, App>(
                &app.display,
                self.manager.version(),
                (),
            )
            .inspect_err(|err| debug!(%err, "could not announce the workspaces"))
            .ok()?;
        self.manager.workspace_group(&group);
        group.capabilities(group::GroupCapabilities::empty());
        let output = app.output_of(monitor);
        for output in output.iter().flat_map(|o| o.client_outputs(&client)) {
            group.output_enter(&output);
        }
        Some(Group {
            monitor,
            group,
            handles: Vec::new(),
            active: None,
        })
    }
}

impl Group {
    /// Its monitor is gone.
    fn remove(&self) {
        for handle in &self.handles {
            self.group.workspace_leave(handle);
            handle.removed();
        }
        self.group.removed();
    }

    fn update(&mut self, display: &DisplayHandle, manager: &ExtWorkspaceManagerV1, pages: Pages) {
        let Pages { count, active, .. } = pages;
        let before = self.active.replace(active);
        for handle in self.handles.drain(count.min(self.handles.len())..) {
            self.group.workspace_leave(&handle);
            handle.removed();
        }
        let known = self.handles.len();
        for index in known..count {
            let Some(handle) = create(display, manager) else {
                return;
            };
            manager.workspace(&handle);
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
    }
}

fn create(
    display: &DisplayHandle,
    manager: &ExtWorkspaceManagerV1,
) -> Option<ExtWorkspaceHandleV1> {
    let client = manager.client()?;
    client
        .create_resource::<_, _, App>(display, manager.version(), ())
        .inspect_err(|err| debug!(%err, "could not announce a workspace"))
        .ok()
}

impl App {
    /// Bring panels up to date with the strips.
    pub fn update_workspaces(&mut self) {
        let mut pages = Vec::new();
        self.on_each(|app| {
            pages.push(Pages {
                monitor: app.monitor.id,
                count: app.monitor.strip.page_count(),
                active: app.monitor.strip.focused_page(),
            });
        });
        if pages == self.workspaces.pages {
            return;
        }
        let mut listeners = std::mem::take(&mut self.workspaces.listeners);
        for listener in &mut listeners {
            listener.update(self, &pages);
        }
        self.workspaces.listeners = listeners;
        self.workspaces.pages = pages;
    }

    fn go_to_page(&mut self, page: usize) {
        let now = self.now();
        self.monitor.strip.focus_page(page, now);
        self.focused_layer = None;
        self.leave_overview();
        self.monitor.needs_redraw = true;
        self.use_this_monitor();
    }
}

impl GlobalDispatch<ExtWorkspaceManagerV1, ()> for App {
    fn bind(
        app: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ExtWorkspaceManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        app.update_workspaces();
        let mut listener = Listener {
            manager: data_init.init(resource, ()),
            groups: Vec::new(),
            wanted: None,
        };
        listener.update(app, &app.workspaces.pages);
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
                let wanted = listener.and_then(|listener| listener.wanted.take());
                if let Some((monitor, page)) = wanted {
                    app.on(monitor, |app| app.go_to_page(page));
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
                let place = listener.groups.iter().find_map(|group| {
                    let index = group.handles.iter().position(|h| h == resource)?;
                    Some((group.monitor, index))
                });
                listener.wanted = place.or(listener.wanted);
            }
        }
    }
}
