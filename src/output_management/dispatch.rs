//! Wayland `GlobalDispatch` and `Dispatch` handlers for `wlr-output-management-unstable-v1`.

use std::collections::HashMap;

use smithay::reexports::{
    wayland_protocols_wlr::output_management::v1::server::{
        zwlr_output_configuration_head_v1::{self as config_head, ZwlrOutputConfigurationHeadV1},
        zwlr_output_configuration_v1::{self as config, ZwlrOutputConfigurationV1},
        zwlr_output_head_v1::{self as head, ZwlrOutputHeadV1},
        zwlr_output_manager_v1::{self as manager, ZwlrOutputManagerV1},
        zwlr_output_mode_v1::{self as mode_proto, ZwlrOutputModeV1},
    },
    wayland_server::{
        backend::ClientId, Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New,
        Resource, WEnum,
    },
};
use tracing::warn;

use super::{
    from_wl_transform, send_new_head, ConfigData, ConfigHeadData, HeadChanges, HeadData, Manager,
    ModeData, PendingConfig, PendingHead,
};
use crate::{monitors::MonitorId, sandbox::is_trusted, state::App};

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
