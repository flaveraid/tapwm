//! Standard Wayland fallback backend for `tap-shell` when `tapwm-bar-v1` is absent.
//!
//! Uses `zwlr_foreign_toplevel_manager_v1` for listing, activating, and closing windows.
//! If that protocol is unavailable, falls back to `ext_workspace_manager_v1` for listing
//! and switching workspaces. Optional `zxdg_output_manager_v1` supplies logical monitor
//! sizes (falling back to `wl_output` mode, transform, and scale).

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use wayland_client::{
    backend::ObjectId,
    delegate_noop, event_created_child,
    globals::GlobalList,
    protocol::{
        wl_output::{self, WlOutput},
        wl_seat::WlSeat,
        wl_surface::WlSurface,
    },
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::{
    ext::workspace::v1::client::{
        ext_workspace_group_handle_v1::{self, ExtWorkspaceGroupHandleV1},
        ext_workspace_handle_v1::{self, ExtWorkspaceHandleV1},
        ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1},
    },
    xdg::xdg_output::zv1::client::{
        zxdg_output_manager_v1::ZxdgOutputManagerV1,
        zxdg_output_v1::{self, ZxdgOutputV1},
    },
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};

use super::State;
use crate::{
    backend::{BarBackend, Capabilities},
    map::{Strip, Window, RESERVED},
};

const CAPABILITIES: Capabilities = Capabilities {
    strip_physics: false,
    live_previews: false,
    pair_pins: false,
    shortcuts: false,
    panel_pull: false,
    show_keys: false,
    wallpaper_handoff: false,
    lazy_x11: false,
    rotation_lock: false,
    session_actions: false,
    compositor_edge_gestures: false,
};

#[derive(Default)]
struct SharedHandles {
    toplevels: HashMap<u32, ZwlrForeignToplevelHandleV1>,
    workspaces: HashMap<u32, ExtWorkspaceHandleV1>,
    workspace_manager: Option<ExtWorkspaceManagerV1>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct OutputGeometry {
    mode: Option<(i32, i32)>,
    transform: Option<wl_output::Transform>,
    scale: u32,
    logical_size: Option<(i32, i32)>,
}

impl OutputGeometry {
    fn logical_size(&self) -> Option<(f64, f64)> {
        if let Some((w, h)) = self.logical_size {
            return Some((f64::from(w.max(1)), f64::from(h.max(1))));
        }
        let (mut w, mut h) = self.mode?;
        if matches!(
            self.transform,
            Some(
                wl_output::Transform::_90
                    | wl_output::Transform::_270
                    | wl_output::Transform::Flipped90
                    | wl_output::Transform::Flipped270
            )
        ) {
            std::mem::swap(&mut w, &mut h);
        }
        let scale = f64::from(self.scale.max(1));
        Some((f64::from(w.max(1)) / scale, f64::from(h.max(1)) / scale))
    }
}

struct OutputInfo {
    xdg_output: Option<ZxdgOutputV1>,
    geometry: OutputGeometry,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ToplevelData {
    title: String,
    app_id: String,
    activated: bool,
    outputs: Vec<WlOutput>,
}

struct ToplevelEntry {
    id: u32,
    handle: ZwlrForeignToplevelHandleV1,
    pending: ToplevelData,
    current: ToplevelData,
    ready: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct WorkspaceData {
    name: String,
    activated: bool,
    urgent: bool,
    hidden: bool,
    coordinates: Vec<u32>,
}

struct WorkspaceEntry {
    id: u32,
    handle: ExtWorkspaceHandleV1,
    pending: WorkspaceData,
    current: WorkspaceData,
    ready: bool,
}

struct WorkspaceGroup {
    handle: ExtWorkspaceGroupHandleV1,
    outputs: Vec<WlOutput>,
    workspaces: Vec<ObjectId>,
}

pub(super) struct StandardBackend {
    toplevel_manager: Option<ZwlrForeignToplevelManagerV1>,
    workspace_manager: Option<ExtWorkspaceManagerV1>,
    output_manager: Option<ZxdgOutputManagerV1>,
    seat: WlSeat,
    handles: Rc<RefCell<SharedHandles>>,
    outputs: HashMap<u32, OutputInfo>,
    toplevels: Vec<ToplevelEntry>,
    workspaces: Vec<WorkspaceEntry>,
    workspace_groups: Vec<WorkspaceGroup>,
    next_id: u32,
}

impl StandardBackend {
    pub(super) fn bind(list: &GlobalList, seat: WlSeat, qh: &QueueHandle<State>) -> Self {
        let toplevel_manager: Option<ZwlrForeignToplevelManagerV1> = list.bind(qh, 1..=3, ()).ok();
        let workspace_manager: Option<ExtWorkspaceManagerV1> = if toplevel_manager.is_none() {
            list.bind(qh, 1..=1, ()).ok()
        } else {
            None
        };
        let output_manager: Option<ZxdgOutputManagerV1> = list.bind(qh, 1..=3, ()).ok();
        let handles = Rc::new(RefCell::new(SharedHandles {
            workspace_manager: workspace_manager.clone(),
            ..SharedHandles::default()
        }));
        Self {
            toplevel_manager,
            workspace_manager,
            output_manager,
            seat,
            handles,
            outputs: HashMap::new(),
            toplevels: Vec::new(),
            workspaces: Vec::new(),
            workspace_groups: Vec::new(),
            next_id: 1,
        }
    }

    pub(super) fn create_bar(&self, _surface: &WlSurface) -> Box<dyn BarBackend> {
        Box::new(StandardBar {
            handles: Rc::clone(&self.handles),
            seat: self.seat.clone(),
        })
    }

    pub(super) fn capabilities(&self) -> Capabilities {
        CAPABILITIES
    }

    pub(super) fn add_output(&mut self, id: u32, output: &WlOutput, qh: &QueueHandle<State>) {
        let xdg_output = self
            .output_manager
            .as_ref()
            .map(|manager| manager.get_xdg_output(output, qh, id));
        self.outputs.insert(
            id,
            OutputInfo {
                xdg_output,
                geometry: OutputGeometry {
                    scale: 1,
                    ..OutputGeometry::default()
                },
            },
        );
    }

    pub(super) fn remove_output(&mut self, id: u32) {
        if let Some(info) = self.outputs.remove(&id) {
            if let Some(xdg_output) = info.xdg_output {
                xdg_output.destroy();
            }
        }
    }

    pub(super) fn set_scale(&mut self, id: u32, scale: u32) {
        if let Some(info) = self.outputs.get_mut(&id) {
            info.geometry.scale = scale.max(1);
        }
    }

    pub(super) fn set_mode(&mut self, id: u32, width: i32, height: i32) {
        if let Some(info) = self.outputs.get_mut(&id) {
            info.geometry.mode = Some((width, height));
        }
    }

    pub(super) fn set_transform(&mut self, id: u32, transform: wl_output::Transform) {
        if let Some(info) = self.outputs.get_mut(&id) {
            info.geometry.transform = Some(transform);
        }
    }

    pub(super) fn set_logical_size(&mut self, id: u32, width: i32, height: i32) {
        if let Some(info) = self.outputs.get_mut(&id) {
            info.geometry.logical_size = Some((width, height));
        }
    }

    pub(super) fn is_urgent(&self, id: u32) -> bool {
        self.toplevel_manager.is_none()
            && self
                .workspaces
                .iter()
                .any(|entry| entry.id == id && entry.ready && entry.current.urgent)
    }

    pub(super) fn build_strip(
        &self,
        view_id: u32,
        output: &WlOutput,
        fallback_width: f64,
        keyboard: bool,
    ) -> Strip {
        let size = self
            .outputs
            .get(&view_id)
            .and_then(|info| info.geometry.logical_size());
        let (page_width, height) = match size {
            Some((w, h)) => (w, (h - RESERVED).max(0.0)),
            None => (fallback_width, 0.0),
        };
        let (windows, active, focus) = if self.toplevel_manager.is_some() {
            let items: Vec<ItemSnapshot> = self
                .toplevels
                .iter()
                .filter(|entry| {
                    entry.ready
                        && (entry.current.outputs.is_empty()
                            || entry.current.outputs.contains(output))
                })
                .map(|entry| ItemSnapshot {
                    id: entry.id,
                    app_id: entry.current.app_id.clone(),
                    title: entry.current.title.clone(),
                    activated: entry.current.activated,
                    urgent: false,
                    coordinates: Vec::new(),
                })
                .collect();
            strip_items(items, false)
        } else if self.workspace_manager.is_some() {
            let matching_groups: Vec<&WorkspaceGroup> = self
                .workspace_groups
                .iter()
                .filter(|group| group.outputs.is_empty() || group.outputs.contains(output))
                .collect();
            let claimed = |ws_id: &ObjectId| {
                self.workspace_groups
                    .iter()
                    .any(|group| group.workspaces.contains(ws_id))
            };
            let in_view = |ws_id: &ObjectId| {
                matching_groups
                    .iter()
                    .any(|group| group.workspaces.contains(ws_id))
                    || !claimed(ws_id)
            };
            let items: Vec<ItemSnapshot> = self
                .workspaces
                .iter()
                .filter(|entry| entry.ready && !entry.current.hidden && in_view(&entry.handle.id()))
                .map(|entry| ItemSnapshot {
                    id: entry.id,
                    app_id: String::new(),
                    title: entry.current.name.clone(),
                    activated: entry.current.activated,
                    urgent: entry.current.urgent,
                    coordinates: entry.current.coordinates.clone(),
                })
                .collect();
            strip_items(items, true)
        } else {
            (Vec::new(), 0, 0)
        };
        Strip {
            pages: windows.len(),
            windows,
            focus,
            active,
            page_width,
            height,
            below: RESERVED,
            keyboard,
            rotation_locked: false,
            show_keys: None,
            position: focus as f64,
        }
    }

    fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    fn add_toplevel(&mut self, handle: ZwlrForeignToplevelHandleV1) {
        let id = self.alloc_id();
        self.handles
            .borrow_mut()
            .toplevels
            .insert(id, handle.clone());
        self.toplevels.push(ToplevelEntry {
            id,
            handle,
            pending: ToplevelData::default(),
            current: ToplevelData::default(),
            ready: false,
        });
    }

    fn remove_toplevel(&mut self, proxy: &ZwlrForeignToplevelHandleV1) {
        let target = proxy.id();
        if let Some(pos) = self.toplevels.iter().position(|e| e.handle.id() == target) {
            let entry = self.toplevels.remove(pos);
            self.handles.borrow_mut().toplevels.remove(&entry.id);
            entry.handle.destroy();
        }
    }

    fn add_workspace(&mut self, handle: ExtWorkspaceHandleV1) {
        let id = self.alloc_id();
        self.handles
            .borrow_mut()
            .workspaces
            .insert(id, handle.clone());
        self.workspaces.push(WorkspaceEntry {
            id,
            handle,
            pending: WorkspaceData::default(),
            current: WorkspaceData::default(),
            ready: false,
        });
    }

    fn remove_workspace(&mut self, proxy: &ExtWorkspaceHandleV1) {
        let target = proxy.id();
        for group in &mut self.workspace_groups {
            group.workspaces.retain(|id| *id != target);
        }
        if let Some(pos) = self.workspaces.iter().position(|e| e.handle.id() == target) {
            let entry = self.workspaces.remove(pos);
            self.handles.borrow_mut().workspaces.remove(&entry.id);
            entry.handle.destroy();
        }
    }

    fn remove_workspace_group(&mut self, proxy: &ExtWorkspaceGroupHandleV1) {
        let target = proxy.id();
        if let Some(pos) = self
            .workspace_groups
            .iter()
            .position(|g| g.handle.id() == target)
        {
            let group = self.workspace_groups.remove(pos);
            group.handle.destroy();
        }
    }

    fn finish_toplevels(&mut self) {
        self.toplevel_manager = None;
        for entry in self.toplevels.drain(..) {
            entry.handle.destroy();
        }
        self.handles.borrow_mut().toplevels.clear();
    }

    fn finish_workspaces(&mut self) {
        self.workspace_manager = None;
        for entry in self.workspaces.drain(..) {
            entry.handle.destroy();
        }
        for group in self.workspace_groups.drain(..) {
            group.handle.destroy();
        }
        let mut handles = self.handles.borrow_mut();
        handles.workspaces.clear();
        handles.workspace_manager = None;
    }
}

struct StandardBar {
    handles: Rc<RefCell<SharedHandles>>,
    seat: WlSeat,
}

impl BarBackend for StandardBar {
    fn capabilities(&self) -> Capabilities {
        CAPABILITIES
    }

    fn go_to_window(&self, window: u32) {
        let handles = self.handles.borrow();
        if let Some(toplevel) = handles.toplevels.get(&window) {
            toplevel.activate(&self.seat);
        } else if let Some(workspace) = handles.workspaces.get(&window) {
            workspace.activate();
            if let Some(manager) = &handles.workspace_manager {
                manager.commit();
            }
        }
    }

    fn close_window(&self, window: u32) {
        if let Some(toplevel) = self.handles.borrow().toplevels.get(&window) {
            toplevel.close();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ItemSnapshot {
    id: u32,
    app_id: String,
    title: String,
    activated: bool,
    urgent: bool,
    coordinates: Vec<u32>,
}

fn strip_items(mut items: Vec<ItemSnapshot>, sort_by_coords: bool) -> (Vec<Window>, u32, usize) {
    if sort_by_coords {
        items.sort_by(
            |a, b| match (a.coordinates.is_empty(), b.coordinates.is_empty()) {
                (false, false) => a.coordinates.cmp(&b.coordinates),
                (false, true) => std::cmp::Ordering::Less,
                (true, false) => std::cmp::Ordering::Greater,
                (true, true) => std::cmp::Ordering::Equal,
            },
        );
    }
    let mut focus = 0;
    let mut active = 0;
    let windows = items
        .into_iter()
        .enumerate()
        .map(|(page, item)| {
            if active == 0 && item.activated {
                active = item.id;
                focus = page;
            }
            Window {
                id: item.id,
                page,
                width: 1,
                height: 1,
                process: None,
                app_id: item.app_id,
                title: item.title,
                attention: item.urgent,
                ..Window::default()
            }
        })
        .collect();
    (windows, active, focus)
}

fn parse_u32_array(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn toplevel_is_activated(state_bytes: &[u8]) -> bool {
    let activated = zwlr_foreign_toplevel_handle_v1::State::Activated as u32;
    parse_u32_array(state_bytes).contains(&activated)
}

impl State {
    fn standard_mut(&mut self) -> Option<&mut StandardBackend> {
        match &mut self.bar_backend {
            super::Backend::Standard(standard) => Some(standard),
            super::Backend::Tapwm(_) => None,
        }
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } => {
                if let Some(standard) = state.standard_mut() {
                    standard.add_toplevel(toplevel);
                }
            }
            zwlr_foreign_toplevel_manager_v1::Event::Finished => {
                if let Some(standard) = state.standard_mut() {
                    standard.finish_toplevels();
                }
                state.sync_views();
            }
            _ => {}
        }
    }

    event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let target = proxy.id();
        let mut sync = false;
        if let Some(standard) = state.standard_mut() {
            match event {
                zwlr_foreign_toplevel_handle_v1::Event::Title { title } => {
                    if let Some(entry) = standard
                        .toplevels
                        .iter_mut()
                        .find(|e| e.handle.id() == target)
                    {
                        entry.pending.title = title;
                    }
                }
                zwlr_foreign_toplevel_handle_v1::Event::AppId { app_id } => {
                    if let Some(entry) = standard
                        .toplevels
                        .iter_mut()
                        .find(|e| e.handle.id() == target)
                    {
                        entry.pending.app_id = app_id;
                    }
                }
                zwlr_foreign_toplevel_handle_v1::Event::OutputEnter { output } => {
                    if let Some(entry) = standard
                        .toplevels
                        .iter_mut()
                        .find(|e| e.handle.id() == target)
                    {
                        if !entry.pending.outputs.contains(&output) {
                            entry.pending.outputs.push(output);
                        }
                    }
                }
                zwlr_foreign_toplevel_handle_v1::Event::OutputLeave { output } => {
                    if let Some(entry) = standard
                        .toplevels
                        .iter_mut()
                        .find(|e| e.handle.id() == target)
                    {
                        entry.pending.outputs.retain(|known| *known != output);
                    }
                }
                zwlr_foreign_toplevel_handle_v1::Event::State { state: raw } => {
                    if let Some(entry) = standard
                        .toplevels
                        .iter_mut()
                        .find(|e| e.handle.id() == target)
                    {
                        entry.pending.activated = toplevel_is_activated(&raw);
                    }
                }
                zwlr_foreign_toplevel_handle_v1::Event::Done => {
                    if let Some(entry) = standard
                        .toplevels
                        .iter_mut()
                        .find(|e| e.handle.id() == target)
                    {
                        entry.current = entry.pending.clone();
                        entry.ready = true;
                        sync = true;
                    }
                }
                zwlr_foreign_toplevel_handle_v1::Event::Closed => {
                    standard.remove_toplevel(proxy);
                    sync = true;
                }
                _ => {}
            }
        }
        if sync {
            state.sync_views();
        }
    }
}

impl Dispatch<ExtWorkspaceManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtWorkspaceManagerV1,
        event: ext_workspace_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut sync = false;
        if let Some(standard) = state.standard_mut() {
            match event {
                ext_workspace_manager_v1::Event::WorkspaceGroup { workspace_group } => {
                    standard.workspace_groups.push(WorkspaceGroup {
                        handle: workspace_group,
                        outputs: Vec::new(),
                        workspaces: Vec::new(),
                    });
                }
                ext_workspace_manager_v1::Event::Workspace { workspace } => {
                    standard.add_workspace(workspace);
                }
                ext_workspace_manager_v1::Event::Done => {
                    for entry in &mut standard.workspaces {
                        entry.current = entry.pending.clone();
                        entry.ready = true;
                    }
                    sync = true;
                }
                ext_workspace_manager_v1::Event::Finished => {
                    standard.finish_workspaces();
                    sync = true;
                }
                _ => {}
            }
        }
        if sync {
            state.sync_views();
        }
    }

    event_created_child!(State, ExtWorkspaceManagerV1, [
        ext_workspace_manager_v1::EVT_WORKSPACE_GROUP_OPCODE => (ExtWorkspaceGroupHandleV1, ()),
        ext_workspace_manager_v1::EVT_WORKSPACE_OPCODE => (ExtWorkspaceHandleV1, ()),
    ]);
}

impl Dispatch<ExtWorkspaceGroupHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &ExtWorkspaceGroupHandleV1,
        event: ext_workspace_group_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let target = proxy.id();
        if let Some(standard) = state.standard_mut() {
            match event {
                ext_workspace_group_handle_v1::Event::OutputEnter { output } => {
                    if let Some(group) = standard
                        .workspace_groups
                        .iter_mut()
                        .find(|g| g.handle.id() == target)
                    {
                        if !group.outputs.contains(&output) {
                            group.outputs.push(output);
                        }
                    }
                }
                ext_workspace_group_handle_v1::Event::OutputLeave { output } => {
                    if let Some(group) = standard
                        .workspace_groups
                        .iter_mut()
                        .find(|g| g.handle.id() == target)
                    {
                        group.outputs.retain(|known| *known != output);
                    }
                }
                ext_workspace_group_handle_v1::Event::WorkspaceEnter { workspace } => {
                    let ws_id = workspace.id();
                    if let Some(group) = standard
                        .workspace_groups
                        .iter_mut()
                        .find(|g| g.handle.id() == target)
                    {
                        if !group.workspaces.contains(&ws_id) {
                            group.workspaces.push(ws_id);
                        }
                    }
                }
                ext_workspace_group_handle_v1::Event::WorkspaceLeave { workspace } => {
                    let ws_id = workspace.id();
                    if let Some(group) = standard
                        .workspace_groups
                        .iter_mut()
                        .find(|g| g.handle.id() == target)
                    {
                        group.workspaces.retain(|known| *known != ws_id);
                    }
                }
                ext_workspace_group_handle_v1::Event::Removed => {
                    standard.remove_workspace_group(proxy);
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<ExtWorkspaceHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &ExtWorkspaceHandleV1,
        event: ext_workspace_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let target = proxy.id();
        let mut sync = false;
        if let Some(standard) = state.standard_mut() {
            match event {
                ext_workspace_handle_v1::Event::Name { name } => {
                    if let Some(entry) = standard
                        .workspaces
                        .iter_mut()
                        .find(|e| e.handle.id() == target)
                    {
                        entry.pending.name = name;
                    }
                }
                ext_workspace_handle_v1::Event::Coordinates { coordinates } => {
                    if let Some(entry) = standard
                        .workspaces
                        .iter_mut()
                        .find(|e| e.handle.id() == target)
                    {
                        entry.pending.coordinates = parse_u32_array(&coordinates);
                    }
                }
                ext_workspace_handle_v1::Event::State {
                    state: WEnum::Value(flags),
                } => {
                    if let Some(entry) = standard
                        .workspaces
                        .iter_mut()
                        .find(|e| e.handle.id() == target)
                    {
                        entry.pending.activated =
                            flags.contains(ext_workspace_handle_v1::State::Active);
                        entry.pending.urgent =
                            flags.contains(ext_workspace_handle_v1::State::Urgent);
                        entry.pending.hidden =
                            flags.contains(ext_workspace_handle_v1::State::Hidden);
                    }
                }
                ext_workspace_handle_v1::Event::Removed => {
                    standard.remove_workspace(proxy);
                    sync = true;
                }
                _ => {}
            }
        }
        if sync {
            state.sync_views();
        }
    }
}

impl Dispatch<ZxdgOutputV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_output_v1::Event::LogicalSize { width, height } = event {
            if let Some(standard) = state.standard_mut() {
                standard.set_logical_size(*id, width, height);
            }
            state.sync_views();
        }
    }
}

delegate_noop!(State: ZxdgOutputManagerV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_geometry_prefers_logical_size_and_applies_transform() {
        let mut geom = OutputGeometry {
            mode: Some((1920, 1080)),
            transform: Some(wl_output::Transform::_90),
            scale: 2,
            logical_size: None,
        };
        assert_eq!(geom.logical_size(), Some((540.0, 960.0)));

        geom.logical_size = Some((1280, 720));
        assert_eq!(geom.logical_size(), Some((1280.0, 720.0)));

        let zero_scale = OutputGeometry {
            mode: Some((1600, 900)),
            transform: Some(wl_output::Transform::Normal),
            scale: 0,
            logical_size: None,
        };
        assert_eq!(zero_scale.logical_size(), Some((1600.0, 900.0)));
    }

    #[test]
    fn toplevel_state_detects_activated_flag() {
        let activated = zwlr_foreign_toplevel_handle_v1::State::Activated as u32;
        let maximized = zwlr_foreign_toplevel_handle_v1::State::Maximized as u32;
        let mut bytes = maximized.to_ne_bytes().to_vec();
        assert!(!toplevel_is_activated(&bytes));
        bytes.extend_from_slice(&activated.to_ne_bytes());
        assert!(toplevel_is_activated(&bytes));
        assert!(!toplevel_is_activated(&[]));
        // Trailing partial bytes are ignored.
        assert!(!toplevel_is_activated(&[2, 0]));
    }

    #[test]
    fn strip_items_tracks_focus_and_sorts_workspaces_by_coordinates() {
        let items = vec![
            ItemSnapshot {
                id: 10,
                app_id: "foot".into(),
                title: "Shell".into(),
                activated: false,
                urgent: false,
                coordinates: Vec::new(),
            },
            ItemSnapshot {
                id: 20,
                app_id: "firefox".into(),
                title: "Browser".into(),
                activated: true,
                urgent: false,
                coordinates: Vec::new(),
            },
        ];
        let (windows, active, focus) = strip_items(items, false);
        assert_eq!(active, 20);
        assert_eq!(focus, 1);
        assert_eq!(windows.len(), 2);
        assert_eq!((windows[0].id, windows[0].page), (10, 0));
        assert_eq!((windows[1].id, windows[1].page), (20, 1));

        let workspaces = vec![
            ItemSnapshot {
                id: 3,
                app_id: String::new(),
                title: "3".into(),
                activated: false,
                urgent: false,
                coordinates: vec![2],
            },
            ItemSnapshot {
                id: 4,
                app_id: String::new(),
                title: "scratch".into(),
                activated: false,
                urgent: true,
                coordinates: Vec::new(),
            },
            ItemSnapshot {
                id: 1,
                app_id: String::new(),
                title: "1".into(),
                activated: true,
                urgent: false,
                coordinates: vec![0],
            },
        ];
        let (windows, active, focus) = strip_items(workspaces, true);
        assert_eq!(active, 1);
        assert_eq!(focus, 0);
        let ids: Vec<u32> = windows.iter().map(|w| w.id).collect();
        assert_eq!(ids, vec![1, 3, 4]);
        assert!(windows[2].attention);
    }
}
