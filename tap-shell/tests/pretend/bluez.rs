//! A BlueZ with one adapter and two devices, all pretend.

use zbus::{
    block_on, connection::Builder, fdo, interface, object_server::SignalEmitter, Connection,
};

use super::Bus;

const ADAPTER: &str = "/org/bluez/hci0";
const DEVICES: [&str; 2] = ["/org/bluez/hci0/dev_1", "/org/bluez/hci0/dev_2"];

struct Adapter {
    power: &'static str,
    is_allowed: bool,
}

#[interface(name = "org.bluez.Adapter1")]
impl Adapter {
    #[zbus(property)]
    fn powered(&self) -> bool {
        self.power == "on"
    }

    #[zbus(property)]
    async fn set_powered(
        &mut self,
        on: bool,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        if !self.is_allowed {
            return Err(fdo::Error::AccessDenied("no".into()));
        }
        self.power = if on { "on" } else { "off" };
        Ok(self.power_state_changed(&emitter).await?)
    }

    #[zbus(property)]
    fn power_state(&self) -> &str {
        self.power
    }
}

struct Device {
    name: &'static str,
    is_connected: bool,
}

#[interface(name = "org.bluez.Device1")]
impl Device {
    #[zbus(property)]
    fn alias(&self) -> &str {
        self.name
    }

    #[zbus(property)]
    fn connected(&self) -> bool {
        self.is_connected
    }
}

/// It stays for as long as this.
pub struct Bluez(Connection);

impl Bluez {
    pub fn start(bus: &Bus, is_allowed: bool) -> Self {
        let device = |name| Device {
            name,
            is_connected: false,
        };
        let power = "on";
        let connection = block_on(async {
            Builder::address(bus.address.as_str())?
                .serve_at("/", fdo::ObjectManager)?
                .serve_at(ADAPTER, Adapter { power, is_allowed })?
                .serve_at(DEVICES[0], device("Head\nphones"))?
                .serve_at(DEVICES[1], device("Mouse"))?
                .name("org.bluez")?
                .build()
                .await
        });
        Self(connection.unwrap())
    }

    pub fn is_on(&self) -> bool {
        block_on(async {
            let adapter = self.0.object_server().interface::<_, Adapter>(ADAPTER);
            let is_on = adapter.await.unwrap().get().await.power == "on";
            is_on
        })
    }

    /// As another program does it, or a switch.
    pub fn power(&self, power: &'static str) {
        block_on(async {
            let adapter = self.0.object_server().interface::<_, Adapter>(ADAPTER);
            let adapter = adapter.await.unwrap();
            let mut inside = adapter.get_mut().await;
            inside.power = power;
            inside.power_state_changed(adapter.signal_emitter()).await
        })
        .unwrap();
    }

    pub fn connect(&self, index: usize, is_connected: bool) {
        block_on(async {
            let device = self.0.object_server();
            let device = device.interface::<_, Device>(DEVICES[index]).await.unwrap();
            let mut inside = device.get_mut().await;
            inside.is_connected = is_connected;
            inside.connected_changed(device.signal_emitter()).await
        })
        .unwrap();
    }

    pub fn unplug(&self) {
        let server = self.0.object_server();
        assert!(block_on(server.remove::<Adapter, _>(ADAPTER)).unwrap());
    }
}
