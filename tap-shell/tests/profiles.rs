//! Power profiles, with a pretend service that switches them.

use std::{sync::mpsc, thread, time::Duration};

use tap_shell::profiles::{self, Profile, Profiles};

mod pretend;

use pretend::{
    profiles::{start, NEW, OLD},
    Bus,
};

#[test]
fn a_change_is_made_and_noticed() {
    for service in [OLD, NEW] {
        let bus = Bus::new();
        let (active, _service) = start(&bus, service);
        let (sender, told) = mpsc::channel();
        let address = bus.address.clone();
        // It ends along with the bus.
        thread::spawn(move || {
            profiles::watch(Some(&address), |now| drop(sender.send(now)));
        });
        let next = || told.recv_timeout(Duration::from_secs(8)).unwrap();
        let wanted = |active| {
            let all = vec![Profile::PowerSaver, Profile::Balanced];
            let active = Some(active);
            Some(Profiles { all, active })
        };
        assert_eq!(next(), wanted(Profile::Balanced));
        profiles::set(Some(&bus.address), Profile::PowerSaver).unwrap();
        assert_eq!(*active.lock().unwrap(), "power-saver");
        assert_eq!(next(), wanted(Profile::PowerSaver));
    }
}

#[test]
fn without_a_service_there_are_none() {
    let bus = Bus::new();
    let (sender, told) = mpsc::channel();
    profiles::watch(Some(&bus.address), |now| sender.send(now).unwrap());
    assert_eq!(told.recv().unwrap(), None);
    assert!(profiles::set(Some(&bus.address), Profile::Balanced).is_err());
}
