//! Turns Bluetooth on and off, through BlueZ, which tells about every change by itself.

use std::{
    error::Error,
    os::fd::{AsFd, BorrowedFd},
};

use async_channel::{Receiver, Sender};
use futures_util::{pin_mut, stream, StreamExt};
use zbus::{
    fdo,
    message::{Message, Type},
    zvariant::Value,
    Connection, MatchRule, MessageStream,
};

use crate::bus::{self, property, Inbox, Objects, Outbox, Properties};

const NAME: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
/// What the switch depends on. Devices nearby tell about other things all the time.
const TELLING: [&str; 4] = ["Powered", "PowerState", "Connected", "Alias"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bluetooth {
    Off,
    /// With what is connected, if anything is.
    On(Option<String>),
    /// Something blocks it, or this user may not switch it.
    Disabled,
}

impl Bluetooth {
    /// Whether a tap turns it on or off. `None` if it does nothing.
    pub fn flipped(&self) -> Option<bool> {
        match self {
            Self::Off => Some(true),
            Self::On(_) => Some(false),
            Self::Disabled => None,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::On(Some(connected)) => connected,
            _ => "Bluetooth",
        }
    }
}

/// It ends when this is dropped.
pub struct Service {
    switch: Sender<bool>,
    inbox: Inbox<Option<Bluetooth>>,
    state: Option<Bluetooth>,
}

impl Service {
    /// `address` is for the D-Bus of the system, if it is not the usual one.
    pub fn start(address: Option<&str>) -> Result<Self, Box<dyn Error>> {
        let (switch, switched) = async_channel::unbounded();
        let inbox = bus::start(
            "Bluetooth controls",
            bus::system(address)?,
            |bus, outbox| run(bus, outbox, switched),
        )?;
        Ok(Self {
            switch,
            inbox,
            state: None,
        })
    }

    /// `None` without Bluetooth.
    pub fn state(&mut self) -> Option<&Bluetooth> {
        if let Some(state) = self.inbox.updates().pop() {
            self.state = state;
        }
        self.state.as_ref()
    }

    /// Shows the change right away. BlueZ tells what came of it.
    pub fn flip(&mut self) {
        let Some(on) = self.state().and_then(Bluetooth::flipped) else {
            return;
        };
        self.state = Some(if on {
            Bluetooth::On(None)
        } else {
            Bluetooth::Off
        });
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
    outbox: Outbox<Option<Bluetooth>>,
    switched: Receiver<bool>,
) -> zbus::Result<()> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(NAME)?
        .build();
    let signals = MessageStream::for_match_rule(rule, &connection, None).await?;
    let signals = signals.filter(|signal| {
        let matters = signal.as_ref().is_ok_and(matters);
        std::future::ready(matters)
    });
    // BlueZ can start later, or again.
    let owners = bus::owner_changes(&connection, NAME).await?;
    let news = stream::select(signals, owners).fuse();
    pin_mut!(news, switched);
    let mut may_switch = true;
    loop {
        let state = read(&connection, may_switch).await;
        // Whoever switched it meanwhile waits for that, and not for what was before.
        if switched.is_empty() {
            outbox.send(state);
        }
        futures_util::select! {
            _ = news.select_next_some() => {}
            on = switched.next() => {
                let Some(on) = on else { return Ok(()) };
                if let Err(err) = set(&connection, on).await {
                    eprintln!("tap-shell: could not switch Bluetooth: {err}");
                    may_switch = !is_denied(&err);
                }
            }
        }
    }
}

/// Whether a signal can change what the switch shows.
fn matters(signal: &Message) -> bool {
    let header = signal.header();
    match header.member().map(|member| member.as_str()) {
        Some("InterfacesAdded" | "InterfacesRemoved") => true,
        Some("PropertiesChanged") => {
            let body = signal.body();
            let changed = body.deserialize::<(String, Properties, Vec<String>)>();
            changed
                .is_ok_and(|(_, changed, _)| TELLING.iter().any(|name| changed.contains_key(*name)))
        }
        _ => false,
    }
}

fn is_denied(err: &zbus::Error) -> bool {
    matches!(err, zbus::Error::MethodError(name, ..)
        if name.as_str() == "org.freedesktop.DBus.Error.AccessDenied")
}

async fn read(connection: &Connection, may_switch: bool) -> Option<Bluetooth> {
    match bus::objects(connection, NAME, "/").await {
        Ok(objects) => state(&objects, may_switch),
        Err(err) => is_denied(&err).then_some(Bluetooth::Disabled),
    }
}

/// The first adapter.
fn adapter(objects: &Objects) -> Option<(&str, &Properties)> {
    let adapters = objects
        .iter()
        .filter_map(|(path, has)| Some((path.as_str(), has.get(ADAPTER)?)));
    adapters.min_by_key(|(path, _)| *path)
}

fn state(objects: &Objects, may_switch: bool) -> Option<Bluetooth> {
    let (_, adapter) = adapter(objects)?;
    // Old versions only have the other one.
    let power: Option<String> = property(adapter, "PowerState");
    let is_on = match power.as_deref() {
        Some("off-blocked") => return Some(Bluetooth::Disabled),
        Some(power) => ["on", "off-enabling"].contains(&power),
        None => property(adapter, "Powered")?,
    };
    if !may_switch {
        return Some(Bluetooth::Disabled);
    }
    if !is_on {
        return Some(Bluetooth::Off);
    }
    let devices = objects.values().filter_map(|has| has.get(DEVICE));
    let connected: Vec<_> = devices
        .filter(|device| property(device, "Connected") == Some(true))
        .collect();
    Some(Bluetooth::On(match connected.as_slice() {
        [] => None,
        [device] => property::<String>(device, "Alias")
            .map(|name| tapdraw::tidy(&name))
            .filter(|name| !name.is_empty())
            .or_else(|| Some("1 connected".into())),
        several => Some(format!("{} connected", several.len())),
    }))
}

async fn set(connection: &Connection, on: bool) -> zbus::Result<()> {
    let objects = bus::objects(connection, NAME, "/").await?;
    let (path, _) =
        adapter(&objects).ok_or_else(|| fdo::Error::UnknownObject("there is no adapter".into()))?;
    bus::set_property(
        connection,
        (NAME, path, ADAPTER),
        "Powered",
        Value::from(on),
    )
    .await
}
