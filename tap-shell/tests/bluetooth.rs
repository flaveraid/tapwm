//! The Bluetooth switch, with a pretend BlueZ.

use tap_shell::bluetooth::{Bluetooth, Service};

mod pretend;

use pretend::{bluez::Bluez, until, Bus};

fn wait_for(service: &mut Service, wanted: Option<&Bluetooth>) {
    until(&format!("{wanted:?}"), || {
        (service.state() == wanted).then_some(())
    });
}

fn on(connected: &str) -> Bluetooth {
    Bluetooth::On(Some(connected.into()))
}

#[test]
fn it_follows_what_bluez_tells() {
    let bus = Bus::new();
    let mut service = Service::start(Some(&bus.address)).unwrap();
    assert_eq!(service.state(), None);
    // It can start later.
    let bluez = Bluez::start(&bus, true);
    wait_for(&mut service, Some(&Bluetooth::On(None)));
    bluez.connect(0, true);
    wait_for(&mut service, Some(&on("Head phones")));
    bluez.connect(1, true);
    wait_for(&mut service, Some(&on("2 connected")));
    bluez.connect(0, false);
    wait_for(&mut service, Some(&on("Mouse")));
    for (power, wanted) in [
        ("on-disabling", Bluetooth::Off),
        ("off-blocked", Bluetooth::Disabled),
        ("off", Bluetooth::Off),
        ("off-enabling", on("Mouse")),
    ] {
        bluez.power(power);
        wait_for(&mut service, Some(&wanted));
    }
    bluez.unplug();
    wait_for(&mut service, None);
}

#[test]
fn a_tap_switches_it() {
    let bus = Bus::new();
    let bluez = Bluez::start(&bus, true);
    let mut service = Service::start(Some(&bus.address)).unwrap();
    wait_for(&mut service, Some(&Bluetooth::On(None)));
    for (is_on, wanted) in [(false, Bluetooth::Off), (true, Bluetooth::On(None))] {
        service.flip();
        assert_eq!(service.state(), Some(&wanted));
        until("the change", || (bluez.is_on() == is_on).then_some(()));
    }
}

#[test]
fn without_permission_it_is_disabled() {
    let bus = Bus::new();
    let bluez = Bluez::start(&bus, false);
    let mut service = Service::start(Some(&bus.address)).unwrap();
    wait_for(&mut service, Some(&Bluetooth::On(None)));
    service.flip();
    wait_for(&mut service, Some(&Bluetooth::Disabled));
    service.flip();
    assert!(bluez.is_on());
}
