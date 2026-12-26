//! A tablet with a pretend NetworkManager and ModemManager. There is a SIM card with a PIN, and
//! an eSIM without one.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use zbus::{
    block_on, fdo, interface,
    object_server::SignalEmitter,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
    Connection,
};

use super::Bus;

pub const PIN: &str = "1234";

const MANAGER: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "/org/freedesktop/NetworkManager/Devices/4";
const SETTINGS: &str = "/org/freedesktop/NetworkManager/Settings";
const SAVED: &str = "/org/freedesktop/NetworkManager/Settings/9";
const MODEMS: &str = "/org/freedesktop/ModemManager1";
const MODEM: &str = "/org/freedesktop/ModemManager1/Modem/0";
const SIMS: [&str; 2] = [
    "/org/freedesktop/ModemManager1/SIM/0",
    "/org/freedesktop/ModemManager1/SIM/1",
];

type Settings = HashMap<String, HashMap<String, OwnedValue>>;

#[derive(Clone, Default)]
pub struct Phone {
    pub enabled: Arc<Mutex<bool>>,
    is_locked: Arc<Mutex<bool>>,
    slot: Arc<Mutex<u32>>,
    log: super::Log,
}

fn path(path: &str) -> OwnedObjectPath {
    ObjectPath::try_from(path.to_string()).unwrap().into()
}

/// What a connection says about going on abroad.
fn stays_home(settings: &Settings) -> bool {
    settings["gsm"]["home-only"].downcast_ref().unwrap()
}

struct Network(Phone);

#[interface(name = "org.freedesktop.NetworkManager")]
impl Network {
    #[zbus(property)]
    fn wwan_hardware_enabled(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn wwan_enabled(&self) -> bool {
        *self.0.enabled.lock().unwrap()
    }

    #[zbus(property)]
    fn set_wwan_enabled(&mut self, on: bool) {
        self.0.note(format!("turn {on}"));
        *self.0.enabled.lock().unwrap() = on;
    }

    async fn activate_connection(
        &self,
        saved: OwnedObjectPath,
        device: OwnedObjectPath,
        _any: OwnedObjectPath,
        #[zbus(connection)] connection: &Connection,
    ) -> OwnedObjectPath {
        assert_eq!((saved.as_str(), device.as_str()), (SAVED, DEVICE));
        self.0.note("connect");
        set_state(connection, 100).await;
        path("/")
    }
}

async fn set_state(connection: &Connection, state: u32) {
    let server = connection.object_server();
    let device = server.interface::<_, Device>(DEVICE).await.unwrap();
    device.get_mut().await.state = state;
    let emitter = device.signal_emitter();
    device.get().await.state_changed(emitter).await.unwrap();
}

struct Device {
    state: u32,
    phone: Phone,
}

#[interface(name = "org.freedesktop.NetworkManager.Device")]
impl Device {
    #[zbus(property)]
    fn device_type(&self) -> u32 {
        8
    }

    #[zbus(property)]
    fn udi(&self) -> &str {
        MODEM
    }

    #[zbus(property)]
    fn state(&self) -> u32 {
        self.state
    }

    async fn disconnect(&mut self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        self.phone.note("disconnect");
        self.state = 30;
        self.state_changed(&emitter).await.unwrap();
    }
}

struct Store(Phone);

#[interface(name = "org.freedesktop.NetworkManager.Settings")]
impl Store {
    async fn add_connection(
        &self,
        settings: Settings,
        #[zbus(connection)] connection: &Connection,
    ) -> OwnedObjectPath {
        let find: bool = settings["gsm"]["auto-config"].downcast_ref().unwrap();
        assert!(find && !settings["connection"]["uuid"].to_string().is_empty());
        self.0
            .note(format!("add, stays home: {}", stays_home(&settings)));
        let saved = Saved(self.0.clone(), settings);
        connection.object_server().at(SAVED, saved).await.unwrap();
        path(SAVED)
    }
}

struct Saved(Phone, Settings);

#[interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl Saved {
    #[zbus(property)]
    fn unsaved(&self) -> bool {
        false
    }

    fn get_settings(&self) -> &Settings {
        &self.1
    }

    fn get_secrets(&self, section: &str) -> HashMap<&str, HashMap<&str, Value<'_>>> {
        assert_eq!(section, "gsm");
        [("gsm", [("password", "secret".into())].into())].into()
    }

    async fn update(
        &mut self,
        settings: Settings,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        let password: &str = settings["gsm"]["password"].downcast_ref().unwrap();
        self.0.note(format!(
            "stays home: {}, password: {password}",
            stays_home(&settings)
        ));
        self.1 = settings;
        Self::updated(&emitter).await.unwrap();
    }

    #[zbus(signal)]
    async fn updated(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

struct Modem(Phone);

#[interface(name = "org.freedesktop.ModemManager1.Modem")]
impl Modem {
    #[zbus(property)]
    fn sim(&self) -> OwnedObjectPath {
        path(SIMS[*self.0.slot.lock().unwrap() as usize])
    }

    #[zbus(property)]
    fn sim_slots(&self) -> Vec<OwnedObjectPath> {
        SIMS.map(path).into()
    }

    #[zbus(property)]
    fn unlock_required(&self) -> u32 {
        let is_locked = *self.0.is_locked.lock().unwrap();
        if is_locked && *self.0.slot.lock().unwrap() == 0 {
            2
        } else {
            1
        }
    }

    #[zbus(property)]
    fn unlock_retries(&self) -> HashMap<u32, u32> {
        [(2, 3), (4, 10)].into()
    }

    #[zbus(property)]
    fn signal_quality(&self) -> (u32, bool) {
        (60, true)
    }

    #[zbus(property)]
    fn access_technologies(&self) -> u32 {
        1 << 15
    }

    async fn set_primary_sim_slot(
        &self,
        slot: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        self.0.note(format!("slot {slot}"));
        *self.0.slot.lock().unwrap() = slot - 1;
        self.sim_changed(&emitter).await.unwrap();
    }
}

struct Sim(Phone, bool);

#[interface(name = "org.freedesktop.ModemManager1.Sim")]
impl Sim {
    #[zbus(property)]
    fn operator_name(&self) -> &str {
        if self.1 {
            ""
        } else {
            "Nordcell"
        }
    }

    #[zbus(property)]
    fn sim_type(&self) -> u32 {
        1 + u32::from(self.1)
    }

    fn send_pin(&self, pin: &str) -> fdo::Result<()> {
        self.0.note(format!("pin {pin}"));
        if pin != PIN {
            return Err(fdo::Error::Failed("wrong".into()));
        }
        *self.0.is_locked.lock().unwrap() = false;
        Ok(())
    }
}

impl Phone {
    fn note(&self, what: impl Into<String>) {
        self.log.lock().unwrap().push(what.into());
    }

    pub fn events(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    /// They stay for as long as the connection.
    pub fn start(bus: &Bus) -> (Self, Connection) {
        let phone = Self::default();
        *phone.is_locked.lock().unwrap() = true;
        let connection = bus.connect();
        block_on(async {
            let server = connection.object_server();
            for path in ["/org/freedesktop", MODEMS] {
                server.at(path, fdo::ObjectManager).await.unwrap();
            }
            server.at(MANAGER, Network(phone.clone())).await.unwrap();
            let device = Device {
                state: 30,
                phone: phone.clone(),
            };
            server.at(DEVICE, device).await.unwrap();
            server.at(SETTINGS, Store(phone.clone())).await.unwrap();
            server.at(MODEM, Modem(phone.clone())).await.unwrap();
            for (path, is_esim) in SIMS.iter().zip([false, true]) {
                let sim = Sim(phone.clone(), is_esim);
                server.at(*path, sim).await.unwrap();
            }
            for name in [
                "org.freedesktop.NetworkManager",
                "org.freedesktop.ModemManager1",
            ] {
                connection.request_name(name).await.unwrap();
            }
        });
        (phone, connection)
    }
}
