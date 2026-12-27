//! Joins networks and pairs devices of a pretend NetworkManager and BlueZ.

use tap_shell::radios::{
    account::{Account, Check, Method},
    bluetooth::{self, Need, Trouble},
    mobile, wifi, Around, Link, Lock, Login, Portal, Radios, Search, Secret, SimLock, Update,
};

mod pretend;

use pretend::{modem, radio, until, Bus};

struct Rig {
    radios: Radios,
    around: Around,
    radio: radio::Radio,
    _services: zbus::Connection,
    _bus: Bus,
}

impl Rig {
    fn new() -> Self {
        let bus = Bus::new();
        let (radio, services) = radio::Radio::start(&bus);
        *radio.wifi.lock().unwrap() = true;
        *radio.bluetooth.lock().unwrap() = true;
        Self {
            radios: Radios::start(Some(&bus.address)).unwrap(),
            around: Around::default(),
            radio,
            _services: services,
            _bus: bus,
        }
    }

    fn until(&mut self, what: &str, is_it: impl Fn(&Around) -> bool) {
        until(what, || {
            for update in self.radios.updates() {
                match update {
                    Update::Wifi(wifi) => self.around.wifi = wifi,
                    Update::Bluetooth(bluetooth) => self.around.bluetooth = bluetooth,
                    Update::Mobile(mobile) => self.around.mobile = mobile,
                }
            }
            is_it(&self.around).then_some(())
        });
    }

    fn until_event(&self, wanted: &str) {
        let has = || self.radio.events().iter().any(|event| event == wanted);
        until(wanted, || has().then_some(()));
    }

    /// The only network.
    fn until_network(&mut self, link: Link, known: bool) {
        self.until("a network", |around| {
            let networks = &around.wifi.networks;
            networks.len() == 1 && networks[0].link == link && networks[0].known == known
        });
    }

    fn until_device(&mut self, link: Link, paired: bool) {
        self.until("a device", |around| {
            let devices = &around.bluetooth.devices;
            devices.len() == 1 && devices[0].link == link && devices[0].paired == paired
        });
    }
}

fn password(text: &str) -> Login {
    Login::Password(Secret(text.into()))
}

#[test]
fn hidden_networks_answer_to_their_name() {
    let mut rig = Rig::new();
    *rig.radio.hides.lock().unwrap() = true;
    rig.until("Wi-Fi", |around| around.wifi.on == Some(true));
    assert!(rig.around.wifi.networks.is_empty());
    rig.radios.wifi(wifi::Command::Find("Café".into()));
    rig.until("the network", |around| {
        let search = around.wifi.search.as_ref();
        search.is_some_and(|(name, state)| name == "Café" && matches!(state, Search::Found(_)))
    });
    let network = rig.around.wifi.networks[0].clone();
    assert_eq!((network.name.as_str(), network.link), ("Café", Link::Off));
    let search = Some(("Café".into(), Search::Found(network.id)));
    assert_eq!(rig.around.wifi.search, search);
    let join = wifi::Command::Join(network.id, Some(password(radio::PASSWORD)));
    rig.radios.wifi(join);
    rig.until_network(Link::On, true);
    // Otherwise, it would not be found the next time.
    let settings = rig.radio.settings.lock().unwrap();
    let wireless = &settings["802-11-wireless"];
    assert_eq!(wireless["hidden"].downcast_ref(), Ok(true));
}

#[test]
fn some_networks_want_an_account() {
    let mut rig = Rig::new();
    *rig.radio.has_accounts.lock().unwrap() = true;
    rig.until_network(Link::Off, false);
    let id = rig.around.wifi.networks[0].id;
    assert_eq!(rig.around.wifi.networks[0].lock, Lock::Account);
    let account = |password: &str| Account {
        user: "me@example.edu".into(),
        password: Secret(password.into()),
        check: Check::System {
            server: "example.edu".into(),
        },
        method: Method::Usual,
    };
    let join = |password: &str| wifi::Command::Join(id, Some(Login::Account(account(password))));
    rig.radios.wifi(join("wrong horse"));
    rig.until_network(Link::Refused, false);
    rig.radios.wifi(join(radio::PASSWORD));
    rig.until_network(Link::On, true);
    assert_eq!(rig.around.wifi.networks[0].user, "me@example.edu");
    let settings = rig.radio.settings.lock().unwrap();
    let has = |section: &str, name: &str| settings[section][name].downcast_ref::<String>();
    let key = has("802-11-wireless-security", "key-mgmt");
    assert_eq!(key.as_deref(), Ok("wpa-eap"));
    let server = has("802-1x", "domain-suffix-match");
    assert_eq!(server.as_deref(), Ok("example.edu"));
    assert!(!settings.contains_key("802-11-wireless"));
}

#[test]
fn portals_are_seen_until_someone_signs_in() {
    let mut rig = Rig::new();
    *rig.radio.has_portal.lock().unwrap() = true;
    rig.until_network(Link::Off, false);
    let id = rig.around.wifi.networks[0].id;
    let join = wifi::Command::Join(id, Some(password(radio::PASSWORD)));
    rig.radios.wifi(join);
    rig.until("a portal", |around| {
        around.wifi.networks[0].portal == Portal::Yes
    });
    *rig.radio.has_portal.lock().unwrap() = false;
    // NetworkManager does not see that by itself.
    rig.radios.wifi(wifi::Command::Look(true));
    rig.until("the internet", |around| {
        around.wifi.networks[0].portal == Portal::No
    });
    rig.until_event("check");
}

#[test]
fn networks_are_joined_and_forgotten() {
    let mut rig = Rig::new();
    rig.until_network(Link::Off, false);
    let network = rig.around.wifi.networks[0].clone();
    assert_eq!(network.name, "Café");
    assert_eq!((network.signal, network.lock), (3, Lock::Password));
    let id = network.id;
    rig.radios.wifi(wifi::Command::Look(true));
    rig.until_event("scan");

    let join = |text: &str| wifi::Command::Join(id, Some(password(text)));
    rig.radios.wifi(join("wrong horse"));
    rig.until_network(Link::Joining, true);
    // What does not work leaves nothing behind.
    rig.until_network(Link::Refused, false);
    rig.until_event("forget");
    rig.radios.wifi(join(radio::PASSWORD));
    rig.until_network(Link::Joining, true);
    rig.until_network(Link::On, true);
    rig.radios.wifi(wifi::Command::Leave(id));
    rig.until_network(Link::Off, true);
    rig.radios.wifi(wifi::Command::Join(id, None));
    rig.until_network(Link::On, true);
    rig.radios.wifi(wifi::Command::Forget(id));
    rig.until_network(Link::Off, false);
    let mut events = rig.radio.events();
    events.retain(|event| event != "scan" && event != "look");
    let wanted = [
        "join with wrong horse",
        "forget",
        "join with correct horse",
        "leave",
        "join",
        "forget",
    ];
    assert_eq!(events, wanted);
}

#[test]
fn a_wrong_password_goes_even_if_the_panel_closes() {
    let mut rig = Rig::new();
    rig.until_network(Link::Off, false);
    let id = rig.around.wifi.networks[0].id;
    let password = password("wrong horse");
    rig.radios.wifi(wifi::Command::Join(id, Some(password)));
    let Rig {
        radios,
        radio,
        _services,
        _bus,
        ..
    } = rig;
    drop(radios);
    until("the end of it", || {
        (radio.events().last()? == "forget").then_some(())
    });
}

#[test]
fn devices_are_paired_after_a_question() {
    let mut rig = Rig::new();
    rig.until("an adapter", |around| around.bluetooth.on == Some(true));
    rig.radios.bluetooth(bluetooth::Command::Look(true));
    rig.until_device(Link::Off, false);
    let device = rig.around.bluetooth.devices[0].clone();
    assert_eq!(device.name, "Headphones");
    assert_eq!(device.kind, bluetooth::Kind::Sound);
    let connect = bluetooth::Command::Connect(device.id);
    for answer in [None, Some(String::new())] {
        rig.radios.bluetooth(connect.clone());
        rig.until("the question", |around| around.bluetooth.question.is_some());
        let question = rig.around.bluetooth.question.clone().unwrap();
        assert_eq!(question.device, device.id);
        assert_eq!(question.need, Need::Compare("004711".into()));
        let agrees = answer.is_some();
        rig.radios.bluetooth(bluetooth::Command::Answer(answer));
        if agrees {
            rig.until_device(Link::On, true);
        } else {
            // This was no failure.
            rig.until_device(Link::Off, false);
            rig.until_event("pair: false");
        }
        assert_eq!(rig.around.bluetooth.question, None);
    }
    rig.radios
        .bluetooth(bluetooth::Command::Disconnect(device.id));
    rig.until_device(Link::Off, true);
    rig.radios.bluetooth(bluetooth::Command::Forget(device.id));
    rig.until("nothing", |around| around.bluetooth.devices.is_empty());
    let mut events = rig.radio.events();
    events.retain(|event| !event.contains("look") && event != "scan");
    let wanted = [
        "pair: false",
        "pair: true",
        "trust",
        "connect",
        "disconnect",
        "remove",
    ];
    assert_eq!(events, wanted);
}

#[test]
fn failures_with_a_device_have_a_reason() {
    let mut rig = Rig::new();
    let page_timeout = radio::BlueError::ConnectionAttemptFailed("Page Timeout".into());
    *rig.radio.trouble.lock().unwrap() = Some(page_timeout);
    rig.radios.bluetooth(bluetooth::Command::Look(true));
    rig.until_device(Link::Off, false);
    let id = rig.around.bluetooth.devices[0].id;
    rig.radios.bluetooth(bluetooth::Command::Connect(id));
    rig.until_device(Link::Failed, false);
    let trouble = |rig: &Rig| rig.around.bluetooth.devices[0].trouble.clone();
    assert_eq!(trouble(&rig), Some(Trouble::Silent { is_near: true }));
    // The reason stays, even though BlueZ does not know the device any more.
    rig.until_event("gone");
    std::thread::sleep(std::time::Duration::from_millis(400));
    rig.until_device(Link::Failed, false);
    rig.radios.bluetooth(bluetooth::Command::Look(false));
    rig.until("nothing", |around| around.bluetooth.devices.is_empty());

    *rig.radio.trouble.lock().unwrap() = None;
    rig.radios.bluetooth(bluetooth::Command::Look(true));
    rig.until_device(Link::Off, false);
    rig.radios.bluetooth(bluetooth::Command::Connect(id));
    rig.until("the question", |around| around.bluetooth.question.is_some());
    let yes = bluetooth::Command::Answer(Some(String::new()));
    rig.radios.bluetooth(yes);
    rig.until_device(Link::On, true);
    assert_eq!(trouble(&rig), None);
    rig.radios.bluetooth(bluetooth::Command::Disconnect(id));
    rig.until_device(Link::Off, true);
    let no_key = radio::BlueError::Failed("br-connection-key-missing".into());
    *rig.radio.trouble.lock().unwrap() = Some(no_key);
    rig.radios.bluetooth(bluetooth::Command::Connect(id));
    rig.until_device(Link::Failed, true);
    assert_eq!(trouble(&rig), Some(Trouble::Forgotten));
}

#[test]
fn mobile_data_connects_and_sim_cards_change() {
    let bus = Bus::new();
    let (phone, _services) = modem::Phone::start(&bus);
    let radios = Radios::start(Some(&bus.address)).unwrap();
    let mut now = tap_shell::radios::Mobile::default();
    let mut wait = |what: &str, is_it: &dyn Fn(&tap_shell::radios::Mobile) -> bool| {
        until(what, || {
            for update in radios.updates() {
                if let Update::Mobile(mobile) = update {
                    now = mobile;
                }
            }
            is_it(&now).then(|| now.clone())
        })
    };
    let first = wait("the modem", &|mobile| mobile.sims.len() == 2);
    assert_eq!(
        (first.on, first.roams, first.signal),
        (Some(false), None, Some(2))
    );
    let names: Vec<_> = first.sims.iter().map(|sim| sim.name.as_str()).collect();
    assert_eq!(names, ["Nordcell", "SIM 2"]);
    assert_eq!(first.sims[0].lock, SimLock::Pin(Some(3)));
    assert!(first.sims[0].is_used && first.sims[1].is_esim);

    for pin in ["9999", modem::PIN] {
        radios.mobile(mobile::Command::Unlock(Secret(pin.into())));
    }
    wait("an open card", &|mobile| {
        mobile.sims[0].lock == SimLock::Open
    });
    // Nothing is set up yet, so this has to do that.
    radios.mobile(mobile::Command::Turn(true));
    let on = wait("a connection", &|mobile| mobile.connected().is_some());
    assert_eq!((on.on, on.roams), (Some(true), Some(false)));
    assert_eq!(on.sims[0].kind, Some("5G"));
    radios.mobile(mobile::Command::Roam(true));
    wait("roaming", &|mobile| {
        mobile.roams == Some(true) && mobile.connected().is_some()
    });
    radios.mobile(mobile::Command::Use(2));
    wait("the other card", &|mobile| mobile.sims[1].is_used);
    radios.mobile(mobile::Command::Turn(false));
    wait("nothing", &|mobile| mobile.on == Some(false));
    let wanted = [
        "pin 9999",
        "pin 1234",
        "turn true",
        "add, stays home: true",
        "connect",
        "stays home: false, password: secret",
        "disconnect",
        "connect",
        "slot 2",
        "turn false",
    ];
    assert_eq!(phone.events(), wanted);
}
