//! A D-Bus with an app that sends notifications, all pretend. The tests of tapwm use it too.

// Not all tests need everything.
#![allow(dead_code)]

use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use zbus::{block_on, blocking::MessageIterator, message, zvariant::Value, Connection, MatchRule};

pub mod bluez;
pub mod network;
pub mod profiles;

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
