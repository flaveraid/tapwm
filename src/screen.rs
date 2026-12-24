//! Lets programs turn the screen off and on (wlr-output-power-management) and tint
//! it for the night (wlr-gamma-control).

use std::{
    fs::File,
    os::{fd::OwnedFd, unix::fs::FileExt},
};

use smithay::reexports::{
    wayland_protocols_wlr::{
        gamma_control::v1::server::{
            zwlr_gamma_control_manager_v1::{self as gamma_manager, ZwlrGammaControlManagerV1},
            zwlr_gamma_control_v1::{self as gamma, ZwlrGammaControlV1},
        },
        output_power_management::v1::server::{
            zwlr_output_power_manager_v1::{self as power_manager, ZwlrOutputPowerManagerV1},
            zwlr_output_power_v1::{self as power, ZwlrOutputPowerV1},
        },
    },
    wayland_server::{
        backend::ClientId, Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New,
        Resource, WEnum,
    },
};
use tracing::{debug, warn};

use crate::{
    backend::Backend,
    limits::{may, Feature},
    state::App,
};

#[derive(Debug, Default)]
pub struct Screen {
    off: bool,
    switches: Vec<ZwlrOutputPowerV1>,
    /// Only one program at a time can set the colours.
    gamma: Option<ZwlrGammaControlV1>,
}

impl Screen {
    pub fn create_globals(display: &DisplayHandle) {
        display.create_global::<App, ZwlrOutputPowerManagerV1, _>(1, ());
        display.create_global::<App, ZwlrGammaControlManagerV1, _>(1, ());
    }

    pub fn is_off(&self) -> bool {
        self.off
    }

    fn mode(&self) -> power::Mode {
        if self.off {
            power::Mode::Off
        } else {
            power::Mode::On
        }
    }
}

impl App {
    pub fn switch_screen(&mut self, on: bool) {
        if self.screen.off != on {
            return;
        }
        self.screen.off = !on;
        self.needs_redraw = true;
        for switch in &self.screen.switches {
            switch.mode(self.screen.mode());
        }
        self.report(if on { "Screen on" } else { "Screen off" });
    }

    /// `None` puts the normal colours back. Returns whether that worked.
    fn set_gamma(&mut self, ramps: Option<Vec<u16>>) -> bool {
        let Some(Backend::Tty(tty)) = &mut self.backend else {
            return false;
        };
        match tty.set_gamma(ramps) {
            Ok(()) => true,
            Err(err) => {
                warn!(%err, "could not change the colours of the screen");
                false
            }
        }
    }

    /// Entries for each of red, green and blue.
    fn gamma_size(&self) -> Option<u32> {
        match &self.backend {
            Some(Backend::Tty(tty)) => tty.gamma_size(),
            _ => None,
        }
    }
}

impl GlobalDispatch<ZwlrOutputPowerManagerV1, ()> for App {
    fn bind(
        _app: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrOutputPowerManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
    fn can_view(client: Client, _data: &()) -> bool {
        may(&client, Feature::Display)
    }
}

impl Dispatch<ZwlrOutputPowerManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        _resource: &ZwlrOutputPowerManagerV1,
        request: power_manager::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        // There is only one screen, so the output does not matter.
        if let power_manager::Request::GetOutputPower { id, .. } = request {
            let switch = data_init.init(id, ());
            switch.mode(app.screen.mode());
            app.screen.switches.push(switch);
        }
    }
}

impl Dispatch<ZwlrOutputPowerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ZwlrOutputPowerV1,
        request: power::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let power::Request::SetMode { mode } = request {
            match mode {
                WEnum::Value(mode) => app.switch_screen(mode == power::Mode::On),
                WEnum::Unknown(_) => {
                    resource.post_error(power::Error::InvalidMode, "there is no such mode");
                }
            }
        }
    }

    fn destroyed(app: &mut Self, _client: ClientId, resource: &ZwlrOutputPowerV1, _data: &()) {
        app.screen.switches.retain(|switch| switch != resource);
    }
}

impl GlobalDispatch<ZwlrGammaControlManagerV1, ()> for App {
    fn bind(
        _app: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrGammaControlManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
    fn can_view(client: Client, _data: &()) -> bool {
        may(&client, Feature::Display)
    }
}

impl Dispatch<ZwlrGammaControlManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        _resource: &ZwlrGammaControlManagerV1,
        request: gamma_manager::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let gamma_manager::Request::GetGammaControl { id, .. } = request {
            let control = data_init.init(id, ());
            match app.gamma_size().filter(|_| app.screen.gamma.is_none()) {
                Some(size) => {
                    control.gamma_size(size);
                    app.screen.gamma = Some(control);
                }
                None => control.failed(),
            }
        }
    }
}

impl Dispatch<ZwlrGammaControlV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ZwlrGammaControlV1,
        request: gamma::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let gamma::Request::SetGamma { fd } = request else {
            return;
        };
        if app.screen.gamma.as_ref() != Some(resource) {
            return;
        }
        let ramps = read_ramps(fd, app.gamma_size().unwrap_or(0));
        if ramps.is_none() {
            debug!("a program sent colours that could not be read");
        }
        if ramps.is_none() || !app.set_gamma(ramps) {
            resource.failed();
            app.screen.gamma = None;
        }
    }

    fn destroyed(app: &mut Self, _client: ClientId, resource: &ZwlrGammaControlV1, _data: &()) {
        if app.screen.gamma.as_ref() == Some(resource) {
            app.screen.gamma = None;
            app.set_gamma(None);
        }
    }
}

/// Three ramps of `size` numbers, one after the other.
fn read_ramps(fd: OwnedFd, size: u32) -> Option<Vec<u16>> {
    let mut bytes = vec![0; size as usize * 3 * 2];
    // This fails on pipes, which could block.
    File::from(fd).read_exact_at(&mut bytes, 0).ok()?;
    let numbers = bytes.chunks_exact(2);
    Some(numbers.map(|b| u16::from_ne_bytes([b[0], b[1]])).collect())
}

/// Ramps that leave colours as they are.
pub fn plain_ramps(size: u32) -> Vec<u16> {
    let last = u64::from(size.max(2) - 1);
    let ramp = (0..u64::from(size)).map(|i| (i * u64::from(u16::MAX) / last) as u16);
    ramp.clone().chain(ramp.clone()).chain(ramp).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_ramps_go_from_black_to_full() {
        assert_eq!(plain_ramps(2), [0, 65535, 0, 65535, 0, 65535]);
        let ramps = plain_ramps(256);
        assert_eq!(ramps.len(), 768);
        assert_eq!((ramps[128], ramps[255], ramps[256]), (32896, 65535, 0));
    }
}
