//! Validation, execution, and rollback for `wlr-output-management` configurations.

use smithay::{
    output::Mode,
    utils::{Logical, Point, Transform},
};
use tracing::warn;

use super::{is_supported_transform, PendingConfig, PendingHead, MAX_SCALE, MIN_SCALE};
use crate::{
    monitors::{exact, MonitorId},
    state::App,
};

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

impl App {
    pub(super) fn apply_config(
        &mut self,
        pending: &PendingConfig,
        dry_run: bool,
    ) -> Result<(), &'static str> {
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
