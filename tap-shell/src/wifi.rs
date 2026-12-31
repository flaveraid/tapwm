//! Turns Wi-Fi on and off, through NetworkManager. It keeps the choice after a restart.

use std::collections::HashMap;

use zbus::{
    zvariant::{OwnedObjectPath, OwnedValue, Value},
    Connection,
};

const NAME: &str = "org.freedesktop.NetworkManager";
const PATH: &str = "/org/freedesktop/NetworkManager";
/// Has everything that NetworkManager knows below it.
const ROOT: &str = "/org/freedesktop";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const OBJECTS: &str = "org.freedesktop.DBus.ObjectManager";
const SWITCHING: &str = "org.freedesktop.NetworkManager.enable-disable-wifi";
const ENABLED: &str = "WirelessEnabled";
const IS_WIFI: u32 = 2;
const IS_CONNECTED: u32 = 100;
/// In `RadioFlags`: there is Wi-Fi, even if a switch took its device away.
const HAS_WIFI: u32 = 1;

type Properties = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wifi {
    Off,
    /// With the name of the network, if it is connected.
    On(Option<String>),
    /// By a switch or the firmware. No program can turn it on.
    Blocked,
    /// This user may not switch it.
    Denied {
        is_on: bool,
    },
}

impl Wifi {
    pub fn is_on(&self) -> bool {
        matches!(self, Self::On(_) | Self::Denied { is_on: true })
    }

    /// Whether a tap turns it on or off. `None` if it does nothing.
    pub fn flipped(&self) -> Option<bool> {
        match self {
            Self::Off => Some(true),
            Self::On(_) => Some(false),
            Self::Blocked | Self::Denied { .. } => None,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::Off => "Wi-Fi",
            Self::On(None) => "Not connected",
            Self::On(Some(name)) if name.is_empty() => "Wi-Fi",
            Self::On(Some(name)) => name,
            Self::Blocked => "Wi-Fi blocked",
            Self::Denied { .. } => "Wi-Fi not allowed",
        }
    }
}

pub struct Service {
    connection: Connection,
    may_switch: bool,
}

impl Service {
    pub async fn new(connection: &Connection) -> Self {
        let call = connection.call_method(Some(NAME), PATH, Some(NAME), "GetPermissions", &());
        let reply = call.await.ok();
        let all: Option<HashMap<String, String>> =
            reply.and_then(|reply| reply.body().deserialize().ok());
        // Without an answer, trying shows it. Nothing here can ask for a password.
        let may_switch = all
            .and_then(|mut all| all.remove(SWITCHING))
            .is_none_or(|may| may == "yes");
        Self {
            connection: connection.clone(),
            may_switch,
        }
    }

    /// `None` without Wi-Fi.
    pub async fn read(&self) -> zbus::Result<Option<Wifi>> {
        let (name, objects) = (Some(NAME), Some(OBJECTS));
        let call = self
            .connection
            .call_method(name, ROOT, objects, "GetManagedObjects", &());
        let objects: Objects = call.await?.body().deserialize()?;
        Ok(state(&objects, self.may_switch))
    }

    pub async fn set(&self, on: bool) -> zbus::Result<()> {
        let body = (NAME, ENABLED, Value::from(on));
        self.connection
            .call_method(Some(NAME), PATH, Some(PROPERTIES), "Set", &body)
            .await
            .map(drop)
    }
}

fn state(objects: &Objects, may_switch: bool) -> Option<Wifi> {
    let manager = properties(objects, PATH, NAME)?;
    let devices: Vec<_> = objects
        .values()
        .filter(|has| {
            let kind = has.get(DEVICE).and_then(|it| read(it, "DeviceType"));
            kind == Some(IS_WIFI)
        })
        .collect();
    let flags: u32 = read(manager, "RadioFlags").unwrap_or(0);
    if devices.is_empty() && flags & HAS_WIFI == 0 {
        return None;
    }
    let is_on = read(manager, ENABLED)?;
    if read(manager, "WirelessHardwareEnabled") == Some(false) {
        return Some(Wifi::Blocked);
    }
    if !may_switch {
        return Some(Wifi::Denied { is_on });
    }
    if !is_on {
        return Some(Wifi::Off);
    }
    let network = devices.into_iter().find_map(|has| network(objects, has));
    Some(Wifi::On(network))
}

/// The name of the network that a device is connected to. Empty if it is unknown.
fn network(objects: &Objects, device: &HashMap<String, Properties>) -> Option<String> {
    let state: u32 = read(device.get(DEVICE)?, "State")?;
    if state != IS_CONNECTED {
        return None;
    }
    let point: Option<OwnedObjectPath> = device
        .get(WIRELESS)
        .and_then(|wireless| read(wireless, "ActiveAccessPoint"));
    let name: Option<Vec<u8>> = point
        .and_then(|point| properties(objects, point.as_str(), ACCESS_POINT))
        .and_then(|point| read(point, "Ssid"));
    // It can be any bytes.
    let name = String::from_utf8_lossy(&name.unwrap_or_default()).replace(char::is_control, " ");
    Some(name.trim().to_string())
}

fn properties<'a>(objects: &'a Objects, path: &str, interface: &str) -> Option<&'a Properties> {
    let (_, has) = objects.iter().find(|(known, _)| known.as_str() == path)?;
    has.get(interface)
}

fn read<T: TryFrom<OwnedValue>>(properties: &Properties, name: &str) -> Option<T> {
    T::try_from(properties.get(name)?.try_clone().ok()?).ok()
}
