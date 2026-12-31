//! Sleep and power off, with a pretend logind.

use std::sync::{Arc, Mutex};

use tap_shell::system::{Can, Change, System};
use zbus::{block_on, connection::Builder, interface};

mod pretend;

use pretend::{until, Bus};

struct Logind(Arc<Mutex<Vec<&'static str>>>);

#[interface(name = "org.freedesktop.login1.Manager")]
impl Logind {
    fn can_suspend(&self) -> &str {
        "yes"
    }

    fn can_reboot(&self) -> &str {
        "challenge"
    }

    fn can_power_off(&self) -> &str {
        "no"
    }

    fn suspend(&self, _may_ask: bool) {
        self.0.lock().unwrap().push("sleep");
    }

    fn reboot(&self, _may_ask: bool) {
        self.0.lock().unwrap().push("reboot");
    }
}

#[test]
fn it_does_everything_before_it_ends() {
    let bus = Bus::new();
    let done = Arc::default();
    let _logind = block_on(async {
        Builder::address(bus.address.as_str())?
            .serve_at("/org/freedesktop/login1", Logind(Arc::clone(&done)))?
            .name("org.freedesktop.login1")?
            .build()
            .await
    })
    .unwrap();
    let system = System::start(Some(&bus.address)).unwrap();
    let can = until("the answer", || system.update());
    let wanted = Can {
        sleep: true,
        reboot: true,
        power_off: false,
    };
    assert_eq!(can, wanted);
    system.change(Change::Sleep);
    system.change(Change::Reboot);
    // The panel closes right after a tap.
    drop(system);
    until("both", || {
        (*done.lock().unwrap() == ["sleep", "reboot"]).then_some(())
    });
}
