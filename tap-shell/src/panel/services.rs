//! What the panel shows and changes on the computer: sound, screens, networks and power.
//!
//! This only brings the services and the plan together. Each service has a module of its own.

use std::{
    error::Error,
    os::fd::{AsFd, BorrowedFd},
};

use super::{Plan, Status};
use crate::{
    bluetooth,
    brightness::{self, Screens},
    profiles,
    sound::{self, Sound},
    system::{self, Can, Sources, System},
    wifi,
};

/// What a finger on the panel changes on the computer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    /// The level of a screen.
    Brightness(u32, f64),
    Sound(sound::Change),
    Wifi,
    Bluetooth,
    /// To the next power profile.
    Profile,
    System(system::Change),
}

/// A service that does not start leaves its place on the panel empty.
pub struct Services {
    // These tell about changes by themselves, so the panel knows them when it opens.
    wifi: Option<wifi::Service>,
    bluetooth: Option<bluetooth::Service>,
    profiles: Option<profiles::Service>,
    // These are only there along with the panel.
    brightness: Option<brightness::Service>,
    sound: Option<sound::Service>,
    system: Option<System>,
    // As they were when the panel was last open.
    screens: Screens,
    known_sound: Option<Sound>,
    can: Option<Can>,
}

impl Services {
    pub fn start(sources: &Sources) -> Self {
        let bus = sources.system_bus.as_deref();
        Self {
            wifi: started("Wi-Fi", wifi::Service::start(bus)),
            bluetooth: started("Bluetooth", bluetooth::Service::start(bus)),
            profiles: started("power profiles", profiles::Service::start(bus)),
            brightness: None,
            sound: None,
            system: None,
            screens: Screens::default(),
            known_sound: None,
            can: None,
        }
    }

    /// The panel opens. Returns what is known for it already.
    pub fn open(&mut self, sources: &Sources) -> Status {
        self.brightness = started("brightness", brightness::Service::start(sources));
        self.screens.keep(self.brightness.as_ref());
        self.sound = started("sound", sound::Service::start());
        let system = System::start(sources.system_bus.as_deref());
        self.system = started("its controls", system);
        Status {
            screens: self.screens.clone(),
            sound: self.known_sound.clone().unwrap_or_default(),
            can: self.can.unwrap_or_default(),
            ..Status::default()
        }
    }

    /// The panel with this plan is gone.
    pub fn close(&mut self, plan: &Plan) {
        self.screens = plan.status.screens.clone();
        self.brightness = None;
        self.sound = None;
        self.system = None;
    }

    /// Whether enough is known for the panel to keep its size.
    pub fn is_ready(&self) -> bool {
        self.can.is_some() && self.known_sound.is_some()
    }

    /// Take the news, also while there is no panel. Returns whether the plan is different now.
    pub fn update(&mut self, plan: Option<&mut Plan>) -> bool {
        let wifi = self.wifi.as_mut().and_then(wifi::Service::state);
        let bluetooth = self.bluetooth.as_mut().and_then(bluetooth::Service::state);
        let profiles = self.profiles.as_mut().and_then(profiles::Service::state);
        let Some(plan) = plan else { return false };
        let mut is_new = show(&mut plan.status.wifi, wifi);
        is_new |= show(&mut plan.status.bluetooth, bluetooth);
        is_new |= show(&mut plan.status.profiles, profiles);
        if let Some(can) = self.system.as_ref().and_then(System::update) {
            plan.status.can = can;
            self.can = Some(can);
            is_new = true;
        }
        let brightness = self.brightness.as_ref();
        for news in brightness.map_or(Vec::new(), brightness::Service::updates) {
            plan.set_screen(news);
            is_new = true;
        }
        if let Some(sound) = self.sound.as_ref().and_then(sound::Service::update) {
            plan.set_sound(sound);
            self.known_sound = Some(plan.status.sound.clone());
            is_new = true;
        }
        is_new
    }

    pub fn change(&mut self, change: Change) {
        match change {
            Change::Brightness(screen, level) => {
                if let Some(brightness) = &self.brightness {
                    brightness.change(screen, level);
                }
            }
            Change::Sound(change) => {
                if let Some(sound) = &self.sound {
                    sound.change(change);
                }
            }
            Change::Wifi => {
                if let Some(wifi) = &mut self.wifi {
                    wifi.flip();
                }
            }
            Change::Bluetooth => {
                if let Some(bluetooth) = &mut self.bluetooth {
                    bluetooth.flip();
                }
            }
            Change::Profile => {
                if let Some(profiles) = &mut self.profiles {
                    profiles.advance();
                }
            }
            Change::System(change) => {
                if let Some(system) = &self.system {
                    system.change(change);
                }
            }
        }
    }

    /// Any of them is readable when there is something new.
    pub fn fds(&self) -> impl Iterator<Item = BorrowedFd<'_>> {
        [
            fd(&self.wifi),
            fd(&self.bluetooth),
            fd(&self.profiles),
            fd(&self.brightness),
            fd(&self.sound),
            fd(&self.system),
        ]
        .into_iter()
        .flatten()
    }
}

fn started<T>(what: &str, service: Result<T, Box<dyn Error>>) -> Option<T> {
    service
        .inspect_err(|err| eprintln!("tap-shell: the panel lacks {what}: {err}"))
        .ok()
}

fn fd(service: &Option<impl AsFd>) -> Option<BorrowedFd<'_>> {
    service.as_ref().map(AsFd::as_fd)
}

/// Returns whether it is different from what showed before.
fn show<T: Clone + PartialEq>(shown: &mut Option<T>, now: Option<&T>) -> bool {
    let is_new = shown.as_ref() != now;
    if is_new {
        *shown = now.cloned();
    }
    is_new
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::panel::Place;

    #[test]
    fn the_panel_opens_with_what_it_showed_last() {
        let dir = tempfile::tempdir().unwrap();
        let light = dir.path().join("panel");
        fs::create_dir_all(&light).unwrap();
        for (name, value) in [
            ("max_brightness", "400"),
            ("brightness", "100"),
            ("actual_brightness", "100"),
        ] {
            fs::write(light.join(name), value).unwrap();
        }
        let sources = Sources {
            system_bus: Some("unix:path=/nowhere".into()),
            backlights: dir.path().into(),
            connectors: dir.path().join("connectors"),
            ..Sources::default()
        };
        let mut services = Services::start(&sources);
        let lasting = services.fds().count();
        let status = services.open(&sources);
        assert!(status.screens.all.is_empty());
        let mut plan = Plan::new(status, Place::Top, (1000.0, 700.0));
        // This is known from the start, unlike what needs an answer.
        assert!(services.update(Some(&mut plan)));
        assert_eq!(plan.status.screens.all.len(), 1);
        let shown = plan.status.screens.clone();
        services.close(&plan);
        // Nothing listens for the panel while there is none.
        assert_eq!(services.fds().count(), lasting);
        assert_eq!(services.open(&sources).screens, shown);
    }
}
