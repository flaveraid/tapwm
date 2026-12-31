//! The power profile button, with a pretend service that switches them.

use tap_shell::profiles::{Profile, Profiles, Service};

mod pretend;

use pretend::{
    profiles::{set, start, NEW, OLD},
    until, Bus,
};

fn wait_for(service: &mut Service, active: Option<Profile>) {
    let wanted = active.map(|active| Profiles {
        all: vec![Profile::PowerSaver, Profile::Balanced],
        active: Some(active),
    });
    until(&format!("{wanted:?}"), || {
        (service.state() == wanted.as_ref()).then_some(())
    });
}

#[test]
fn it_follows_what_the_service_tells() {
    for which in [OLD, NEW] {
        let bus = Bus::new();
        let mut service = Service::start(Some(&bus.address)).unwrap();
        assert_eq!(service.state(), None);
        // It can start later, stop, and start again.
        for _ in 0..2 {
            let (_active, pretend) = start(&bus, which);
            wait_for(&mut service, Some(Profile::Balanced));
            set(&bus, which, "power-saver");
            wait_for(&mut service, Some(Profile::PowerSaver));
            drop(pretend);
            wait_for(&mut service, None);
        }
    }
}

#[test]
fn a_tap_switches_to_the_next() {
    let bus = Bus::new();
    let (active, _pretend) = start(&bus, NEW);
    let mut service = Service::start(Some(&bus.address)).unwrap();
    wait_for(&mut service, Some(Profile::Balanced));
    for (name, wanted) in [
        ("power-saver", Profile::PowerSaver),
        ("balanced", Profile::Balanced),
    ] {
        service.advance();
        assert_eq!(service.state().unwrap().active, Some(wanted));
        until("the change", || {
            (*active.lock().unwrap() == name).then_some(())
        });
    }
}
