//! Lets programs see the size of each screen, change its scale and turn it (the
//! wlr-output-management protocol).

use std::sync::{Arc, Mutex};

use smithay::{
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
    utils::{Logical, Physical, Point, Size, Transform},
};
use tracing::debug;

use crate::{
    limits::{may, Feature},
    monitors::{exact, MonitorId},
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
    corner: Point<i32, Logical>,
}

#[derive(Debug)]
struct Listener {
    manager: ZwlrOutputManagerV1,
    heads: Vec<Head>,
}

/// A screen as a program knows it.
#[derive(Debug)]
struct Head {
    monitor: MonitorId,
    head: ZwlrOutputHeadV1,
    mode: ZwlrOutputModeV1,
}

#[derive(Debug, Default)]
pub struct OutputSettings {
    listeners: Vec<Listener>,
    /// The screens as last announced.
    announced: Vec<(MonitorId, Details)>,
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
    screens: Vec<(MonitorId, WantedScreen)>,
    /// It asked for something that tapwm cannot do.
    impossible: bool,
}

#[derive(Debug, Default, Clone, Copy)]
struct WantedScreen {
    scale: Option<f64>,
    transform: Option<Transform>,
}

impl Wanted {
    fn screen(&mut self, monitor: MonitorId) -> &mut WantedScreen {
        let known = self.screens.iter().position(|(id, _)| *id == monitor);
        let index = known.unwrap_or_else(|| {
            self.screens.push((monitor, WantedScreen::default()));
            self.screens.len() - 1
        });
        &mut self.screens[index].1
    }
}

#[derive(Debug)]
pub struct Configuration {
    serial: u32,
    wanted: Arc<Mutex<Wanted>>,
}

impl App {
    fn output_details(&self) -> Option<Details> {
        let output = self.monitor.output.as_ref()?;
        let mode = output.current_mode()?;
        Some(Details {
            size: mode.size,
            refresh: mode.refresh,
            scale: output.current_scale().fractional_scale(),
            transform: self.monitor.rotation.current(),
            corner: output.current_location(),
        })
    }

    /// Run after every batch of events.
    pub fn update_output_settings(&mut self) {
        let mut screens = Vec::new();
        self.on_each(|app| screens.extend(app.output_details().map(|now| (app.monitor.id, now))));
        if screens == self.output_settings.announced {
            return;
        }
        self.output_settings.announced = screens;
        self.output_settings.serial += 1;
        let mut listeners = std::mem::take(&mut self.output_settings.listeners);
        for listener in &mut listeners {
            self.announce_outputs(listener);
        }
        self.output_settings.listeners = listeners;
    }

    /// Bring a program up to date with the screens.
    fn announce_outputs(&self, listener: &mut Listener) {
        let screens = &self.output_settings.announced;
        listener.heads.retain(|head| {
            let there = screens.iter().any(|(id, _)| *id == head.monitor);
            if !there {
                head.mode.finished();
                head.head.finished();
            }
            there
        });
        for (monitor, details) in screens {
            let known = listener.heads.iter().position(|h| h.monitor == *monitor);
            let index = known.or_else(|| {
                let head = self.announce_output(&listener.manager, *monitor)?;
                listener.heads.push(head);
                Some(listener.heads.len() - 1)
            });
            if let Some(index) = index {
                send(&listener.heads[index], *details);
            }
        }
        listener.manager.done(self.output_settings.serial);
    }

    /// Programs send all settings, also those that they leave as they are.
    fn apply_output_settings(&mut self, wanted: WantedScreen) {
        let WantedScreen { scale, transform } = wanted;
        let now = self.output_details();
        if let Some(scale) = scale.filter(|scale| now.is_some_and(|now| now.scale != *scale)) {
            self.set_scale(scale);
        }
        if let Some(transform) = transform.filter(|t| *t != self.monitor.rotation.current()) {
            self.rotate_and_hold(transform);
        }
    }

    pub fn set_scale(&mut self, scale: f64) {
        let Some(output) = &self.monitor.output else {
            return;
        };
        output.change_current_state(None, None, Some(exact(scale)), None);
        self.output_resized();
        self.scale_changed();
    }

    fn announce_output(&self, manager: &ZwlrOutputManagerV1, monitor: MonitorId) -> Option<Head> {
        let output = self.output_of(monitor)?;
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
        if version >= head::EVT_ADAPTIVE_SYNC_SINCE {
            head.adaptive_sync(head::AdaptiveSyncState::Disabled);
        }
        Some(Head {
            monitor,
            head,
            mode,
        })
    }
}

fn send(to: &Head, details: Details) {
    to.mode.size(details.size.w, details.size.h);
    to.mode.refresh(details.refresh);
    to.head.current_mode(&to.mode);
    to.head.position(details.corner.x, details.corner.y);
    to.head.scale(details.scale);
    to.head.transform(details.transform.into());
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
        let mut listener = Listener {
            manager,
            heads: Vec::new(),
        };
        app.announce_outputs(&mut listener);
        app.output_settings.listeners.push(listener);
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
            configuration::Request::EnableHead { id, head } => {
                drop(wanted);
                let mut listeners = app.output_settings.listeners.iter();
                let monitor = listeners.find_map(|listener| {
                    let known = listener.heads.iter().find(|known| known.head == head)?;
                    Some(known.monitor)
                });
                data_init.init(id, (monitor, data.wanted.clone()));
            }
            // Without its own screen, a tablet could not be used to undo that. Monitors are
            // not turned off one by one yet.
            configuration::Request::DisableHead { .. } => wanted.impossible = true,
            configuration::Request::Test | configuration::Request::Apply => {
                let screens = wanted.screens.clone();
                let mut scales = screens.iter().filter_map(|(_, screen)| screen.scale);
                if data.serial != app.output_settings.serial {
                    resource.cancelled();
                } else if wanted.impossible || scales.any(|s| !SCALES.contains(&s)) {
                    debug!(?wanted, "refused display settings");
                    resource.failed();
                } else {
                    drop(wanted);
                    if let configuration::Request::Apply = request {
                        for (monitor, wanted) in screens {
                            app.on(monitor, |app| app.apply_output_settings(wanted));
                        }
                    }
                    resource.succeeded();
                }
            }
            _ => {}
        }
    }
}

/// The screen, if it is still there, and what is wanted of all of them.
type ConfigurationHead = (Option<MonitorId>, Arc<Mutex<Wanted>>);

impl Dispatch<ZwlrOutputConfigurationHeadV1, ConfigurationHead> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        _resource: &ZwlrOutputConfigurationHeadV1,
        request: configuration_head::Request,
        (monitor, wanted): &ConfigurationHead,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let (Some(monitor), Ok(mut wanted)) = (*monitor, wanted.lock()) else {
            // The configuration is out of date, so it will be refused.
            return;
        };
        match request {
            configuration_head::Request::SetScale { scale } => {
                wanted.screen(monitor).scale = Some(scale);
            }
            configuration_head::Request::SetTransform { transform } => {
                let transform = transform.into_result().ok().map(Transform::from);
                let possible = app.on(monitor, |app| {
                    // The picture cannot be flipped.
                    transform.is_some_and(|t| {
                        !t.flipped() && (t == app.monitor.rotation.current() || app.can_rotate())
                    })
                });
                wanted.impossible |= possible != Some(true);
                wanted.screen(monitor).transform = transform;
            }
            configuration_head::Request::SetCustomMode {
                width,
                height,
                refresh,
            } => {
                let now = app.on(monitor, |app| app.output_details()).flatten();
                wanted.impossible |= !now.is_some_and(|now| {
                    now.size == Size::from((width, height))
                        && (refresh == 0 || refresh == now.refresh)
                });
            }
            configuration_head::Request::SetAdaptiveSync { state } => {
                wanted.impossible |= state != WEnum::Value(head::AdaptiveSyncState::Disabled);
            }
            // Each has one mode, and its place comes from the settings of tapwm.
            _ => {}
        }
    }
}
