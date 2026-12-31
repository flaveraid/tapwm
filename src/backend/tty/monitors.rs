//! Monitors that are plugged in: finding them, using them, and their colours.

use std::error::Error;

use smithay::{
    backend::{
        drm::{output::DrmOutputRenderElements, DrmDevice},
        renderer::gles::GlesRenderer,
    },
    output::{Mode, PhysicalProperties, Subpixel},
    reexports::drm::control::{connector, crtc, property, Device as _, ModeTypeFlags},
};
use tapdraw::edid;
use tracing::warn;

use super::{Screen, Tty};
use crate::{
    backend::Backend, closing::Pictures, monitors::MonitorId, render::Drawable,
    screen::plain_ramps, state::App,
};

/// The value of a property of a connector.
fn property_of(
    device: &DrmDevice,
    connector: connector::Handle,
    name: &[u8],
) -> Option<(property::Info, property::RawValue)> {
    let properties = device.get_properties(connector).ok()?;
    let mut found = properties
        .iter()
        .filter_map(|(id, value)| Some((device.get_property(*id).ok()?, *value)));
    found.find(|(info, _)| info.name().to_bytes() == name)
}

/// Some tablets have a panel that was made for a phone and is built in sideways.
fn panel_side_up(device: &DrmDevice, connector: connector::Handle) -> Option<&'static str> {
    let (info, value) = property_of(device, connector, b"panel orientation")?;
    let kind = info.value_type();
    let property::Value::Enum(Some(side)) = kind.convert_value(value) else {
        return None;
    };
    match side.name().to_bytes() {
        b"Upside Down" => Some("bottom-up"),
        b"Left Side Up" => Some("left-up"),
        b"Right Side Up" => Some("right-up"),
        _ => None,
    }
}

/// What a monitor calls itself and its serial number, if present in EDID.
fn edid_info(device: &DrmDevice, connector: connector::Handle) -> (Option<String>, Option<String>) {
    let Some((info, value)) = property_of(device, connector, b"EDID") else {
        return (None, None);
    };
    let property::Value::Blob(blob) = info.value_type().convert_value(value) else {
        return (None, None);
    };
    let Ok(edid) = device.get_property_blob(blob) else {
        return (None, None);
    };
    (edid::model(&edid), edid::serial(&edid))
}

/// The screens that are plugged in. The tablet's own panel comes first.
pub(super) fn connected(device: &DrmDevice) -> Result<Vec<connector::Info>, Box<dyn Error>> {
    let mut connected: Vec<connector::Info> = device
        .resource_handles()?
        .connectors()
        .iter()
        .filter_map(|handle| device.get_connector(*handle, true).ok())
        .filter(|info| info.state() == connector::State::Connected && !info.modes().is_empty())
        .collect();
    connected.sort_by_key(|info| !is_built_in(info.interface()));
    Ok(connected)
}

/// Look for screens that were plugged in or unplugged.
pub fn check_monitors(app: &mut App) {
    let Some(Backend::Tty(tty)) = &app.backend else {
        return;
    };
    if !tty.active {
        // This is done when this virtual terminal shows again.
        return;
    }
    let device = tty.manager.device();
    let connected = match connected(device) {
        Ok(connected) => connected,
        Err(err) => {
            warn!(%err, "could not look for monitors");
            return;
        }
    };
    let is_there = |screen: &Screen| {
        let mut connected = connected.iter();
        connected.any(|info| info.handle() == screen.connector)
            && edid_info(device, screen.connector) == (screen.model.clone(), screen.serial.clone())
    };
    let gone = tty.screens.iter().filter(|screen| !is_there(screen));
    let gone: Vec<_> = gone.map(|screen| screen.id).collect();
    let remove = |app: &mut App| {
        for id in &gone {
            // The last one is kept, so that there always is one.
            if app.remove_output(*id) {
                if let Some(Backend::Tty(tty)) = &mut app.backend {
                    tty.screens.retain(|screen| screen.id != *id);
                }
            }
        }
    };
    remove(app);
    let mut is_new = false;
    for connector in &connected {
        match add_monitor(app, connector) {
            Ok(added) => is_new |= added,
            Err(err) => {
                let name = connector_name(connector);
                app.report(&format!("Monitor {name} cannot be used: {err}"));
            }
        }
    }
    if is_new {
        // The one that was the last may go now.
        let left = |app: &App| match &app.backend {
            Some(Backend::Tty(tty)) => tty.screens.iter().any(|screen| gone.contains(&screen.id)),
            _ => false,
        };
        if left(app) {
            remove(app);
        }
    }
}

/// Use a screen. Returns false if it is in use.
fn add_monitor(app: &mut App, connector: &connector::Info) -> Result<bool, Box<dyn Error>> {
    let Some(Backend::Tty(tty)) = &app.backend else {
        return Ok(false);
    };
    let mut screens = tty.screens.iter();
    if screens.any(|screen| screen.connector == connector.handle()) {
        return Ok(false);
    }
    let modes = connector.modes();
    let mode = modes
        .iter()
        .find(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
        .or(modes.first())
        .copied()
        .ok_or("it reports no modes")?;
    let crtc = tty.free_crtc(connector)?;
    let device = tty.manager.device();
    let (model, serial) = edid_info(device, connector.handle());
    let side_up = panel_side_up(device, connector.handle());

    let is_first = app.monitors.tablet().output.is_none();
    let (width, height) = connector.size().unwrap_or((0, 0));
    let id = app.add_output_with_serial(
        connector_name(connector),
        PhysicalProperties {
            size: (width as i32, height as i32).into(),
            subpixel: Subpixel::Unknown,
            make: "Unknown".into(),
            model: model.clone().unwrap_or_else(|| "Unknown".into()),
        },
        Mode::from(mode),
        serial.clone(),
    );
    if let Some(side_up) = side_up.filter(|_| is_first) {
        app.set_panel_rotation(side_up);
    }
    let output = app.monitors.output_of(id).cloned().ok_or("no output")?;
    let Some(Backend::Tty(tty)) = &mut app.backend else {
        return Ok(false);
    };
    let drm = tty.manager.initialize_output(
        crtc,
        mode,
        &[connector.handle()],
        &output,
        None,
        &mut tty.renderer,
        &DrmOutputRenderElements::<GlesRenderer, Drawable<GlesRenderer>>::new(),
    );
    match drm {
        Ok(drm) => {
            tty.screens.push(Screen {
                id,
                connector: connector.handle(),
                model,
                serial,
                drm,
                pictures: Pictures::default(),
                off: false,
                gamma: None,
            });
            Ok(true)
        }
        Err(err) => {
            app.remove_output(id);
            Err(err.into())
        }
    }
}

fn is_built_in(interface: connector::Interface) -> bool {
    matches!(
        interface,
        connector::Interface::EmbeddedDisplayPort
            | connector::Interface::LVDS
            | connector::Interface::DSI
    )
}

fn connector_name(info: &connector::Info) -> String {
    format!("{}-{}", info.interface().as_str(), info.interface_id())
}

impl Tty {
    /// Something to drive one more screen with.
    fn free_crtc(&self, connector: &connector::Info) -> Result<crtc::Handle, Box<dyn Error>> {
        let device = self.manager.device();
        let resources = device.resource_handles()?;
        let is_free = |crtc: &crtc::Handle| self.screens.iter().all(|s| s.drm.crtc() != *crtc);
        let mut usable = connector
            .encoders()
            .iter()
            .filter_map(|handle| device.get_encoder(*handle).ok())
            .flat_map(|encoder| resources.filter_crtcs(encoder.possible_crtcs()));
        usable
            .find(is_free)
            .ok_or_else(|| "the graphics card cannot drive any more screens".into())
    }

    /// How finely the colours can be set, or `None` if they cannot.
    pub fn gamma_size(&self, id: MonitorId) -> Option<u32> {
        self.gamma_size_of(self.screen(id)?)
    }

    fn gamma_size_of(&self, screen: &Screen) -> Option<u32> {
        let info = self.manager.device().get_crtc(screen.drm.crtc()).ok()?;
        Some(info.gamma_length()).filter(|size| *size > 1)
    }

    /// Set red, green and blue ramps, or the normal colours again.
    pub fn set_gamma(
        &mut self,
        id: MonitorId,
        ramps: Option<Vec<u16>>,
    ) -> Result<(), Box<dyn Error>> {
        let mut screens = self.screens.iter_mut();
        let screen = screens.find(|screen| screen.id == id);
        screen.ok_or("the monitor is gone")?.gamma = ramps;
        self.screen(id).map_or(Ok(()), |s| self.apply_gamma(s))
    }

    pub(super) fn apply_gamma(&self, screen: &Screen) -> Result<(), Box<dyn Error>> {
        let size = self
            .gamma_size_of(screen)
            .ok_or("the display has fixed colours")?;
        let ramps = screen.gamma.clone().unwrap_or_else(|| plain_ramps(size));
        let size = size as usize;
        if !self.active || ramps.len() != 3 * size {
            // It is applied when this virtual terminal shows again.
            return Ok(());
        }
        let (red, rest) = ramps.split_at(size);
        let (green, blue) = rest.split_at(size);
        let device = self.manager.device();
        Ok(device.set_gamma(screen.drm.crtc(), red, green, blue)?)
    }
}
