//! Turns Wi-Fi on and off, through NetworkManager. It keeps the choice after a restart, and
//! tells about every change by itself.

use std::{
    collections::HashMap,
    error::Error,
    os::fd::{AsFd, BorrowedFd},
};

use async_channel::{Receiver, Sender};
use futures_util::{pin_mut, stream::SelectAll, StreamExt};
use zbus::{
    message::{Message, Type},
    zvariant::{OwnedObjectPath, Value},
    Connection, MatchRule, MessageStream,
};

use crate::bus::{self, property, Inbox, Objects, Outbox, Properties, PROPERTIES};

const NAME: &str = "org.freedesktop.NetworkManager";
const PATH: &str = "/org/freedesktop/NetworkManager";
/// Has everything that NetworkManager knows below it.
const ROOT: &str = "/org/freedesktop";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const SWITCHING: &str = "org.freedesktop.NetworkManager.enable-disable-wifi";
const ENABLED: &str = "WirelessEnabled";
/// What the switch depends on. A device that joins a network changes its state.
const TELLING: [&str; 4] = [ENABLED, "WirelessHardwareEnabled", "RadioFlags", "State"];
const IS_WIFI: u32 = 2;
const IS_CONNECTED: u32 = 100;
/// In `RadioFlags`: there is Wi-Fi, even if a switch took its device away.
const HAS_WIFI: u32 = 1;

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

/// It ends when this is dropped.
pub struct Service {
    switch: Sender<bool>,
    inbox: Inbox<Option<Wifi>>,
    state: Option<Wifi>,
}

impl Service {
    /// `address` is for the D-Bus of the system, if it is not the usual one.
    pub fn start(address: Option<&str>) -> Result<Self, Box<dyn Error>> {
        let (switch, switched) = async_channel::unbounded();
        let inbox = bus::start("Wi-Fi controls", bus::system(address)?, |bus, outbox| {
            run(bus, outbox, switched)
        })?;
        Ok(Self {
            switch,
            inbox,
            state: None,
        })
    }

    /// `None` without Wi-Fi.
    pub fn state(&mut self) -> Option<&Wifi> {
        if let Some(state) = self.inbox.updates().pop() {
            self.state = state;
        }
        self.state.as_ref()
    }

    /// Shows the change right away. NetworkManager tells what came of it.
    pub fn flip(&mut self) {
        let Some(on) = self.state().and_then(Wifi::flipped) else {
            return;
        };
        self.state = Some(if on { Wifi::On(None) } else { Wifi::Off });
        let _ = self.switch.try_send(on);
    }
}

/// Readable when something changed.
impl AsFd for Service {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.inbox.as_fd()
    }
}

async fn run(
    connection: Connection,
    outbox: Outbox<Option<Wifi>>,
    switched: Receiver<bool>,
) -> zbus::Result<()> {
    let signals = || MatchRule::builder().msg_type(Type::Signal).sender(NAME);
    let rules = [
        signals()?.path(PATH)?.interface(NAME)?,
        signals()?.interface(PROPERTIES)?.arg(0, NAME)?,
        // Not for what else a device has. Its speed and networks nearby change all the time.
        signals()?.interface(PROPERTIES)?.arg(0, DEVICE)?,
    ];
    let mut news = SelectAll::new();
    for rule in rules {
        news.push(MessageStream::for_match_rule(rule.build(), &connection, None).await?);
    }
    // NetworkManager can start later, or again.
    news.push(bus::owner_changes(&connection, NAME).await?);
    let news =
        news.filter_map(|signal| std::future::ready(signal.ok().and_then(|it| news_in(&it))));
    pin_mut!(news, switched);
    let mut may_switch = may_switch(&connection).await;
    loop {
        let state = read(&connection, may_switch).await;
        // Whoever switched it meanwhile waits for that, and not for what was before.
        if switched.is_empty() {
            outbox.send(state);
        }
        let is_about_permission = futures_util::select! {
            news = news.select_next_some() => news == News::Permission,
            on = switched.next() => {
                let Some(on) = on else { return Ok(()) };
                let manager = (NAME, PATH, NAME);
                let result = bus::set_property(&connection, manager, ENABLED, Value::from(on)).await;
                if let Err(err) = &result {
                    eprintln!("tap-shell: could not switch Wi-Fi: {err}");
                }
                result.is_err()
            }
        };
        if is_about_permission {
            may_switch = self::may_switch(&connection).await;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum News {
    State,
    /// Whether this user may switch it can be different as well.
    Permission,
}

/// `None` if a signal changes nothing here.
fn news_in(signal: &Message) -> Option<News> {
    let header = signal.header();
    match header.member()?.as_str() {
        "NameOwnerChanged" | "CheckPermissions" => Some(News::Permission),
        "DeviceAdded" | "DeviceRemoved" => Some(News::State),
        "PropertiesChanged" => {
            let body = signal.body();
            let (_, changed, _): (String, Properties, Vec<String>) = body.deserialize().ok()?;
            let matters = TELLING.iter().any(|name| changed.contains_key(*name));
            matters.then_some(News::State)
        }
        _ => None,
    }
}

async fn may_switch(connection: &Connection) -> bool {
    // Whoever stopped it wants it to stay that way, and a call would start it.
    if !bus::is_running(connection, NAME).await {
        return true;
    }
    let call = connection.call_method(Some(NAME), PATH, Some(NAME), "GetPermissions", &());
    let reply = call.await.ok();
    let all: Option<HashMap<String, String>> =
        reply.and_then(|reply| reply.body().deserialize().ok());
    // Without an answer, trying shows it. Nothing here can ask for a password.
    all.and_then(|mut all| all.remove(SWITCHING))
        .is_none_or(|may| may == "yes")
}

async fn read(connection: &Connection, may_switch: bool) -> Option<Wifi> {
    if !bus::is_running(connection, NAME).await {
        return None;
    }
    let objects = bus::objects(connection, NAME, ROOT).await.ok()?;
    state(&objects, may_switch)
}

fn state(objects: &Objects, may_switch: bool) -> Option<Wifi> {
    let manager = properties(objects, PATH, NAME)?;
    let devices: Vec<_> = objects
        .values()
        .filter(|has| {
            let kind = has.get(DEVICE).and_then(|it| property(it, "DeviceType"));
            kind == Some(IS_WIFI)
        })
        .collect();
    let flags: u32 = property(manager, "RadioFlags").unwrap_or(0);
    if devices.is_empty() && flags & HAS_WIFI == 0 {
        return None;
    }
    let is_on = property(manager, ENABLED)?;
    if property(manager, "WirelessHardwareEnabled") == Some(false) {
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
    let state: u32 = property(device.get(DEVICE)?, "State")?;
    if state != IS_CONNECTED {
        return None;
    }
    let point: Option<OwnedObjectPath> = device
        .get(WIRELESS)
        .and_then(|wireless| property(wireless, "ActiveAccessPoint"));
    let name: Option<Vec<u8>> = point
        .and_then(|point| properties(objects, point.as_str(), ACCESS_POINT))
        .and_then(|point| property(point, "Ssid"));
    // It can be any bytes.
    let name = String::from_utf8_lossy(&name.unwrap_or_default()).replace(char::is_control, " ");
    Some(name.trim().to_string())
}

fn properties<'a>(objects: &'a Objects, path: &str, interface: &str) -> Option<&'a Properties> {
    let (_, has) = objects.iter().find(|(known, _)| known.as_str() == path)?;
    has.get(interface)
}
