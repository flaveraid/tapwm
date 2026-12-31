//! A NetworkManager with one Wi-Fi device, all pretend.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use zbus::{
    block_on,
    connection::Builder,
    fdo, interface,
    object_server::SignalEmitter,
    zvariant::{ObjectPath, OwnedObjectPath},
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

    #[zbus(signal)]
    async fn check_permissions(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn device_removed(
        emitter: &SignalEmitter<'_>,
        device: ObjectPath<'_>,
    ) -> zbus::Result<()>;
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

/// As a switch on the device does it.
pub fn block(network: &Shared, connection: &Connection, is_blocked: bool) {
    network.lock().unwrap().is_blocked = is_blocked;
    block_on(async {
        let manager = connection.object_server().interface::<_, Manager>(MANAGER);
        let manager = manager.await?;
        let inside = manager.get().await;
        inside
            .wireless_hardware_enabled_changed(manager.signal_emitter())
            .await
    })
    .unwrap();
}

pub fn allow(network: &Shared, connection: &Connection, is_allowed: bool) {
    network.lock().unwrap().is_allowed = is_allowed;
    let emitter = SignalEmitter::new(connection, MANAGER).unwrap();
    block_on(Manager::check_permissions(&emitter)).unwrap();
}

/// Join a network, or do something else with the device.
pub fn join(network: &Shared, connection: &Connection, state: u32, name: &str) {
    let mut inside = network.lock().unwrap();
    inside.state = state;
    inside.name = name.into();
    drop(inside);
    block_on(async {
        let card = connection
            .object_server()
            .interface::<_, Card>(CARD)
            .await?;
        let inside = card.get().await;
        inside.state_changed(card.signal_emitter()).await
    })
    .unwrap();
}

pub fn unplug(connection: &Connection) {
    block_on(async {
        let server = connection.object_server();
        server.remove::<Card, _>(CARD).await?;
        let emitter = SignalEmitter::new(connection, MANAGER)?;
        Manager::device_removed(&emitter, ObjectPath::from_static_str(CARD)?).await
    })
    .unwrap();
}
