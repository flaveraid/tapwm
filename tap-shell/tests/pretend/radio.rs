//! A tablet with a pretend NetworkManager and BlueZ. There is one network with a password and
//! one device to pair.

use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};

use zbus::{
    block_on, fdo, interface,
    message::Header,
    object_server::SignalEmitter,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
    Connection, DBusError,
};

use super::Bus;

pub const PASSWORD: &str = "correct horse";
/// What the device shows.
pub const NUMBER: u32 = 4711;

const MANAGER: &str = "/org/freedesktop/NetworkManager";
const CARD: &str = "/org/freedesktop/NetworkManager/Devices/2";
const POINT: &str = "/org/freedesktop/NetworkManager/AccessPoint/1";
const SAVED: &str = "/org/freedesktop/NetworkManager/Settings/5";
const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/3";
const ADAPTER: &str = "/org/bluez/hci0";
const HEADPHONES: &str = "/org/bluez/hci0/dev_00_11_22_33_44_55";

pub type Settings = HashMap<String, HashMap<String, OwnedValue>>;

#[derive(Clone, Default)]
pub struct Radio {
    pub wifi: Arc<Mutex<bool>>,
    pub bluetooth: Arc<Mutex<bool>>,
    /// Devices answer with this instead of pairing or connecting.
    pub trouble: Arc<Mutex<Option<BlueError>>>,
    /// The network only shows to those who ask for it by name.
    pub hides: Arc<Mutex<bool>>,
    /// It wants to know who someone is, and not only a password.
    pub has_accounts: Arc<Mutex<bool>>,
    /// It has a page to sign in on.
    pub has_portal: Arc<Mutex<bool>>,
    /// What was asked for to add it.
    pub settings: Arc<Mutex<Settings>>,
    /// What was asked for.
    pub log: Arc<Mutex<Vec<String>>>,
}

impl Radio {
    fn note(&self, what: impl Into<String>) {
        self.log.lock().unwrap().push(what.into());
    }

    pub fn events(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

fn path(path: &str) -> OwnedObjectPath {
    ObjectPath::try_from(path.to_string()).unwrap().into()
}

struct Network(Radio);

#[interface(name = "org.freedesktop.NetworkManager")]
impl Network {
    #[zbus(property)]
    fn wireless_hardware_enabled(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn wireless_enabled(&self) -> bool {
        *self.0.wifi.lock().unwrap()
    }

    #[zbus(property)]
    fn set_wireless_enabled(&mut self, on: bool) {
        *self.0.wifi.lock().unwrap() = on;
    }

    fn get_permissions(&self) -> HashMap<&str, &str> {
        let name = "org.freedesktop.NetworkManager.settings.modify.system";
        [(name, "yes")].into()
    }

    async fn add_and_activate_connection(
        &self,
        settings: Settings,
        card: OwnedObjectPath,
        point: OwnedObjectPath,
        #[zbus(connection)] connection: &Connection,
    ) -> (OwnedObjectPath, OwnedObjectPath) {
        assert_eq!((card.as_str(), point.as_str()), (CARD, POINT));
        let password = password(&settings);
        self.0.note(format!("join with {password}"));
        *self.0.settings.lock().unwrap() = settings.clone();
        let saved = Saved(self.0.clone(), settings);
        connection.object_server().at(SAVED, saved).await.unwrap();
        connect(connection, password == PASSWORD).await;
        (path(SAVED), path(ACTIVE))
    }

    async fn activate_connection(
        &self,
        saved: OwnedObjectPath,
        _card: OwnedObjectPath,
        _point: OwnedObjectPath,
        #[zbus(connection)] connection: &Connection,
    ) -> OwnedObjectPath {
        assert_eq!(saved.as_str(), SAVED);
        self.0.note("join");
        connect(connection, true).await;
        path(ACTIVE)
    }

    async fn deactivate_connection(
        &self,
        active: OwnedObjectPath,
        #[zbus(connection)] connection: &Connection,
    ) {
        assert_eq!(active.as_str(), ACTIVE);
        self.0.note("leave");
        leave(connection).await;
    }

    #[zbus(property)]
    fn connectivity_check_available(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn connectivity_check_enabled(&self) -> bool {
        true
    }

    /// Someone has signed in meanwhile.
    async fn check_connectivity(&self, #[zbus(connection)] connection: &Connection) -> u32 {
        self.0.note("check");
        let server = connection.object_server();
        let card = server.interface::<_, Card>(CARD).await.unwrap();
        let emitter = card.signal_emitter();
        let card = card.get().await;
        card.ip4_connectivity_changed(emitter).await.unwrap();
        4
    }
}

fn password(settings: &Settings) -> String {
    let password = settings["802-11-wireless-security"].get("psk");
    let password = password.unwrap_or_else(|| &settings["802-1x"]["password"]);
    password.downcast_ref().unwrap()
}

/// Do something a moment after the answer to a call.
fn later(what: impl Future<Output = ()> + Send + 'static) {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(400));
        block_on(what);
    });
}

async fn set_state(connection: &Connection, state: u32) {
    let server = connection.object_server();
    let card = server.interface::<_, Card>(CARD).await.unwrap();
    let emitter = card.signal_emitter();
    let old = std::mem::replace(&mut card.get_mut().await.state, state);
    Card::moved(emitter, state, old, 7).await.unwrap();
    card.get().await.state_changed(emitter).await.unwrap();
}

async fn connect(connection: &Connection, works: bool) {
    connection.object_server().at(ACTIVE, Active).await.unwrap();
    set_state(connection, 60).await;
    let connection = connection.clone();
    later(async move {
        set_state(&connection, if works { 100 } else { 120 }).await;
        if !works {
            leave(&connection).await;
        }
    });
}

async fn leave(connection: &Connection) {
    let server = connection.object_server();
    let _ = server.remove::<Active, _>(ACTIVE).await;
    set_state(connection, 30).await;
}

/// The Wi-Fi device, with its state.
struct Card {
    state: u32,
    has_portal: Arc<Mutex<bool>>,
}

#[interface(name = "org.freedesktop.NetworkManager.Device")]
impl Card {
    #[zbus(property)]
    fn device_type(&self) -> u32 {
        2
    }

    #[zbus(property)]
    fn state(&self) -> u32 {
        self.state
    }

    #[zbus(property, name = "Ip4Connectivity")]
    fn ip4_connectivity(&self) -> u32 {
        let has_portal = *self.has_portal.lock().unwrap();
        match self.state {
            100 if has_portal => 2,
            100 => 4,
            _ => 1,
        }
    }

    #[zbus(property)]
    fn active_connection(&self) -> OwnedObjectPath {
        path(if self.state > 30 { ACTIVE } else { "/" })
    }

    #[zbus(signal, name = "StateChanged")]
    async fn moved(
        emitter: &SignalEmitter<'_>,
        new: u32,
        old: u32,
        reason: u32,
    ) -> zbus::Result<()>;
}

struct Wireless(Radio);

#[interface(name = "org.freedesktop.NetworkManager.Device.Wireless")]
impl Wireless {
    #[zbus(property)]
    fn access_points(&self) -> Vec<OwnedObjectPath> {
        let hides = *self.0.hides.lock().unwrap();
        (!hides).then(|| path(POINT)).into_iter().collect()
    }

    async fn request_scan(
        &self,
        options: HashMap<String, OwnedValue>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        self.0.note("scan");
        let names = options.get("ssids").and_then(|it| it.try_clone().ok());
        let names = names.and_then(|names| Vec::<Vec<u8>>::try_from(names).ok());
        if names.is_some_and(|names| names.contains(&"Café".into())) {
            *self.0.hides.lock().unwrap() = false;
            self.access_points_changed(&emitter).await.unwrap();
        }
    }
}

struct Point(Radio);

#[interface(name = "org.freedesktop.NetworkManager.AccessPoint")]
impl Point {
    #[zbus(property)]
    fn ssid(&self) -> Vec<u8> {
        "Café".into()
    }

    #[zbus(property)]
    fn strength(&self) -> u8 {
        80
    }

    #[zbus(property)]
    fn flags(&self) -> u32 {
        1
    }

    #[zbus(property)]
    fn wpa_flags(&self) -> u32 {
        0
    }

    #[zbus(property)]
    fn rsn_flags(&self) -> u32 {
        if *self.0.has_accounts.lock().unwrap() {
            0x288
        } else {
            0x188
        }
    }
}

struct Active;

#[interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl Active {
    #[zbus(property)]
    fn connection(&self) -> OwnedObjectPath {
        path(SAVED)
    }
}

struct Saved(Radio, Settings);

#[interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl Saved {
    #[zbus(property)]
    fn unsaved(&self) -> bool {
        false
    }

    /// As NetworkManager does, without the password.
    fn get_settings(&self) -> HashMap<&str, HashMap<&str, Value<'_>>> {
        let name = [("ssid", Value::from("Café".as_bytes()))];
        let mut kind = HashMap::from([("key-mgmt", Value::from("wpa-psk"))]);
        let mut account = HashMap::new();
        if let Some(own) = self.1.get("802-1x") {
            kind.insert("key-mgmt", "wpa-eap".into());
            account.insert("identity", own["identity"].try_clone().unwrap().into());
        }
        [
            ("802-11-wireless", name.into()),
            ("802-11-wireless-security", kind),
            ("802-1x", account),
        ]
        .into()
    }

    async fn delete(&self, #[zbus(connection)] connection: &Connection) {
        self.0.note("forget");
        let connection = connection.clone();
        // This cannot go while it answers.
        later(async move {
            let server = connection.object_server();
            server.remove::<Saved, _>(SAVED).await.unwrap();
            leave(&connection).await;
        });
    }
}

struct Adapter(Radio);

#[interface(name = "org.bluez.Adapter1")]
impl Adapter {
    #[zbus(property)]
    fn powered(&self) -> bool {
        *self.0.bluetooth.lock().unwrap()
    }

    #[zbus(property)]
    fn set_powered(&mut self, on: bool) {
        *self.0.bluetooth.lock().unwrap() = on;
    }

    async fn start_discovery(&self, #[zbus(connection)] connection: &Connection) {
        self.0.note("look");
        let headphones = Headphones {
            radio: self.0.clone(),
            is_paired: false,
            is_connected: false,
        };
        let server = connection.object_server();
        server.at(HEADPHONES, headphones).await.unwrap();
    }

    fn stop_discovery(&self) {
        self.0.note("stop looking");
    }

    async fn remove_device(
        &self,
        device: OwnedObjectPath,
        #[zbus(connection)] connection: &Connection,
    ) {
        self.0.note("remove");
        let server = connection.object_server();
        server.remove::<Headphones, _>(device).await.unwrap();
    }
}

struct Agents(Mutex<Option<(String, OwnedObjectPath)>>);

#[interface(name = "org.bluez.AgentManager1")]
impl Agents {
    fn register_agent(
        &self,
        agent: OwnedObjectPath,
        _can: &str,
        #[zbus(header)] header: Header<'_>,
    ) {
        let sender = header.sender().unwrap().to_string();
        *self.0.lock().unwrap() = Some((sender, agent));
    }
}

#[derive(Debug, Clone, DBusError)]
#[zbus(prefix = "org.bluez.Error")]
pub enum BlueError {
    #[zbus(error)]
    ZBus(zbus::Error),
    ConnectionAttemptFailed(String),
    Failed(String),
}

struct Headphones {
    radio: Radio,
    is_paired: bool,
    is_connected: bool,
}

#[interface(name = "org.bluez.Device1")]
impl Headphones {
    #[zbus(property)]
    fn adapter(&self) -> OwnedObjectPath {
        path(ADAPTER)
    }

    #[zbus(property)]
    fn name(&self) -> &str {
        "Headphones"
    }

    #[zbus(property)]
    fn alias(&self) -> &str {
        "Headphones"
    }

    #[zbus(property, name = "RSSI")]
    fn rssi(&self) -> i16 {
        -60
    }

    #[zbus(property)]
    fn icon(&self) -> &str {
        "audio-headset"
    }

    #[zbus(property)]
    fn paired(&self) -> bool {
        self.is_paired
    }

    #[zbus(property)]
    fn connected(&self) -> bool {
        self.is_connected
    }

    #[zbus(property)]
    fn trusted(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn set_trusted(&mut self, _on: bool) {
        self.radio.note("trust");
    }

    async fn pair(&self, #[zbus(connection)] connection: &Connection) -> Result<(), BlueError> {
        let trouble = self.radio.trouble.lock().unwrap().clone();
        if let Some(trouble) = trouble {
            // BlueZ does not keep a new device then.
            let (radio, connection) = (self.radio.clone(), connection.clone());
            later(async move {
                let server = connection.object_server();
                server.remove::<Self, _>(HEADPHONES).await.unwrap();
                radio.note("gone");
            });
            return Err(trouble);
        }
        let server = connection.object_server();
        let agents = server.interface::<_, Agents>("/org/bluez").await?;
        let agent = agents.get().await.0.lock().unwrap().clone();
        let (sender, agent) = agent.ok_or_else(|| BlueError::Failed("no agent".into()))?;
        let question = (path(HEADPHONES), NUMBER);
        let to = Some("org.bluez.Agent1");
        let method = "RequestConfirmation";
        let ask = connection.call_method(Some(sender.as_str()), agent, to, method, &question);
        let is_agreed = ask.await.is_ok();
        self.radio.note(format!("pair: {is_agreed}"));
        if !is_agreed {
            return Err(BlueError::Failed("rejected".into()));
        }
        let device = server.interface::<_, Self>(HEADPHONES).await?;
        // It cannot change while it answers.
        later(async move {
            device.get_mut().await.is_paired = true;
            let emitter = device.signal_emitter();
            device.get().await.paired_changed(emitter).await.unwrap();
        });
        Ok(())
    }

    fn cancel_pairing(&self) {}

    async fn connect(
        &mut self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), BlueError> {
        if let Some(trouble) = self.radio.trouble.lock().unwrap().clone() {
            return Err(trouble);
        }
        self.radio.note("connect");
        self.is_connected = true;
        self.connected_changed(&emitter).await.unwrap();
        Ok(())
    }

    async fn disconnect(&mut self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        self.radio.note("disconnect");
        self.is_connected = false;
        self.connected_changed(&emitter).await.unwrap();
    }
}

impl Radio {
    /// They stay for as long as the connection.
    pub fn start(bus: &Bus) -> (Self, Connection) {
        let radio = Self::default();
        let connection = bus.connect();
        block_on(async {
            let server = connection.object_server();
            let manager = "/org/freedesktop";
            server.at(manager, fdo::ObjectManager).await.unwrap();
            server.at(MANAGER, Network(radio.clone())).await.unwrap();
            let card = Card {
                state: 30,
                has_portal: radio.has_portal.clone(),
            };
            server.at(CARD, card).await.unwrap();
            server.at(CARD, Wireless(radio.clone())).await.unwrap();
            server.at(POINT, Point(radio.clone())).await.unwrap();
            server.at("/", fdo::ObjectManager).await.unwrap();
            server.at(ADAPTER, Adapter(radio.clone())).await.unwrap();
            let agents = Agents(Mutex::default());
            server.at("/org/bluez", agents).await.unwrap();
            for name in ["org.freedesktop.NetworkManager", "org.bluez"] {
                connection.request_name(name).await.unwrap();
            }
        });
        (radio, connection)
    }
}
