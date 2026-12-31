//! Does what the settings say when the power button is pressed.
//!
//! systemd-logind and elogind act on this button by themselves, and power the tablet off unless
//! they are told otherwise. tapwm asks them to leave it alone for as long as it runs. They still
//! act on it while another virtual terminal is showing.

use std::{
    os::fd::OwnedFd,
    time::{Duration, Instant},
};

use rustix::time::{clock_gettime, ClockId, Timespec};
use tracing::{debug, warn};
use zbus::{
    blocking::{connection, proxy, Connection, Proxy},
    proxy::CacheProperties,
};

use crate::state::App;

/// How Linux counts this key.
pub const KEY: u32 = 116;

/// Whoever holds it for longer may want to force the tablet off, which its hardware does.
const SHORT_PRESS: Duration = Duration::from_secs(2);

/// The press that wakes the tablet can arrive this long after waking.
const WAKE_TIME: Duration = Duration::from_secs(2);

/// Being asleep for less than this does not count. The clocks are not read at the same moment.
const SHORTEST_SLEEP: Duration = Duration::from_millis(300);

/// Which D-Bus connection logind lives on.
#[derive(Debug, Clone)]
pub enum Bus {
    System,
    Address(String),
}

#[derive(Debug, Default)]
pub struct Power {
    /// Proxy to logind, independent of whether power-button inhibit succeeded.
    manager: Option<Proxy<'static>>,
    /// Configured bus target for opening logind directly when no proxy is cached yet.
    bus: Option<Bus>,
    /// logind ignores the power button as long as this inhibit handle is open.
    logind: Option<Logind>,
    /// When it was pressed, unless that press has done its work.
    pressed: Option<Instant>,
    /// logind has announced sleep, and not yet that it is over.
    asleep: bool,
    woke: Option<Instant>,
    /// How long the tablet has slept since it started, when tapwm last looked.
    slept: Option<Duration>,
}

/// Power-button inhibitor handle held while tapwm manages the button.
#[derive(Debug)]
pub struct Logind {
    manager: Proxy<'static>,
    /// logind ignores the button as long as this is open.
    _button: OwnedFd,
}

impl Logind {
    /// Take over the power button.
    pub fn take_button(manager: &Proxy<'static>) -> zbus::Result<Self> {
        let reason = (
            "handle-power-key",
            "tapwm",
            "Has its own setting for the power button",
            "block",
        );
        let button: zbus::zvariant::OwnedFd = manager.call("Inhibit", &reason)?;
        Ok(Self {
            manager: manager.clone(),
            _button: button.into(),
        })
    }
}

fn call_manager(manager: Proxy<'static>, method: &'static str) {
    // Asking for a password would not work on the lock screen.
    let may_ask = false;
    if let Err(err) = manager.call::<_, _, ()>(method, &(may_ask,)) {
        warn!(%err, "{method} did not work");
    }
}

fn connect_manager(bus: &Bus) -> zbus::Result<Proxy<'static>> {
    let conn = match bus {
        Bus::System => Connection::system()?,
        Bus::Address(address) => connection::Builder::address(address.as_str())?.build()?,
    };
    proxy::Builder::new(&conn)
        .destination("org.freedesktop.login1")?
        .path("/org/freedesktop/login1")?
        .interface("org.freedesktop.login1.Manager")?
        .cache_properties(CacheProperties::No)
        .build()
}

impl Power {
    pub fn set_bus(&mut self, bus: Bus) {
        self.bus = Some(bus);
    }

    pub fn set_manager(&mut self, manager: Proxy<'static>) {
        self.manager = Some(manager);
    }

    pub fn set_logind(&mut self, logind: Logind) {
        self.manager = Some(logind.manager.clone());
        self.logind = Some(logind);
    }

    pub fn set_asleep(&mut self, asleep: bool) {
        self.asleep = asleep;
        self.pressed = None;
        self.woke = (!asleep).then(Instant::now);
    }

    /// Notice that the tablet slept without logind saying so. Call this for all input.
    pub fn check_clocks(&mut self) {
        let Some(slept) = time_asleep() else { return };
        self.check_slept(slept);
    }

    fn check_slept(&mut self, slept: Duration) {
        let before = self.slept.replace(slept);
        if before.is_some_and(|before| slept > before + SHORTEST_SLEEP) {
            self.woke = Some(Instant::now());
        }
    }

    /// Whether a press now is probably the one that woke the tablet.
    fn is_waking(&self) -> bool {
        self.asleep || self.woke.is_some_and(|at| at.elapsed() < WAKE_TIME)
    }
}

/// One of these clocks stands still during sleep.
fn time_asleep() -> Option<Duration> {
    let duration = |ts: Timespec| {
        Some(Duration::new(
            u64::try_from(ts.tv_sec).ok()?,
            u32::try_from(ts.tv_nsec).ok()?,
        ))
    };
    let awake = duration(clock_gettime(ClockId::Monotonic))?;
    let all = duration(clock_gettime(ClockId::Boottime))?;
    all.checked_sub(awake)
}

impl App {
    /// The power button went down or up. It acts when it is let go, because letting go could
    /// otherwise wake the tablet right after it went to sleep.
    pub fn power_button(&mut self, down: bool) {
        self.notify_activity();
        if !down {
            let held = self.power.pressed.take().map(|at| at.elapsed());
            if held.is_some_and(|held| held < SHORT_PRESS) {
                self.power_button_pressed();
            }
            return;
        }
        self.power.pressed = None;
        if self.screen.is_off() {
            // As with any other key, that is all it does then.
            self.switch_screen(true);
        } else if self.power.is_waking() {
            debug!("the power button woke the tablet");
        } else {
            self.power.pressed = Some(Instant::now());
        }
    }

    fn power_button_pressed(&mut self) {
        self.report("Power button");
        let (command, when_locked) = match self.settings.config.keys.power() {
            Some(binding) => (Some(binding.command.clone()), binding.when_locked),
            None => (self.settings.config.power_button.command(), true),
        };
        if let Some(command) = command {
            if !self.lock.is_locked() || when_locked {
                self.execute_command(&command);
            }
        }
    }

    pub fn ask_logind(&self, method: &'static str) {
        if let Some(manager) = self.power.manager.clone() {
            std::thread::spawn(move || call_manager(manager, method));
            return;
        }
        if let Some(bus) = self.power.bus.clone() {
            std::thread::spawn(move || match connect_manager(&bus) {
                Ok(manager) => call_manager(manager, method),
                Err(err) => warn!(%err, "{method} could not reach logind"),
            });
            return;
        }
        warn!("{method} needs systemd-logind or elogind, which are not there");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_press_that_wakes_the_tablet_is_noticed() {
        let mut power = Power::default();
        power.check_clocks();
        power.check_clocks();
        assert!(!power.is_waking());

        let mut power = Power::default();
        power.check_slept(Duration::ZERO);
        power.check_slept(Duration::from_millis(10));
        assert!(!power.is_waking());
        // As if it had slept for a second since.
        power.check_slept(Duration::from_secs(1));
        assert!(power.is_waking());

        let mut power = Power::default();
        power.set_asleep(true);
        assert!(power.is_waking());
        power.set_asleep(false);
        assert!(power.is_waking());
        power.woke = Instant::now().checked_sub(WAKE_TIME);
        assert!(!power.is_waking());
    }
}
