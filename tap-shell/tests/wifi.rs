//! The Wi-Fi switch, with a pretend NetworkManager.

use tap_shell::{
    system::{Change, Levels, System},
    wifi::{Service, Wifi},
    Sources,
};
use zbus::block_on;

mod pretend;

use pretend::{
    network::{start, Network},
    until, Bus,
};

fn read(network: Network) -> Option<Wifi> {
    let bus = Bus::new();
    let _service = start(&bus, network);
    block_on(async { Service::new(&bus.connect()).await.read().await }).unwrap()
}

#[test]
fn it_tells_what_wifi_does() {
    let usual = Network::default;
    let on = |name: &str| Some(Wifi::On(Some(name.into())));
    assert_eq!(read(usual()), on("Home"));
    // Names can be any bytes.
    let name = b"Caf\xe9\n1".to_vec();
    assert_eq!(read(Network { name, ..usual() }), on("Caf\u{fffd} 1"));
    // Still connecting
    let state = 50;
    assert_eq!(read(Network { state, ..usual() }), Some(Wifi::On(None)));
    let off = Network {
        is_on: false,
        ..usual()
    };
    assert_eq!(read(off), Some(Wifi::Off));
    let blocked = Network {
        is_blocked: true,
        ..usual()
    };
    assert_eq!(read(blocked), Some(Wifi::Blocked));
    let no_card = Network {
        has_card: false,
        ..usual()
    };
    assert_eq!(read(no_card), None);
}

#[test]
fn without_permission_nothing_changes() {
    let bus = Bus::new();
    let network = Network {
        is_allowed: false,
        ..Network::default()
    };
    let (network, _service) = start(&bus, network);
    block_on(async {
        let service = Service::new(&bus.connect()).await;
        let denied = Some(Wifi::Denied { is_on: true });
        assert_eq!(service.read().await.unwrap(), denied);
        assert!(service.set(false).await.is_err());
        assert_eq!(service.read().await.unwrap(), denied);
    });
    assert!(network.lock().unwrap().is_on);
}

#[test]
fn without_networkmanager_there_is_none() {
    let bus = Bus::new();
    let read = block_on(async { Service::new(&bus.connect()).await.read().await });
    assert!(read.is_err());
}

#[test]
fn the_panel_switches_it() {
    let bus = Bus::new();
    let (network, _service) = start(&bus, Network::default());
    let system = System::start(Sources {
        system_bus: Some(bus.address.clone()),
        backlights: "/nowhere".into(),
        mixer: "/nowhere".into(),
        ..Sources::default()
    })
    .unwrap();
    let mut levels = Levels::default();
    until("the network", || {
        system.update(&mut levels);
        levels.wifi.clone()
    });
    assert_eq!(levels.wifi, Some(Wifi::On(Some("Home".into()))));
    for on in [false, true] {
        system.change(Change::Wifi(on));
        until("the change", || {
            (network.lock().unwrap().is_on == on).then_some(())
        });
    }
}
