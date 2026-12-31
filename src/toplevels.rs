//! Tells panels which windows are open and lets them switch to or close one
//! (the wlr-foreign-toplevel-management and ext-foreign-toplevel-list protocols).

use smithay::delegate_foreign_toplevel_list;
use smithay::{
    desktop::Window,
    output::Output,
    reexports::{
        wayland_protocols_wlr::foreign_toplevel::v1::server::{
            zwlr_foreign_toplevel_handle_v1::{self as handle, ZwlrForeignToplevelHandleV1},
            zwlr_foreign_toplevel_manager_v1::{self as manager, ZwlrForeignToplevelManagerV1},
        },
        wayland_server::{
            backend::ClientId, protocol::wl_output::WlOutput, Client, DataInit, Dispatch,
            DisplayHandle, GlobalDispatch, New, Resource,
        },
    },
    wayland::{
        compositor::with_states,
        foreign_toplevel_list::{
            ForeignToplevelHandle, ForeignToplevelListHandler, ForeignToplevelListState,
        },
        shell::xdg::XdgToplevelSurfaceData,
    },
};
use tracing::debug;

use crate::{monitors::MonitorId, sandbox::is_trusted, state::App};

const VERSION: u32 = 3;

/// What a panel is told about a window.
#[derive(Debug, Clone, Default, PartialEq)]
struct Details {
    title: String,
    app_id: String,
    active: bool,
    monitor: Option<MonitorId>,
}

#[derive(Debug)]
struct Entry {
    window: Window,
    details: Details,
    handles: Vec<ZwlrForeignToplevelHandleV1>,
    /// The same window in the newer list, which cannot do anything with it.
    listed: ForeignToplevelHandle,
}

/// Windows as last announced, and who is listening.
#[derive(Debug)]
pub struct Toplevels {
    list: ForeignToplevelListState,
    managers: Vec<ZwlrForeignToplevelManagerV1>,
    entries: Vec<Entry>,
}

impl Toplevels {
    pub fn new(display: &DisplayHandle) -> Self {
        display.create_global::<App, ZwlrForeignToplevelManagerV1, _>(VERSION, ());
        Self {
            list: ForeignToplevelListState::new_with_filter::<App>(display, is_trusted),
            managers: Vec::new(),
            entries: Vec::new(),
        }
    }

    /// The window that an entry in the newer list stands for.
    pub fn window(&self, listed: &ForeignToplevelHandle) -> Option<Window> {
        let id = listed.identifier();
        let mut entries = self.entries.iter();
        let entry = entries.find(|entry| entry.listed.identifier() == id)?;
        Some(entry.window.clone())
    }

    /// A program has just found out about a monitor.
    pub fn output_bound(&self, output: &WlOutput, monitor: MonitorId) {
        let entries = self.entries.iter();
        let there = entries.filter(|entry| entry.details.monitor == Some(monitor));
        for handle in there.flat_map(|entry| &entry.handles) {
            if handle.id().same_client_as(&output.id()) {
                handle.output_enter(output);
                handle.done();
            }
        }
    }
}

impl Entry {
    fn announce(
        &mut self,
        display: &DisplayHandle,
        manager: &ZwlrForeignToplevelManagerV1,
        output: Option<&Output>,
    ) {
        let Some(client) = manager.client() else {
            return;
        };
        let handle = match client.create_resource::<ZwlrForeignToplevelHandleV1, _, App>(
            display,
            manager.version(),
            (),
        ) {
            Ok(handle) => handle,
            Err(err) => {
                debug!(%err, "could not announce a window");
                return;
            }
        };
        manager.toplevel(&handle);
        for output in output.iter().flat_map(|o| o.client_outputs(&client)) {
            handle.output_enter(&output);
        }
        send(&handle, None, &self.details);
        self.handles.push(handle);
    }
}

/// The window moved to another monitor.
fn change_output(handle: &ZwlrForeignToplevelHandleV1, old: Option<&Output>, new: Option<&Output>) {
    let Some(client) = handle.client() else {
        return;
    };
    for output in old.iter().flat_map(|o| o.client_outputs(&client)) {
        handle.output_leave(&output);
    }
    for output in new.iter().flat_map(|o| o.client_outputs(&client)) {
        handle.output_enter(&output);
    }
}

/// Send what changed since `old`, or everything.
fn send(handle: &ZwlrForeignToplevelHandleV1, old: Option<&Details>, new: &Details) {
    if old.map(|old| &old.title) != Some(&new.title) {
        handle.title(new.title.clone());
    }
    if old.map(|old| &old.app_id) != Some(&new.app_id) {
        handle.app_id(new.app_id.clone());
    }
    if old.map(|old| old.active) != Some(new.active) {
        let activated = handle::State::Activated as u32;
        handle.state(if new.active {
            activated.to_ne_bytes().to_vec()
        } else {
            Vec::new()
        });
    }
    handle.done();
}

fn details(window: &Window, active: bool, monitor: Option<MonitorId>) -> Details {
    let mut details = Details {
        active,
        monitor,
        ..Details::default()
    };
    if let Some(toplevel) = window.toplevel() {
        with_states(toplevel.wl_surface(), |states| {
            let data = states.data_map.get::<XdgToplevelSurfaceData>();
            if let Some(data) = data.and_then(|data| data.lock().ok()) {
                details.title = data.title.clone().unwrap_or_default();
                details.app_id = data.app_id.clone().unwrap_or_default();
            }
        });
    }
    details
}

impl App {
    /// Bring panels up to date with the open windows. This keeps count
    /// even when none are listening, so that a new one gets the full list at once.
    pub fn update_toplevels(&mut self) {
        let windows: Vec<_> = self.monitors.windows().cloned().collect();
        let focused = self.monitors.in_use().focused_window().cloned();
        self.toplevels.entries.retain(|entry| {
            let open = windows.contains(&entry.window);
            if !open {
                entry.handles.iter().for_each(|handle| handle.closed());
                self.toplevels.list.remove_toplevel(&entry.listed);
            }
            open
        });
        for window in &windows {
            let monitor = self.monitors.holding(window).map(|monitor| monitor.id);
            let details = details(window, focused.as_ref() == Some(window), monitor);
            let known = self.toplevels.entries.iter().find(|e| e.window == *window);
            let before = known.map(|entry| entry.details.monitor);
            let output = |id: Option<MonitorId>| self.monitors.output_of(id?).cloned();
            let outputs =
                (before != Some(monitor)).then(|| (before.and_then(output), output(monitor)));
            let entries = &mut self.toplevels.entries;
            if let Some(entry) = entries.iter_mut().find(|entry| entry.window == *window) {
                if entry.details != details {
                    for handle in &entry.handles {
                        if let Some((old, new)) = &outputs {
                            change_output(handle, old.as_ref(), new.as_ref());
                        }
                        send(handle, Some(&entry.details), &details);
                    }
                    if entry.details.title != details.title {
                        entry.listed.send_title(&details.title);
                    }
                    if entry.details.app_id != details.app_id {
                        entry.listed.send_app_id(&details.app_id);
                    }
                    entry.listed.send_done();
                    entry.details = details;
                }
                continue;
            }
            let list = &mut self.toplevels.list;
            let listed = list.new_toplevel::<App>(&details.title, &details.app_id);
            let mut entry = Entry {
                window: window.clone(),
                details,
                handles: Vec::new(),
                listed,
            };
            for manager in &self.toplevels.managers {
                let output = outputs.as_ref().and_then(|(_, new)| new.as_ref());
                entry.announce(&self.display, manager, output);
            }
            entries.push(entry);
        }
    }
}

impl ForeignToplevelListHandler for App {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.toplevels.list
    }
}

delegate_foreign_toplevel_list!(App);

impl GlobalDispatch<ZwlrForeignToplevelManagerV1, ()> for App {
    fn bind(
        app: &mut Self,
        display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrForeignToplevelManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(resource, ());
        let monitors = app.toplevels.entries.iter().map(|e| e.details.monitor);
        let outputs: Vec<_> = monitors
            .map(|id| app.monitors.output_of(id?).cloned())
            .collect();
        for (entry, output) in app.toplevels.entries.iter_mut().zip(outputs) {
            entry.announce(display, &manager, output.as_ref());
        }
        app.toplevels.managers.push(manager);
    }
    fn can_view(client: Client, _data: &()) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ZwlrForeignToplevelManagerV1,
        request: manager::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let manager::Request::Stop = request {
            app.toplevels.managers.retain(|m| m != resource);
            resource.finished();
        }
    }

    fn destroyed(
        app: &mut Self,
        _client: ClientId,
        resource: &ZwlrForeignToplevelManagerV1,
        _data: &(),
    ) {
        app.toplevels.managers.retain(|m| m != resource);
    }
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ZwlrForeignToplevelHandleV1,
        request: handle::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let entry = app
            .toplevels
            .entries
            .iter()
            .find(|entry| entry.handles.contains(resource));
        // The window may have closed in the meantime.
        let Some(window) = entry.map(|entry| entry.window.clone()) else {
            return;
        };
        match request {
            handle::Request::Activate { .. } => {
                app.go_to(&window);
            }
            handle::Request::Close => app.close_window(&window),
            // Windows have their place, and cannot be minimized.
            _ => {}
        }
    }

    fn destroyed(
        app: &mut Self,
        _client: ClientId,
        resource: &ZwlrForeignToplevelHandleV1,
        _data: &(),
    ) {
        for entry in &mut app.toplevels.entries {
            entry.handles.retain(|handle| handle != resource);
        }
    }
}
