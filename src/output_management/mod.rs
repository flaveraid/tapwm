//! Lets trusted tools query and change monitor mode, position, transform, scale, and enabled
//! state (`wlr-output-management-unstable-v1`, version 3).

mod apply;
mod dispatch;

use std::collections::{HashMap, HashSet};

use smithay::{
    output::Mode,
    reexports::{
        wayland_protocols_wlr::output_management::v1::server::{
            zwlr_output_head_v1::ZwlrOutputHeadV1, zwlr_output_manager_v1::ZwlrOutputManagerV1,
            zwlr_output_mode_v1::ZwlrOutputModeV1,
        },
        wayland_server::{protocol::wl_output, DisplayHandle, Resource},
    },
    utils::{Logical, Point, Raw, Size, Transform},
};

use crate::{
    monitors::{serial_of, Monitor, MonitorId},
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
