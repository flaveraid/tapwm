//! Lets programs see the screen's size, change its scale and turn it (the
//! wlr-output-management protocol).

use std::sync::{Arc, Mutex};

use smithay::{
    output::Scale,
    reexports::{
        wayland_protocols_wlr::output_management::v1::server::{
            zwlr_output_configuration_head_v1::{
                self as configuration_head, ZwlrOutputConfigurationHeadV1,
            },
            zwlr_output_configuration_v1::{self as configuration, ZwlrOutputConfigurationV1},
            zwlr_output_head_v1::{self as head, ZwlrOutputHeadV1},
            zwlr_output_manager_v1::{self as manager, ZwlrOutputManagerV1},
            zwlr_output_mode_v1::{self as mode, ZwlrOutputModeV1},
        },
        wayland_server::{
            backend::ClientId, Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New,
            Resource, WEnum,
        },
    },
    utils::{Physical, Size, Transform},
};
use tracing::debug;

use crate::{
    limits::{may, Feature},
    state::App,
};

const VERSION: u32 = 4;
const SCALES: std::ops::RangeInclusive<f64> = 0.5..=8.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Details {
    size: Size<i32, Physical>,
    refresh: i32,
    scale: f64,
    transform: Transform,
}

#[derive(Debug)]
struct Listener {
    manager: ZwlrOutputManagerV1,
    head: ZwlrOutputHeadV1,
    mode: ZwlrOutputModeV1,
}

#[derive(Debug, Default)]
pub struct OutputSettings {
    listeners: Vec<Listener>,
    /// The screen as last announced.
    announced: Option<Details>,
    /// Goes up with every change, so that settings made for an older state can be
    /// refused.
    serial: u32,
}

impl OutputSettings {
    pub fn create_global(display: &DisplayHandle) {
        display.create_global::<App, ZwlrOutputManagerV1, _>(VERSION, ());
    }
}

/// What a program wants to change.
#[derive(Debug, Default)]
struct Wanted {
    scale: Option<f64>,
    transform: Option<Transform>,
    /// It asked for something that tapwm cannot do.
    impossible: bool,
}

#[derive(Debug)]
pub struct Configuration {
    serial: u32,
    wanted: Arc<Mutex<Wanted>>,
}

impl App {
    fn output_details(&self) -> Option<Details> {
        let output = self.output.as_ref()?;
        let mode = output.current_mode()?;
        Some(Details {
            size: mode.size,
            refresh: mode.refresh,
            scale: output.current_scale().fractional_scale(),
            transform: self.rotation.current(),
        })
    }

    /// Run after every batch of events.
    pub fn update_output_settings(&mut self) {
        let details = self.output_details();
        if details == self.output_settings.announced {
            return;
        }
        self.output_settings.announced = details;
        self.output_settings.serial += 1;
        let Some(details) = details else { return };
        for listener in &self.output_settings.listeners {
            send(listener, details);
            listener.manager.done(self.output_settings.serial);
        }
    }

    /// Programs send all settings, also those that they leave as they are.
    fn apply_output_settings(&mut self, scale: Option<f64>, transform: Option<Transform>) {
        let now = self.output_details();
        if let Some(scale) = scale.filter(|scale| now.is_some_and(|now| now.scale != *scale)) {
            self.set_scale(scale);
        }
        if let Some(transform) = transform.filter(|t| *t != self.rotation.current()) {
            self.rotate_and_hold(transform);
        }
    }

    pub fn set_scale(&mut self, scale: f64) {
        let Some(output) = &self.output else { return };
        let scale = if scale.fract() == 0.0 {
            Scale::Integer(scale as i32)
        } else {
            Scale::Fractional(scale)
        };
        output.change_current_state(None, None, Some(scale), None);
        self.output_resized();
        self.scale_changed();
    }

    fn announce_output(&self, manager: &ZwlrOutputManagerV1) -> Option<Listener> {
        let output = self.output.as_ref()?;
        let details = self.output_details()?;
        let client = manager.client()?;
        let version = manager.version();
        let head = client
            .create_resource::<ZwlrOutputHeadV1, _, App>(&self.display, version, ())
            .ok()?;
        manager.head(&head);
        head.name(output.name());
        head.description(output.description());
        let physical = output.physical_properties();
        if physical.size.w > 0 {
            head.physical_size(physical.size.w, physical.size.h);
        }
        if version >= head::EVT_MAKE_SINCE {
            head.make(physical.make);
            head.model(physical.model);
        }
        let mode = client
            .create_resource::<ZwlrOutputModeV1, _, App>(&self.display, version.min(3), ())
            .ok()?;
        head.mode(&mode);
        mode.preferred();
        head.enabled(1);
        head.position(0, 0);
        if version >= head::EVT_ADAPTIVE_SYNC_SINCE {
            head.adaptive_sync(head::AdaptiveSyncState::Disabled);
        }
        let listener = Listener {
            manager: manager.clone(),
            head,
            mode,
        };
        send(&listener, details);
        manager.done(self.output_settings.serial);
        Some(listener)
    }
}

fn send(listener: &Listener, details: Details) {
    listener.mode.size(details.size.w, details.size.h);
    listener.mode.refresh(details.refresh);
    listener.head.current_mode(&listener.mode);
    listener.head.scale(details.scale);
    listener.head.transform(details.transform.into());
}

impl GlobalDispatch<ZwlrOutputManagerV1, ()> for App {
    fn bind(
        app: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrOutputManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(resource, ());
        app.update_output_settings();
        let listener = app.announce_output(&manager);
        app.output_settings.listeners.extend(listener);
    }
    fn can_view(client: Client, _data: &()) -> bool {
        may(&client, Feature::Display)
    }
}

impl Dispatch<ZwlrOutputManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ZwlrOutputManagerV1,
        request: manager::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            manager::Request::CreateConfiguration { id, serial } => {
                data_init.init(
                    id,
                    Configuration {
                        serial,
                        wanted: Arc::default(),
                    },
                );
            }
            manager::Request::Stop => {
                let listeners = &mut app.output_settings.listeners;
                listeners.retain(|listener| listener.manager != *resource);
                resource.finished();
            }
            _ => {}
        }
    }

    fn destroyed(app: &mut Self, _client: ClientId, resource: &ZwlrOutputManagerV1, _data: &()) {
        let listeners = &mut app.output_settings.listeners;
        listeners.retain(|listener| listener.manager != *resource);
    }
}

impl Dispatch<ZwlrOutputHeadV1, ()> for App {
    fn request(
        _app: &mut Self,
        _client: &Client,
        _resource: &ZwlrOutputHeadV1,
        _request: head::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        // It can only be released.
    }
}

impl Dispatch<ZwlrOutputModeV1, ()> for App {
    fn request(
        _app: &mut Self,
        _client: &Client,
        _resource: &ZwlrOutputModeV1,
        _request: mode::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        // It can only be released.
    }
}

impl Dispatch<ZwlrOutputConfigurationV1, Configuration> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ZwlrOutputConfigurationV1,
        request: configuration::Request,
        data: &Configuration,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let Ok(mut wanted) = data.wanted.lock() else {
            return;
        };
        match request {
            configuration::Request::EnableHead { id, .. } => {
                drop(wanted);
                data_init.init(id, data.wanted.clone());
            }
            // Without its only screen, a tablet could not be used to undo that.
            configuration::Request::DisableHead { .. } => wanted.impossible = true,
            configuration::Request::Test | configuration::Request::Apply => {
                let (scale, transform) = (wanted.scale, wanted.transform);
                if data.serial != app.output_settings.serial {
                    resource.cancelled();
                } else if wanted.impossible || scale.is_some_and(|s| !SCALES.contains(&s)) {
                    debug!(?wanted, "refused display settings");
                    resource.failed();
                } else {
                    drop(wanted);
                    if let configuration::Request::Apply = request {
                        app.apply_output_settings(scale, transform);
                    }
                    resource.succeeded();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrOutputConfigurationHeadV1, Arc<Mutex<Wanted>>> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        _resource: &ZwlrOutputConfigurationHeadV1,
        request: configuration_head::Request,
        data: &Arc<Mutex<Wanted>>,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let Ok(mut wanted) = data.lock() else { return };
        match request {
            configuration_head::Request::SetScale { scale } => wanted.scale = Some(scale),
            configuration_head::Request::SetTransform { transform } => {
                let transform = transform.into_result().ok().map(Transform::from);
                // Mirroring is not for tablets.
                wanted.impossible |= !transform.is_some_and(|t| {
                    !t.flipped() && (t == app.rotation.current() || app.can_rotate())
                });
                wanted.transform = transform;
            }
            configuration_head::Request::SetCustomMode {
                width,
                height,
                refresh,
            } => {
                let now = app.output_details();
                wanted.impossible |= !now.is_some_and(|now| {
                    now.size == Size::from((width, height))
                        && (refresh == 0 || refresh == now.refresh)
                });
            }
            configuration_head::Request::SetAdaptiveSync { state } => {
                wanted.impossible |= state != WEnum::Value(head::AdaptiveSyncState::Disabled);
            }
            // There is one mode, and one screen that can only be in one place.
            _ => {}
        }
    }
}
