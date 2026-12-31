//! The Wi-Fi switch, with a pretend NetworkManager.

use tap_shell::wifi::{Service, Wifi};

mod pretend;

use pretend::{
    network::{allow, block, join, start, unplug, Network},
    until, Bus,
};

fn wait_for(service: &mut Service, wanted: Option<&Wifi>) {
    until(&format!("{wanted:?}"), || {
        (service.state() == wanted).then_some(())
    });
}

fn on(name: &str) -> Wifi {
    Wifi::On(Some(name.into()))
}

#[test]
fn it_follows_what_networkmanager_tells() {
    let bus = Bus::new();
    let mut service = Service::start(Some(&bus.address)).unwrap();
    assert_eq!(service.state(), None);
    // It can start later, stop, and start again.
    for _ in 0..2 {
        let (network, connection) = start(&bus, Network::default());
        wait_for(&mut service, Some(&on("Home")));
        // Still connecting
        join(&network, &connection, 50, "Work");
        wait_for(&mut service, Some(&Wifi::On(None)));
        join(&network, &connection, 100, "Work");
        wait_for(&mut service, Some(&on("Work")));
        block(&network, &connection, true);
        wait_for(&mut service, Some(&Wifi::Blocked));
        block(&network, &connection, false);
        wait_for(&mut service, Some(&on("Work")));
        allow(&network, &connection, false);
        wait_for(&mut service, Some(&Wifi::Denied { is_on: true }));
        allow(&network, &connection, true);
        wait_for(&mut service, Some(&on("Work")));
        drop(connection);
        wait_for(&mut service, None);
    }
    let (_network, connection) = start(&bus, Network::default());
    wait_for(&mut service, Some(&on("Home")));
    unplug(&connection);
    wait_for(&mut service, None);
}

#[test]
fn names_can_be_any_bytes() {
    let bus = Bus::new();
    let name = b"Caf\xe9\n1".to_vec();
    let network = Network {
        name,
        ..Network::default()
    };
    let _network = start(&bus, network);
    let mut service = Service::start(Some(&bus.address)).unwrap();
    wait_for(&mut service, Some(&on("Caf\u{fffd} 1")));
}

#[test]
fn a_tap_switches_it() {
    let bus = Bus::new();
    let (network, _connection) = start(&bus, Network::default());
    let mut service = Service::start(Some(&bus.address)).unwrap();
    wait_for(&mut service, Some(&on("Home")));
    for (is_on, first, wanted) in [
        (false, Wifi::Off, Wifi::Off),
        (true, Wifi::On(None), on("Home")),
    ] {
        service.flip();
        assert_eq!(service.state(), Some(&first));
        until("the change", || {
            (network.lock().unwrap().is_on == is_on).then_some(())
        });
        wait_for(&mut service, Some(&wanted));
    }
}

#[test]
fn without_permission_nothing_changes() {
    let bus = Bus::new();
    let (network, _connection) = start(&bus, Network::default());
    let mut service = Service::start(Some(&bus.address)).unwrap();
    wait_for(&mut service, Some(&on("Home")));
    // Nothing tells about this before the tap.
    network.lock().unwrap().is_allowed = false;
    service.flip();
    let denied = Wifi::Denied { is_on: true };
    wait_for(&mut service, Some(&denied));
    service.flip();
    assert_eq!(service.state(), Some(&denied));
    assert!(network.lock().unwrap().is_on);
}
