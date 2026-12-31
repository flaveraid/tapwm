//! Something that switches power profiles, all pretend.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use zbus::{block_on, connection::Builder, interface, zvariant::Value, Connection};

use super::Bus;

/// The name and path of older versions, and of newer ones.
pub const OLD: (&str, &str) = ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles");
pub const NEW: (&str, &str) = (
    "org.freedesktop.UPower.PowerProfiles",
    "/org/freedesktop/UPower/PowerProfiles",
);

type Active = Arc<Mutex<String>>;
type Offered = Vec<HashMap<&'static str, Value<'static>>>;

struct Old(Active);
struct New(Active);

fn offered() -> Offered {
    let profile = |name: &'static str| HashMap::from([("Profile", Value::from(name))]);
    vec![profile("power-saver"), profile("balanced")]
}

#[interface(name = "net.hadess.PowerProfiles")]
impl Old {
    #[zbus(property)]
    fn active_profile(&self) -> String {
        self.0.lock().unwrap().clone()
    }

    #[zbus(property)]
    fn set_active_profile(&self, name: String) {
        *self.0.lock().unwrap() = name;
    }

    #[zbus(property)]
    fn profiles(&self) -> Offered {
        offered()
    }
}

#[interface(name = "org.freedesktop.UPower.PowerProfiles")]
impl New {
    #[zbus(property)]
    fn active_profile(&self) -> String {
        self.0.lock().unwrap().clone()
    }

    #[zbus(property)]
    fn set_active_profile(&self, name: String) {
        *self.0.lock().unwrap() = name;
    }

    #[zbus(property)]
    fn profiles(&self) -> Offered {
        offered()
    }
}

/// It stays for as long as the connection. The computer has no profile for performance.
pub fn start(bus: &Bus, (name, path): (&'static str, &'static str)) -> (Active, Connection) {
    let active = Active::new(Mutex::new("balanced".into()));
    let builder = Builder::address(bus.address.as_str()).unwrap();
    let builder = if name == OLD.0 {
        builder.serve_at(path, Old(active.clone()))
    } else {
        builder.serve_at(path, New(active.clone()))
    };
    let connection = block_on(builder.unwrap().name(name).unwrap().build()).unwrap();
    (active, connection)
}

/// As another program does it.
pub fn set(bus: &Bus, (name, path): (&str, &str), profile: &str) {
    let connection = bus.connect();
    let properties = Some("org.freedesktop.DBus.Properties");
    let body = (name, "ActiveProfile", Value::from(profile));
    block_on(connection.call_method(Some(name), path, properties, "Set", &body)).unwrap();
}
