//! Lets trusted tools query and change monitor mode, position, transform, scale, and enabled
//! state (`wlr-output-management-unstable-v1`, version 3).

use std::collections::{HashMap, HashSet};

use smithay::{
    output::Mode,
    reexports::{
        wayland_protocols_wlr::output_management::v1::server::{
            zwlr_output_configuration_head_v1::{
                self as config_head, ZwlrOutputConfigurationHeadV1,
            },
            zwlr_output_configuration_v1::{self as config, ZwlrOutputConfigurationV1},
            zwlr_output_head_v1::{self as head, ZwlrOutputHeadV1},
            zwlr_output_manager_v1::{self as manager, ZwlrOutputManagerV1},
            zwlr_output_mode_v1::{self as mode_proto, ZwlrOutputModeV1},
        },
        wayland_server::{
            backend::ClientId, protocol::wl_output, Client, DataInit, Dispatch, DisplayHandle,
            GlobalDispatch, New, Resource, WEnum,
        },
    },
    utils::{Logical, Point, Raw, Size, Transform},
};
use tracing::warn;

use crate::{
    monitors::{exact, serial_of, Monitor, MonitorId},
    sandbox::is_trusted,
    state::App,
};

const VERSION: u32 = 3;
const MIN_SCALE: f64 = 0.5;
const MAX_SCALE: f64 = 8.0;

#[derive(Debug, Clone, PartialEq)]
struct HeadSnapshot {
    id: MonitorId,
    name: String,
    description: String,
    make: Option<String>,
    model: Option<String>,
    serial_number: Option<String>,
    physical_size: Size<i32, Raw>,
    modes: Vec<Mode>,
    preferred: Option<Mode>,
    enabled: bool,
    current_mode: Option<Mode>,
    position: Point<i32, Logical>,
    transform: Transform,
    scale: f64,
}

impl HeadSnapshot {
    fn from_monitor(monitor: &Monitor) -> Option<Self> {
        let output = monitor.output.as_ref()?;
        let props = output.physical_properties();
        let clean = |s: &str| (!s.is_empty() && s != "Unknown").then(|| s.to_string());
        Some(Self {
            id: monitor.id,
            name: output.name(),
            description: output.description(),
            make: clean(&props.make),
            model: clean(&props.model),
            serial_number: serial_of(output),
            physical_size: props.size,
            modes: monitor.modes.clone(),
            preferred: monitor.preferred_mode,
            enabled: monitor.enabled,
            current_mode: output.current_mode(),
            position: output.current_location(),
            transform: monitor.rotation.current(),
            scale: output.current_scale().fractional_scale(),
        })
    }
}

struct SentHead {
    head: ZwlrOutputHeadV1,
    modes: Vec<(Mode, ZwlrOutputModeV1)>,
}

struct Manager {
    id: u64,
    resource: ZwlrOutputManagerV1,
    heads: HashMap<MonitorId, SentHead>,
}

#[derive(Debug, Clone, Default)]
struct HeadChanges {
    mode: Option<Mode>,
    custom_mode: Option<(i32, i32, i32)>,
    mode_set: bool,
    position: Option<Point<i32, Logical>>,
    transform: Option<Transform>,
    scale: Option<f64>,
}

#[derive(Debug, Clone)]
enum PendingHead {
    Enabled(HeadChanges),
    Disabled,
}

struct PendingConfig {
    serial: u32,
    used: bool,
    stale: bool,
    heads: HashMap<MonitorId, PendingHead>,
}

#[derive(Debug, Clone, Copy)]
pub struct HeadData {
    manager_id: u64,
    monitor: MonitorId,
}

#[derive(Debug, Clone, Copy)]
pub struct ModeData {
    monitor: MonitorId,
    mode: Mode,
}

#[derive(Debug, Clone, Copy)]
pub struct ConfigData {
    id: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct ConfigHeadData {
    config_id: u64,
    monitor: MonitorId,
}

pub struct OutputManagement {
    serial: u32,
    next_id: u64,
    last_heads: Vec<HeadSnapshot>,
    managers: Vec<Manager>,
    configs: HashMap<u64, PendingConfig>,
}

impl Default for OutputManagement {
    fn default() -> Self {
        Self {
            serial: 1,
            next_id: 1,
            last_heads: Vec::new(),
            managers: Vec::new(),
            configs: HashMap::new(),
        }
    }
}

impl OutputManagement {
    pub fn create_global(display: &DisplayHandle) {
        display.create_global::<App, ZwlrOutputManagerV1, _>(VERSION, ());
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }
}

impl App {
    /// Push any monitor topology or property changes to bound `wlr-output-manager` clients.
    pub fn sync_output_management(&mut self) {
        let current: Vec<HeadSnapshot> = self
            .monitors
            .iter()
            .filter_map(HeadSnapshot::from_monitor)
            .collect();
        if current == self.output_management.last_heads {
            return;
        }
        let previous = std::mem::replace(&mut self.output_management.last_heads, current);
        self.output_management.serial = self.output_management.serial.wrapping_add(1);
        let serial = self.output_management.serial;
        let current = &self.output_management.last_heads;
        let prev_map: HashMap<MonitorId, &HeadSnapshot> =
            previous.iter().map(|h| (h.id, h)).collect();
        let curr_ids: HashSet<MonitorId> = current.iter().map(|h| h.id).collect();

        let dh = self.display.clone();
        for manager in &mut self.output_management.managers {
            // Send `finished` for removed heads.
            let removed: Vec<MonitorId> = manager
                .heads
                .keys()
                .copied()
                .filter(|id| !curr_ids.contains(id))
                .collect();
            for id in removed {
                if let Some(sent) = manager.heads.remove(&id) {
                    for (_, mode_obj) in sent.modes {
                        mode_obj.finished();
                    }
                    sent.head.finished();
                }
            }

            // Introduce new heads and update changed ones.
            for snap in current {
                match prev_map.get(&snap.id).copied() {
                    Some(old) if manager.heads.contains_key(&snap.id) => {
                        if let Some(sent) = manager.heads.get_mut(&snap.id) {
                            send_head_diff(&dh, &manager.resource, sent, old, snap);
                        }
                    }
                    _ => {
                        let sent = send_new_head(&dh, &manager.resource, manager.id, snap);
                        if let Some(sent) = sent {
                            manager.heads.insert(snap.id, sent);
                        }
                    }
                }
            }

            manager.resource.done(serial);
        }
    }

    fn apply_config(&mut self, pending: &PendingConfig, dry_run: bool) -> Result<(), &'static str> {
        let mut plan = self.validate_config(pending)?;
        if dry_run {
            return Ok(());
        }
        // Apply disables first so CRTCs and bandwidth are freed for enables and mode switches.
        plan.sort_by_key(|step| match step.action {
            Action::Disable => 0,
            Action::Enable(_) => 1,
            Action::Update(_) => 2,
        });
        let rollback = self.snapshot_rollback(&plan);
        if let Err(err) = self.execute_plan(&plan) {
            warn!(err, "rolling back failed output configuration");
            self.restore_rollback(rollback);
            return Err(err);
        }
        self.place_monitors();
        for step in &plan {
            if matches!(step.action, Action::Enable(_) | Action::Update(_)) {
                self.output_resized(step.id);
                self.scale_changed(step.id);
            }
        }
        self.monitors.redraw_all();
        Ok(())
    }

    fn validate_config(&self, pending: &PendingConfig) -> Result<Vec<PlannedHead>, &'static str> {
        let mut enabled_count = 0usize;
        let mut plan = Vec::new();
        let can_hw_configure = self
            .backend
            .as_ref()
            .is_none_or(|backend| backend.can_configure_outputs());

        for snap in &self.output_management.last_heads {
            let Some(req) = pending.heads.get(&snap.id) else {
                return Err("unconfigured head");
            };
            match req {
                PendingHead::Disabled => {
                    if !can_hw_configure {
                        return Err("cannot disable nested output");
                    }
                    if snap.enabled {
                        plan.push(PlannedHead {
                            id: snap.id,
                            action: Action::Disable,
                        });
                    }
                }
                PendingHead::Enabled(changes) => {
                    enabled_count += 1;
                    if changes.custom_mode.is_some() {
                        return Err("custom modes are not supported");
                    }
                    let target_mode = changes.mode.or(snap.current_mode).or(snap.preferred);
                    let Some(target_mode) = target_mode else {
                        return Err("no mode available");
                    };
                    if !snap.modes.contains(&target_mode) {
                        return Err("mode not supported");
                    }
                    let mode_changed = snap.current_mode != Some(target_mode);
                    if mode_changed && !can_hw_configure {
                        return Err("cannot change mode of nested output");
                    }
                    let target_transform = changes.transform.unwrap_or(snap.transform);
                    if !is_supported_transform(target_transform) {
                        return Err("transform not supported");
                    }
                    let transform_changed = target_transform != snap.transform;
                    if transform_changed && !can_hw_configure {
                        return Err("cannot transform nested output");
                    }
                    let target_scale = changes.scale.unwrap_or(snap.scale);
                    if !(MIN_SCALE..=MAX_SCALE).contains(&target_scale) {
                        return Err("scale out of range");
                    }
                    let target = HeadTarget {
                        mode: target_mode,
                        mode_changed,
                        position: changes.position,
                        transform: target_transform,
                        transform_changed,
                        scale: target_scale,
                        scale_changed: (target_scale - snap.scale).abs() > f64::EPSILON,
                    };
                    if !snap.enabled {
                        if !can_hw_configure {
                            return Err("cannot enable nested output");
                        }
                        plan.push(PlannedHead {
                            id: snap.id,
                            action: Action::Enable(target),
                        });
                    } else if target.has_change() {
                        plan.push(PlannedHead {
                            id: snap.id,
                            action: Action::Update(target),
                        });
                    }
                }
            }
        }
        if enabled_count == 0 {
            return Err("cannot disable all outputs");
        }
        Ok(plan)
    }

    fn snapshot_rollback(&self, plan: &[PlannedHead]) -> Vec<RollbackHead> {
        plan.iter()
            .filter_map(|step| {
                let monitor = self.monitors.get(step.id)?;
                let output = monitor.output.as_ref()?;
                Some(RollbackHead {
                    id: step.id,
                    was_enabled: monitor.enabled,
                    mode: output.current_mode(),
                    transform: monitor.rotation.current(),
                    rotation_held: monitor.rotation.is_held(),
                    scale: output.current_scale().fractional_scale(),
                    custom_position: monitor.custom_position,
                    location: output.current_location(),
                })
            })
            .collect()
    }

    fn execute_plan(&mut self, plan: &[PlannedHead]) -> Result<(), &'static str> {
        for step in plan {
            match &step.action {
                Action::Disable => {
                    if let Some(backend) = self.backend.as_mut() {
                        backend
                            .disable_output(step.id)
                            .map_err(|_| "backend failed to disable output")?;
                    }
                    if !self.disable_monitor(step.id) {
                        return Err("cannot disable monitor");
                    }
                }
                Action::Enable(target) => {
                    let Some(output) = self.monitors.output_of(step.id).cloned() else {
                        return Err("monitor missing");
                    };
                    let loc = target.position.unwrap_or_else(|| output.current_location());
                    output.change_current_state(
                        Some(target.mode),
                        Some(target.transform),
                        Some(exact(target.scale)),
                        Some(loc),
                    );
                    if let Some(backend) = self.backend.as_mut() {
                        backend
                            .enable_output(step.id, target.mode, &output)
                            .map_err(|_| "backend failed to enable output")?;
                    }
                    if let Some(monitor) = self.monitors.get_mut(step.id) {
                        monitor.rotation.set_held_transform(target.transform);
                        if target.position.is_some() {
                            monitor.custom_position = target.position;
                        }
                    }
                    self.enable_monitor(step.id);
                }
                Action::Update(target) => {
                    let Some(output) = self.monitors.output_of(step.id).cloned() else {
                        return Err("monitor missing");
                    };
                    if target.mode_changed {
                        if let Some(backend) = self.backend.as_mut() {
                            backend
                                .set_mode(step.id, target.mode, &output)
                                .map_err(|_| "backend failed to switch mode")?;
                        }
                    }
                    let mode = target.mode_changed.then_some(target.mode);
                    let transform = target.transform_changed.then_some(target.transform);
                    let scale = target.scale_changed.then(|| exact(target.scale));
                    output.change_current_state(mode, transform, scale, target.position);
                    if let Some(monitor) = self.monitors.get_mut(step.id) {
                        if target.transform_changed {
                            monitor.rotation.set_held_transform(target.transform);
                        }
                        if target.position.is_some() {
                            monitor.custom_position = target.position;
                        }
                    }
                    if target.transform_changed && step.id == self.monitors.tablet().id {
                        self.touch_cancelled();
                        self.pen_left(self.now());
                    }
                }
            }
        }
        Ok(())
    }

    fn restore_rollback(&mut self, rollback: Vec<RollbackHead>) {
        for saved in rollback {
            let Some(output) = self.monitors.output_of(saved.id).cloned() else {
                continue;
            };
            output.change_current_state(
                saved.mode,
                Some(saved.transform),
                Some(exact(saved.scale)),
                Some(saved.location),
            );
            if let Some(monitor) = self.monitors.get_mut(saved.id) {
                monitor
                    .rotation
                    .restore(saved.transform, saved.rotation_held);
                monitor.custom_position = saved.custom_position;
            }
            if saved.was_enabled {
                if let (Some(backend), Some(mode)) = (self.backend.as_mut(), saved.mode) {
                    let _ = backend.enable_output(saved.id, mode, &output);
                }
                self.enable_monitor(saved.id);
            } else {
                if let Some(backend) = self.backend.as_mut() {
                    let _ = backend.disable_output(saved.id);
                }
                self.disable_monitor(saved.id);
            }
        }
        self.place_monitors();
    }
}

struct PlannedHead {
    id: MonitorId,
    action: Action,
}

enum Action {
    Disable,
    Enable(HeadTarget),
    Update(HeadTarget),
}

struct HeadTarget {
    mode: Mode,
    mode_changed: bool,
    position: Option<Point<i32, Logical>>,
    transform: Transform,
    transform_changed: bool,
    scale: f64,
    scale_changed: bool,
}

impl HeadTarget {
    fn has_change(&self) -> bool {
        self.mode_changed || self.position.is_some() || self.transform_changed || self.scale_changed
    }
}

struct RollbackHead {
    id: MonitorId,
    was_enabled: bool,
    mode: Option<Mode>,
    transform: Transform,
    rotation_held: bool,
    scale: f64,
    custom_position: Option<Point<i32, Logical>>,
    location: Point<i32, Logical>,
}

fn send_new_head(
    dh: &DisplayHandle,
    manager: &ZwlrOutputManagerV1,
    manager_id: u64,
    snap: &HeadSnapshot,
) -> Option<SentHead> {
    let client = manager.client()?;
    let head = client
        .create_resource::<ZwlrOutputHeadV1, HeadData, App>(
            dh,
            manager.version(),
            HeadData {
                manager_id,
                monitor: snap.id,
            },
        )
        .ok()?;
    manager.head(&head);
    head.name(snap.name.clone());
    head.description(snap.description.clone());
    if snap.physical_size.w > 0 && snap.physical_size.h > 0 {
        head.physical_size(snap.physical_size.w, snap.physical_size.h);
    }
    if head.version() >= 2 {
        if let Some(make) = &snap.make {
            head.make(make.clone());
        }
        if let Some(model) = &snap.model {
            head.model(model.clone());
        }
        if let Some(serial) = &snap.serial_number {
            head.serial_number(serial.clone());
        }
    }
    let mut modes = Vec::new();
    for mode in &snap.modes {
        if let Ok(mode_obj) = client.create_resource::<ZwlrOutputModeV1, ModeData, App>(
            dh,
            manager.version(),
            ModeData {
                monitor: snap.id,
                mode: *mode,
            },
        ) {
            head.mode(&mode_obj);
            mode_obj.size(mode.size.w, mode.size.h);
            if mode.refresh > 0 {
                mode_obj.refresh(mode.refresh);
            }
            if snap.preferred == Some(*mode) {
                mode_obj.preferred();
            }
            modes.push((*mode, mode_obj));
        }
    }
    head.enabled(i32::from(snap.enabled));
    if snap.enabled {
        send_active_properties(&head, &modes, snap);
    }
    Some(SentHead { head, modes })
}

fn send_active_properties(
    head: &ZwlrOutputHeadV1,
    modes: &[(Mode, ZwlrOutputModeV1)],
    snap: &HeadSnapshot,
) {
    if let Some(current) = snap.current_mode {
        if let Some((_, mode_obj)) = modes.iter().find(|(mode, _)| *mode == current) {
            head.current_mode(mode_obj);
        }
    }
    head.position(snap.position.x, snap.position.y);
    head.transform(to_wl_transform(snap.transform));
    head.scale(snap.scale);
}

fn send_head_diff(
    dh: &DisplayHandle,
    manager: &ZwlrOutputManagerV1,
    sent: &mut SentHead,
    old: &HeadSnapshot,
    new: &HeadSnapshot,
) {
    // Sync mode list if it changed (e.g. connector EDID updated).
    if old.modes != new.modes || old.preferred != new.preferred {
        let mut kept = Vec::new();
        for (mode, mode_obj) in sent.modes.drain(..) {
            if new.modes.contains(&mode) {
                kept.push((mode, mode_obj));
            } else {
                mode_obj.finished();
            }
        }
        if let Some(client) = manager.client() {
            for mode in &new.modes {
                if !kept.iter().any(|(m, _)| m == mode) {
                    if let Ok(mode_obj) = client.create_resource::<ZwlrOutputModeV1, ModeData, App>(
                        dh,
                        manager.version(),
                        ModeData {
                            monitor: new.id,
                            mode: *mode,
                        },
                    ) {
                        sent.head.mode(&mode_obj);
                        mode_obj.size(mode.size.w, mode.size.h);
                        if mode.refresh > 0 {
                            mode_obj.refresh(mode.refresh);
                        }
                        if new.preferred == Some(*mode) {
                            mode_obj.preferred();
                        }
                        kept.push((*mode, mode_obj));
                    }
                }
            }
        }
        sent.modes = kept;
    }

    if old.enabled != new.enabled {
        sent.head.enabled(i32::from(new.enabled));
        if new.enabled {
            send_active_properties(&sent.head, &sent.modes, new);
        }
        return;
    }
    if !new.enabled {
        return;
    }
    if old.current_mode != new.current_mode {
        if let Some(current) = new.current_mode {
            if let Some((_, mode_obj)) = sent.modes.iter().find(|(m, _)| *m == current) {
                sent.head.current_mode(mode_obj);
            }
        }
    }
    if old.position != new.position {
        sent.head.position(new.position.x, new.position.y);
    }
    if old.transform != new.transform {
        sent.head.transform(to_wl_transform(new.transform));
    }
    if (old.scale - new.scale).abs() > f64::EPSILON {
        sent.head.scale(new.scale);
    }
}

fn to_wl_transform(transform: Transform) -> wl_output::Transform {
    match transform {
        Transform::Normal => wl_output::Transform::Normal,
        Transform::_90 => wl_output::Transform::_90,
        Transform::_180 => wl_output::Transform::_180,
        Transform::_270 => wl_output::Transform::_270,
        Transform::Flipped => wl_output::Transform::Flipped,
        Transform::Flipped90 => wl_output::Transform::Flipped90,
        Transform::Flipped180 => wl_output::Transform::Flipped180,
        Transform::Flipped270 => wl_output::Transform::Flipped270,
    }
}

fn from_wl_transform(transform: wl_output::Transform) -> Transform {
    match transform {
        wl_output::Transform::Normal => Transform::Normal,
        wl_output::Transform::_90 => Transform::_90,
        wl_output::Transform::_180 => Transform::_180,
        wl_output::Transform::_270 => Transform::_270,
        wl_output::Transform::Flipped => Transform::Flipped,
        wl_output::Transform::Flipped90 => Transform::Flipped90,
        wl_output::Transform::Flipped180 => Transform::Flipped180,
        wl_output::Transform::Flipped270 => Transform::Flipped270,
        _ => Transform::Normal,
    }
}

fn is_supported_transform(transform: Transform) -> bool {
    matches!(
        transform,
        Transform::Normal | Transform::_90 | Transform::_180 | Transform::_270
    )
}

impl GlobalDispatch<ZwlrOutputManagerV1, ()> for App {
    fn bind(
        app: &mut Self,
        display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrOutputManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        app.sync_output_management();
        let manager_id = app.output_management.alloc_id();
        let resource = data_init.init(resource, manager_id);
        let mut heads = HashMap::new();
        for snap in &app.output_management.last_heads {
            if let Some(sent) = send_new_head(display, &resource, manager_id, snap) {
                heads.insert(snap.id, sent);
            }
        }
        resource.done(app.output_management.serial);
        app.output_management.managers.push(Manager {
            id: manager_id,
            resource,
            heads,
        });
    }

    fn can_view(client: Client, _data: &()) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ZwlrOutputManagerV1, u64> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ZwlrOutputManagerV1,
        request: manager::Request,
        manager_id: &u64,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            manager::Request::CreateConfiguration { id, serial } => {
                let config_id = app.output_management.alloc_id();
                data_init.init(id, ConfigData { id: config_id });
                let stopped = !app
                    .output_management
                    .managers
                    .iter()
                    .any(|m| m.id == *manager_id);
                app.output_management.configs.insert(
                    config_id,
                    PendingConfig {
                        serial,
                        used: false,
                        stale: stopped,
                        heads: HashMap::new(),
                    },
                );
            }
            manager::Request::Stop => {
                app.output_management
                    .managers
                    .retain(|m| m.id != *manager_id);
                resource.finished();
            }
            _ => {}
        }
    }

    fn destroyed(
        app: &mut Self,
        _client: ClientId,
        _resource: &ZwlrOutputManagerV1,
        manager_id: &u64,
    ) {
        app.output_management
            .managers
            .retain(|m| m.id != *manager_id);
    }
}

impl Dispatch<ZwlrOutputHeadV1, HeadData> for App {
    fn request(
        _app: &mut Self,
        _client: &Client,
        _resource: &ZwlrOutputHeadV1,
        _request: head::Request,
        _data: &HeadData,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        // Only `release` exists.
    }

    fn destroyed(app: &mut Self, _client: ClientId, resource: &ZwlrOutputHeadV1, data: &HeadData) {
        if let Some(manager) = app
            .output_management
            .managers
            .iter_mut()
            .find(|m| m.id == data.manager_id)
        {
            if manager
                .heads
                .get(&data.monitor)
                .is_some_and(|sent| sent.head == *resource)
            {
                manager.heads.remove(&data.monitor);
            }
        }
    }
}

impl Dispatch<ZwlrOutputModeV1, ModeData> for App {
    fn request(
        _app: &mut Self,
        _client: &Client,
        _resource: &ZwlrOutputModeV1,
        _request: mode_proto::Request,
        _data: &ModeData,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        // Only `release` exists.
    }
}

impl Dispatch<ZwlrOutputConfigurationV1, ConfigData> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ZwlrOutputConfigurationV1,
        request: config::Request,
        data: &ConfigData,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            config::Request::EnableHead { id, head } => {
                let Some(head_data) = head.data::<HeadData>().copied() else {
                    data_init.init(
                        id,
                        ConfigHeadData {
                            config_id: data.id,
                            monitor: MonitorId::MAX,
                        },
                    );
                    if let Some(cfg) = app.output_management.configs.get_mut(&data.id) {
                        cfg.stale = true;
                    }
                    return;
                };
                data_init.init(
                    id,
                    ConfigHeadData {
                        config_id: data.id,
                        monitor: head_data.monitor,
                    },
                );
                let Some(cfg) = app.output_management.configs.get_mut(&data.id) else {
                    return;
                };
                if cfg.used {
                    resource.post_error(
                        config::Error::AlreadyUsed,
                        "configuration was already applied or tested",
                    );
                    return;
                }
                if cfg.heads.contains_key(&head_data.monitor) {
                    resource.post_error(
                        config::Error::AlreadyConfiguredHead,
                        "head was already configured",
                    );
                    return;
                }
                cfg.heads.insert(
                    head_data.monitor,
                    PendingHead::Enabled(HeadChanges::default()),
                );
            }
            config::Request::DisableHead { head } => {
                let Some(head_data) = head.data::<HeadData>().copied() else {
                    if let Some(cfg) = app.output_management.configs.get_mut(&data.id) {
                        cfg.stale = true;
                    }
                    return;
                };
                let Some(cfg) = app.output_management.configs.get_mut(&data.id) else {
                    return;
                };
                if cfg.used {
                    resource.post_error(
                        config::Error::AlreadyUsed,
                        "configuration was already applied or tested",
                    );
                    return;
                }
                if cfg.heads.contains_key(&head_data.monitor) {
                    resource.post_error(
                        config::Error::AlreadyConfiguredHead,
                        "head was already configured",
                    );
                    return;
                }
                cfg.heads.insert(head_data.monitor, PendingHead::Disabled);
            }
            config::Request::Apply | config::Request::Test => {
                let dry_run = matches!(request, config::Request::Test);
                app.sync_output_management();
                let current_serial = app.output_management.serial;
                let Some(cfg) = app.output_management.configs.get_mut(&data.id) else {
                    return;
                };
                if cfg.used {
                    resource.post_error(
                        config::Error::AlreadyUsed,
                        "configuration was already applied or tested",
                    );
                    return;
                }
                cfg.used = true;
                let pending = PendingConfig {
                    serial: cfg.serial,
                    used: true,
                    stale: cfg.stale,
                    heads: cfg.heads.clone(),
                };
                if pending.stale || pending.serial != current_serial {
                    resource.cancelled();
                    return;
                }
                let missing = app
                    .output_management
                    .last_heads
                    .iter()
                    .any(|h| !pending.heads.contains_key(&h.id));
                if missing {
                    resource.post_error(
                        config::Error::UnconfiguredHead,
                        "every connected head must be configured",
                    );
                    return;
                }
                match app.apply_config(&pending, dry_run) {
                    Ok(()) => {
                        if !dry_run {
                            app.sync_output_management();
                        }
                        resource.succeeded();
                    }
                    Err(err) => {
                        warn!(err, dry_run, "rejected output configuration");
                        resource.failed();
                    }
                }
            }
            config::Request::Destroy => {}
            _ => {}
        }
    }

    fn destroyed(
        app: &mut Self,
        _client: ClientId,
        _resource: &ZwlrOutputConfigurationV1,
        data: &ConfigData,
    ) {
        app.output_management.configs.remove(&data.id);
    }
}

impl Dispatch<ZwlrOutputConfigurationHeadV1, ConfigHeadData> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ZwlrOutputConfigurationHeadV1,
        request: config_head::Request,
        data: &ConfigHeadData,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let Some(cfg) = app.output_management.configs.get_mut(&data.config_id) else {
            return;
        };
        if cfg.used {
            return;
        }
        let Some(PendingHead::Enabled(changes)) = cfg.heads.get_mut(&data.monitor) else {
            return;
        };
        match request {
            config_head::Request::SetMode { mode } => {
                if changes.mode_set {
                    resource.post_error(config_head::Error::AlreadySet, "mode already set");
                    return;
                }
                let Some(mode_data) = mode.data::<ModeData>().copied() else {
                    resource.post_error(
                        config_head::Error::InvalidMode,
                        "mode does not belong to this head",
                    );
                    return;
                };
                if mode_data.monitor != data.monitor {
                    resource.post_error(
                        config_head::Error::InvalidMode,
                        "mode does not belong to this head",
                    );
                    return;
                }
                changes.mode_set = true;
                changes.mode = Some(mode_data.mode);
            }
            config_head::Request::SetCustomMode {
                width,
                height,
                refresh,
            } => {
                if changes.mode_set {
                    resource.post_error(config_head::Error::AlreadySet, "mode already set");
                    return;
                }
                if width <= 0 || height <= 0 || refresh < 0 {
                    resource.post_error(
                        config_head::Error::InvalidCustomMode,
                        "custom mode dimensions or refresh rate are invalid",
                    );
                    return;
                }
                changes.mode_set = true;
                changes.custom_mode = Some((width, height, refresh));
            }
            config_head::Request::SetPosition { x, y } => {
                if changes.position.is_some() {
                    resource.post_error(config_head::Error::AlreadySet, "position already set");
                    return;
                }
                changes.position = Some((x, y).into());
            }
            config_head::Request::SetTransform { transform } => {
                if changes.transform.is_some() {
                    resource.post_error(config_head::Error::AlreadySet, "transform already set");
                    return;
                }
                match transform {
                    WEnum::Value(value) => changes.transform = Some(from_wl_transform(value)),
                    WEnum::Unknown(_) => {
                        resource.post_error(
                            config_head::Error::InvalidTransform,
                            "unknown transform value",
                        );
                    }
                }
            }
            config_head::Request::SetScale { scale } => {
                if changes.scale.is_some() {
                    resource.post_error(config_head::Error::AlreadySet, "scale already set");
                    return;
                }
                if !scale.is_finite() || scale <= 0.0 {
                    resource.post_error(config_head::Error::InvalidScale, "scale must be positive");
                    return;
                }
                changes.scale = Some(scale);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transform_round_trips_and_rejects_mirrored() {
        for transform in [
            Transform::Normal,
            Transform::_90,
            Transform::_180,
            Transform::_270,
        ] {
            assert!(is_supported_transform(transform));
            assert_eq!(from_wl_transform(to_wl_transform(transform)), transform);
        }
        assert!(!is_supported_transform(Transform::Flipped));
        assert!(!is_supported_transform(Transform::Flipped90));
        assert!(!is_supported_transform(Transform::Flipped180));
        assert!(!is_supported_transform(Transform::Flipped270));
    }
}
