//! Wi-Fi, Bluetooth and mobile data: what is around, and connecting to it.
//!
//! This only runs while the panel is open, on a thread of its own. NetworkManager,
//! ModemManager and BlueZ do the work and tell when something changes.

use std::{
    collections::HashMap,
    error::Error,
    fmt,
    future::Future,
    os::fd::{AsFd, BorrowedFd},
    time::{Duration, Instant},
};

use async_channel::Sender;
use async_io::Timer;
use futures_util::{
    future::{self, Either, Fuse},
    pin_mut, stream, FutureExt, StreamExt,
};
use zbus::{
    message::{Flags, Message, Type},
    zvariant::{DynamicType, ObjectPath, OwnedObjectPath, OwnedValue, Value},
    Connection, MatchRule, MessageStream,
};

use crate::bus::{self, owner_changes, Inbox, Which, BUS, BUS_PATH};

pub use bluetooth::{Device, Kind, Question, Trouble};
pub use mobile::{Sim, SimLock};
pub use wifi::{Lock, Login, Network, Portal, Search};

pub mod account;
pub mod bluetooth;
pub mod mobile;
pub mod wifi;

/// A service that does not answer for this long is stuck.
const PATIENCE: Duration = Duration::from_secs(5);
/// Services often change several things in a row. They are only read once then.
const CALM: Duration = Duration::from_millis(150);
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

/// How it is with a network or device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Link {
    #[default]
    Off,
    /// On the way there.
    Joining,
    On,
    /// The last try did not work.
    Failed,
    /// It did not work, and the password may be why.
    Refused,
}

/// A password, which does not show up in messages about something else.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Secret")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.0);
    }
}

/// Everything there is to show. `on` is `None` for what this tablet does not have.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Around {
    pub wifi: Wifi,
    pub bluetooth: Bluetooth,
    pub mobile: Mobile,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Wifi {
    pub on: Option<bool>,
    pub networks: Vec<Network>,
    /// The name of the hidden network that was looked for last.
    pub search: Option<(String, Search)>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bluetooth {
    pub on: Option<bool>,
    pub devices: Vec<Device>,
    pub question: Option<Question>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mobile {
    pub on: Option<bool>,
    /// From 0 to 3. `None` if the modem does not say.
    pub signal: Option<u8>,
    pub sims: Vec<Sim>,
    /// Whether it goes on abroad. `None` as long as there is no connection to ask.
    pub roams: Option<bool>,
}

impl Mobile {
    /// The one that is connected.
    pub fn connected(&self) -> Option<&Sim> {
        self.sims.iter().find(|sim| sim.link == Link::On)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    Wifi(Wifi),
    Bluetooth(Bluetooth),
    Mobile(Mobile),
}

/// It ends when this is dropped.
pub struct Radios {
    wifi: Sender<wifi::Command>,
    bluetooth: Sender<bluetooth::Command>,
    mobile: Sender<mobile::Command>,
    updates: Inbox<Update>,
}

impl Radios {
    pub fn start(address: Option<&str>) -> Result<Self, Box<dyn Error>> {
        let (wifi, for_wifi) = async_channel::unbounded();
        let (bluetooth, for_bluetooth) = async_channel::unbounded();
        let (mobile, for_mobile) = async_channel::unbounded();
        let which = Which::System(address);
        let updates = bus::start("radios", which, move |connection, outbox| async move {
            let wifi = wifi::run(&connection, for_wifi, |wifi| {
                outbox.send(Update::Wifi(wifi));
            });
            let bluetooth = bluetooth::run(&connection, for_bluetooth, |bluetooth| {
                outbox.send(Update::Bluetooth(bluetooth));
            });
            let mobile = mobile::run(&connection, for_mobile, |mobile| {
                outbox.send(Update::Mobile(mobile));
            });
            // Each of them goes on without the others.
            let (wifi, bluetooth, mobile) = future::join3(wifi, bluetooth, mobile).await;
            wifi.and(bluetooth).and(mobile)
        })?;
        Ok(Self {
            wifi,
            bluetooth,
            mobile,
            updates,
        })
    }

    pub fn wifi(&self, command: wifi::Command) {
        let _ = self.wifi.try_send(command);
    }

    pub fn bluetooth(&self, command: bluetooth::Command) {
        let _ = self.bluetooth.try_send(command);
    }

    pub fn mobile(&self, command: mobile::Command) {
        let _ = self.mobile.try_send(command);
    }

    pub fn updates(&self) -> Vec<Update> {
        self.updates.updates()
    }
}

/// Readable when there are updates.
impl AsFd for Radios {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.updates.as_fd()
    }
}

// ---- Talking to a service ----

type Properties = HashMap<String, OwnedValue>;
/// What a service has, by path and interface.
type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

fn read<T: TryFrom<OwnedValue>>(properties: &Properties, name: &str) -> Option<T> {
    let value = properties.get(name)?.try_clone().ok()?;
    T::try_from(value).ok()
}

/// One of the services on D-Bus.
struct Service<'a> {
    connection: &'a Connection,
    name: &'static str,
    /// Where it tells about everything that it has.
    root: &'static str,
    /// What all other paths of it begin with.
    paths: &'static str,
}

impl Service<'_> {
    /// `interface` and `method` belong together, as in `("org.bluez.Device1", "Pair")`.
    async fn call_for<B>(
        &self,
        patience: Duration,
        path: &str,
        (interface, method): (&str, &str),
        body: &B,
    ) -> zbus::Result<Message>
    where
        B: serde::Serialize + DynamicType,
    {
        let call =
            self.connection
                .call_method(Some(self.name), path, Some(interface), method, body);
        within(patience, call).await
    }

    async fn call<B>(&self, path: &str, what: (&str, &str), body: &B) -> zbus::Result<Message>
    where
        B: serde::Serialize + DynamicType,
    {
        self.call_for(PATIENCE, path, what, body).await
    }

    /// Call something, and do not wait for an answer.
    async fn send(&self, path: &str, (interface, method): (&str, &str)) -> zbus::Result<()> {
        let call = Message::method_call(path, method)?
            .destination(self.name)?
            .interface(interface)?
            .with_flags(Flags::NoReplyExpected)?
            .build(&())?;
        self.connection.send(&call).await
    }

    async fn set(&self, path: &str, interface: &str, name: &str, on: bool) {
        let property = (interface, name, Value::from(on));
        if let Err(err) = self.call(path, (PROPERTIES, "Set"), &property).await {
            eprintln!("tap-shell: could not change {name}: {err}");
        }
    }

    /// Everything that it has, or `None` if it does not run. Asking it then would start it.
    async fn objects(&self) -> Option<Objects> {
        let to = (Some(BUS), BUS_PATH, Some(BUS));
        let ask = self
            .connection
            .call_method(to.0, to.1, to.2, "NameHasOwner", &self.name);
        let is_there = within(PATIENCE, ask).await.ok()?;
        if !is_there.body().deserialize().unwrap_or(false) {
            return None;
        }
        let reply = self.call(self.root, (MANAGER, "GetManagedObjects"), &());
        let reply = reply.await.ok()?;
        reply.body().deserialize().ok()
    }

    /// Hear of whatever it says, and when it comes or goes, which is `None`. This goes on in
    /// the background, as a full queue would hold up answers from it as well.
    async fn listen(&self) -> zbus::Result<(async_channel::Receiver<Option<Message>>, Listening)> {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(self.name)?
            .build();
        let signals = MessageStream::for_match_rule(rule, self.connection, None).await?;
        // The other service here is on the same connection.
        let (root, paths) = (self.root, self.paths);
        let is_own = move |signal: &Message| {
            let header = signal.header();
            let path = header.path().map(|path| path.as_str());
            path.is_some_and(|path| path == root || path.starts_with(paths))
        };
        let signals = signals.filter_map(move |signal| {
            let signal = signal.ok().filter(|signal| is_own(signal));
            future::ready(signal.map(Some))
        });
        let owners = owner_changes(self.connection, self.name).await?;
        let mut all = stream::select(signals, owners.map(|_| None));
        let (sender, heard) = async_channel::unbounded();
        let listen = async move {
            while let Some(signal) = all.next().await {
                if sender.send(signal).await.is_err() {
                    break;
                }
            }
        };
        let executor = self.connection.executor();
        Ok((heard, executor.spawn(listen, "signals")))
    }
}

/// It stops when this is dropped.
type Listening = zbus::Task<()>;

fn object_path(path: &'static str) -> zbus::Result<ObjectPath<'static>> {
    Ok(ObjectPath::try_from(path)?)
}

async fn within<T>(
    patience: Duration,
    call: impl Future<Output = zbus::Result<T>>,
) -> zbus::Result<T> {
    let late = Timer::after(patience);
    pin_mut!(call);
    match future::select(call, late).await {
        Either::Left((result, _)) => result,
        Either::Right(_) => Err(zbus::Error::InputOutput(
            std::io::Error::from(std::io::ErrorKind::TimedOut).into(),
        )),
    }
}

/// Wait until then, or forever.
fn wait_until(time: Option<Instant>) -> Fuse<Timer> {
    FutureExt::fuse(time.map_or_else(Timer::never, Timer::at))
}

/// The numbers that networks and devices have here, which stay the same while this runs.
#[derive(Default)]
struct Numbers<T>(Vec<T>);

impl<T: PartialEq + Clone> Numbers<T> {
    fn of(&mut self, what: &T) -> u32 {
        let known = self.0.iter().position(|known| known == what);
        let index = known.unwrap_or_else(|| {
            self.0.push(what.clone());
            self.0.len() - 1
        });
        index as u32
    }

    fn get(&self, id: u32) -> Option<T> {
        self.0.get(id as usize).cloned()
    }
}
