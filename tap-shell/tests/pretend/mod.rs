//! A D-Bus with an app that has a tray icon, all pretend. The tests of tapwm use it too.

// Not all tests need everything.
#![allow(dead_code)]

use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use zbus::{
    block_on,
    blocking::MessageIterator,
    interface, message,
    object_server::SignalEmitter,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
    Connection, MatchRule,
};

pub const WATCHER: &str = "org.kde.StatusNotifierWatcher";
pub const WATCHER_PATH: &str = "/StatusNotifierWatcher";
pub const ICON: &str = "/org/example/icon";
pub const MENU: &str = "/org/example/menu";

pub struct Bus {
    daemon: Child,
    pub address: String,
}

impl Bus {
    pub fn new() -> Self {
        let mut daemon = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the tests need dbus-daemon");
        let mut address = String::new();
        let output = daemon.stdout.take().unwrap();
        BufReader::new(output).read_line(&mut address).unwrap();
        let address = address.trim().to_string();
        Self { daemon, address }
    }

    pub fn connect(&self) -> Connection {
        let address = self.address.as_str();
        block_on(zbus::connection::Builder::address(address).unwrap().build()).unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

type Log = Arc<Mutex<Vec<String>>>;

/// The icon of an app.
pub struct Icon {
    title: Arc<Mutex<String>>,
    log: Log,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl Icon {
    fn activate(&self, _x: i32, _y: i32) {
        self.log.lock().unwrap().push("activate".into());
    }

    #[zbus(property)]
    fn id(&self) -> &str {
        "example"
    }

    #[zbus(property)]
    fn title(&self) -> String {
        self.title.lock().unwrap().clone()
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "NeedsAttention"
    }

    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        ObjectPath::try_from(MENU).unwrap().into()
    }

    #[zbus(signal)]
    pub async fn new_title(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

pub struct Menu {
    label: Arc<Mutex<String>>,
    log: Log,
}

type Layout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

#[interface(name = "com.canonical.dbusmenu")]
impl Menu {
    fn get_layout(&self, _parent: i32, _depth: i32, _names: Vec<String>) -> (u32, Layout) {
        let label = self.label.lock().unwrap().clone();
        let fields: HashMap<&str, Value> = [("label", label.into())].into();
        let below: Vec<Value> = vec![];
        let entry = OwnedValue::try_from(Value::from((7, fields, below))).unwrap();
        (1, (0, HashMap::new(), vec![entry]))
    }

    fn event(&self, id: i32, kind: &str, _data: Value<'_>, _time: u32) {
        self.log.lock().unwrap().push(format!("{kind} {id}"));
    }

    #[zbus(signal)]
    pub async fn layout_updated(
        emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}

pub struct App {
    pub connection: Connection,
    pub title: Arc<Mutex<String>>,
    pub label: Arc<Mutex<String>>,
    log: Log,
}

impl App {
    pub fn start(bus: &Bus) -> Self {
        let app = Self {
            connection: bus.connect(),
            title: Arc::new(Mutex::new("Example".into())),
            label: Arc::new(Mutex::new("_Quit".into())),
            log: Log::default(),
        };
        let icon = Icon {
            title: app.title.clone(),
            log: app.log.clone(),
        };
        let menu = Menu {
            label: app.label.clone(),
            log: app.log.clone(),
        };
        block_on(async {
            let server = app.connection.object_server();
            server.at(ICON, icon).await.unwrap();
            server.at(MENU, menu).await.unwrap();
        });
        app
    }

    pub fn sign_up(&self) {
        let method = "RegisterStatusNotifierItem";
        let to = (Some(WATCHER), WATCHER_PATH, Some(WATCHER));
        let call = self.connection.call_method(to.0, to.1, to.2, method, &ICON);
        block_on(call).unwrap();
    }

    pub fn key(&self) -> String {
        format!("{}{ICON}", self.connection.unique_name().unwrap())
    }

    pub fn quit(self) {
        block_on(self.connection.close()).unwrap();
    }

    pub fn events(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

/// Run until something is there, or fail after a few seconds.
pub fn until<T>(what: &str, mut done: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(result) = done() {
            return result;
        }
        assert!(Instant::now() < deadline, "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A tablet with Wi-Fi and Bluetooth.
#[derive(Clone, Default)]
pub struct Radio {
    pub wifi: Arc<Mutex<bool>>,
    pub bluetooth: Arc<Mutex<bool>>,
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
}

impl Radio {
    /// They stay for as long as the connection.
    pub fn start(bus: &Bus) -> (Self, Connection) {
        let radio = Self::default();
        let network = Network(radio.clone());
        let adapter = Adapter(radio.clone());
        let connection = bus.connect();
        block_on(async {
            let server = connection.object_server();
            let path = "/org/freedesktop/NetworkManager";
            server.at(path, network).await.unwrap();
            server.at("/", zbus::fdo::ObjectManager).await.unwrap();
            server.at("/org/bluez/hci0", adapter).await.unwrap();
            let names = ["org.freedesktop.NetworkManager", "org.bluez"];
            for name in names {
                connection.request_name(name).await.unwrap();
            }
        });
        (radio, connection)
    }
}

pub const NOTICES: &str = "org.freedesktop.Notifications";
const NOTICES_PATH: &str = "/org/freedesktop/Notifications";

/// An app that sends notifications.
pub struct Sender {
    pub connection: Connection,
    heard: MessageIterator,
}

impl Sender {
    pub fn new(bus: &Bus) -> Self {
        let connection = bus.connect();
        let rule = MatchRule::builder()
            .msg_type(message::Type::Signal)
            .interface(NOTICES)
            .unwrap()
            .build();
        let blocking = zbus::blocking::Connection::from(connection.clone());
        let heard = MessageIterator::for_match_rule(rule, &blocking, None).unwrap();
        until("a place for notifications", || {
            let bus = Some("org.freedesktop.DBus");
            let call = connection.call_method(bus, "/", bus, "NameHasOwner", &NOTICES);
            let reply = block_on(call).unwrap();
            reply.body().deserialize::<bool>().unwrap().then_some(())
        });
        Self { connection, heard }
    }

    pub fn call<B>(&self, method: &str, body: &B) -> message::Message
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let to = (Some(NOTICES), NOTICES_PATH, Some(NOTICES));
        let call = self.connection.call_method(to.0, to.1, to.2, method, body);
        block_on(call).unwrap()
    }

    /// Returns the number that it got.
    pub fn say(&self, title: &str, actions: &[&str], hints: HashMap<&str, Value>) -> u32 {
        let all = ("Example", 0_u32, "", title, "Some text", actions, hints, -1);
        self.call("Notify", &all).body().deserialize().unwrap()
    }

    /// Wait for the next signal, and return its name and what it says.
    pub fn hear(&mut self) -> (String, u32, String) {
        let signal = self.heard.next().unwrap().unwrap();
        let name = signal.header().member().unwrap().to_string();
        let body = signal.body();
        let (id, rest): (u32, String) = body.deserialize().unwrap_or_else(|_| {
            let (id, reason): (u32, u32) = body.deserialize().unwrap();
            (id, reason.to_string())
        });
        (name, id, rest)
    }
}
