//! A NetworkManager with one Wi-Fi device, all pretend.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use zbus::{
    block_on, connection::Builder, fdo, interface, zvariant::ObjectPath, zvariant::OwnedObjectPath,
    Connection,
};

use super::Bus;

const MANAGER: &str = "/org/freedesktop/NetworkManager";
const CARD: &str = "/org/freedesktop/NetworkManager/Devices/2";
const POINT: &str = "/org/freedesktop/NetworkManager/AccessPoint/1";

#[derive(Debug, Clone)]
pub struct Network {
    pub is_on: bool,
    pub is_blocked: bool,
    pub is_allowed: bool,
    pub has_card: bool,
    /// What the device is doing.
    pub state: u32,
    pub name: Vec<u8>,
}

impl Default for Network {
    fn default() -> Self {
        Self {
            is_on: true,
            is_blocked: false,
            is_allowed: true,
            has_card: true,
            state: 100,
            name: b"Home".into(),
        }
    }
}

type Shared = Arc<Mutex<Network>>;

struct Manager(Shared);

#[interface(name = "org.freedesktop.NetworkManager")]
impl Manager {
    #[zbus(property)]
    fn wireless_enabled(&self) -> bool {
        self.0.lock().unwrap().is_on
    }

    #[zbus(property)]
    fn set_wireless_enabled(&self, on: bool) -> fdo::Result<()> {
        let mut network = self.0.lock().unwrap();
        if !network.is_allowed {
            return Err(fdo::Error::AccessDenied("no".into()));
        }
        network.is_on = on;
        Ok(())
    }

    #[zbus(property)]
    fn wireless_hardware_enabled(&self) -> bool {
        !self.0.lock().unwrap().is_blocked
    }

    fn get_permissions(&self) -> HashMap<&str, &str> {
        let may = self.0.lock().unwrap().is_allowed;
        let name = "org.freedesktop.NetworkManager.enable-disable-wifi";
        [(name, if may { "yes" } else { "no" })].into()
    }
}

struct Card(Shared);

#[interface(name = "org.freedesktop.NetworkManager.Device")]
impl Card {
    #[zbus(property)]
    fn device_type(&self) -> u32 {
        2
    }

    #[zbus(property)]
    fn state(&self) -> u32 {
        self.0.lock().unwrap().state
    }
}

struct Wireless;

#[interface(name = "org.freedesktop.NetworkManager.Device.Wireless")]
impl Wireless {
    #[zbus(property)]
    fn active_access_point(&self) -> OwnedObjectPath {
        ObjectPath::from_static_str_unchecked(POINT).into()
    }
}

struct Point(Shared);

#[interface(name = "org.freedesktop.NetworkManager.AccessPoint")]
impl Point {
    #[zbus(property)]
    fn ssid(&self) -> Vec<u8> {
        self.0.lock().unwrap().name.clone()
    }
}

/// It stays for as long as the connection.
pub fn start(bus: &Bus, network: Network) -> (Shared, Connection) {
    let has_card = network.has_card;
    let shared = Shared::new(Mutex::new(network));
    let connection = block_on(async {
        let mut builder = Builder::address(bus.address.as_str())?
            .serve_at("/org/freedesktop", fdo::ObjectManager)?
            .serve_at(MANAGER, Manager(shared.clone()))?;
        if has_card {
            builder = builder
                .serve_at(CARD, Card(shared.clone()))?
                .serve_at(CARD, Wireless)?
                .serve_at(POINT, Point(shared.clone()))?;
        }
        builder
            .name("org.freedesktop.NetworkManager")?
            .build()
            .await
    });
    (shared, connection.unwrap())
}
