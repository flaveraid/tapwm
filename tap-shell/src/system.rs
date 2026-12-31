//! Sleep, and turning the computer off.
//!
//! This only runs while the panel is open, in a thread of its own, as logind can take long to
//! answer.

use std::{
    error::Error,
    os::fd::{AsFd, BorrowedFd},
    path::PathBuf,
    sync::mpsc,
    time::Duration,
};

use tapdraw::Library;
use zbus::{block_on, connection::Builder, Connection};

use crate::bus::{self, Inbox, Outbox};

/// A service that does not answer for this long is stuck.
const PATIENCE: Duration = Duration::from_secs(1);

/// Where to find these things.
#[derive(Debug, Clone)]
pub struct Sources {
    /// Addresses of the D-Bus of the session and of the system, if they are not the usual ones.
    pub session_bus: Option<String>,
    pub system_bus: Option<String>,
    pub backlights: PathBuf,
    /// Where monitors are plugged in, and the devices to talk to them.
    pub connectors: PathBuf,
    pub devices: PathBuf,
    pub batteries: PathBuf,
    /// How long another program has to be the first that shows notifications.
    pub others: Duration,
    /// Where apps are installed.
    pub apps: Library,
    /// Keeps the apps that were used last. `None` if there is no place for that.
    pub recent: Option<PathBuf>,
    /// Keeps what is pinned to Home.
    pub pinned: Option<PathBuf>,
    /// Keeps when the on-screen keyboard came up by itself, while it does not.
    pub show_keys: Option<PathBuf>,
}

/// Something that programs may keep between sessions.
fn state_dir() -> Option<PathBuf> {
    tapdraw::state_dir()
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            session_bus: None,
            system_bus: None,
            backlights: "/sys/class/backlight".into(),
            connectors: "/sys/class/drm".into(),
            devices: "/dev".into(),
            batteries: "/sys/class/power_supply".into(),
            others: Duration::from_secs(5),
            apps: Library::system(),
            pinned: state_dir().map(|dir| dir.join("tap-shell/pinned.toml")),
            recent: state_dir().map(|dir| dir.join("tap-shell/recent-apps")),
            show_keys: state_dir().map(|dir| dir.join("tap-shell/show-keys")),
        }
    }
}

/// What the computer lets this user do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Can {
    pub sleep: bool,
    pub reboot: bool,
    pub power_off: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    Sleep,
    Reboot,
    PowerOff,
}

/// It ends when this is dropped, after all changes are done.
pub struct System {
    changes: mpsc::Sender<Change>,
    inbox: Inbox<Can>,
}

impl System {
    /// `address` is for the D-Bus of the system, if it is not the usual one.
    pub fn start(address: Option<&str>) -> Result<Self, Box<dyn Error>> {
        let builder = bus::system(address)?;
        let (outbox, inbox) = bus::channel()?;
        let (changes, for_all) = mpsc::channel();
        std::thread::Builder::new()
            .name("system".into())
            .spawn(move || run(builder, &for_all, &outbox))?;
        Ok(Self { changes, inbox })
    }

    pub fn change(&self, change: Change) {
        let _ = self.changes.send(change);
    }

    /// What this user can do, once that is known.
    pub fn update(&self) -> Option<Can> {
        self.inbox.updates().pop()
    }
}

/// Readable when there is something new.
impl AsFd for System {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.inbox.as_fd()
    }
}

fn run(builder: Builder<'static>, changes: &mpsc::Receiver<Change>, outbox: &Outbox<Can>) {
    let connection = block_on(builder.method_timeout(PATIENCE).build());
    let Ok(bus) = connection.map(Bus) else {
        return outbox.send(Can::default());
    };
    outbox.send(bus.can());
    for change in changes {
        bus.logind(match change {
            Change::Sleep => "Suspend",
            Change::Reboot => "Reboot",
            Change::PowerOff => "PowerOff",
        });
    }
}

struct Bus(Connection);

impl Bus {
    fn manager<B>(&self, method: &str, body: &B) -> zbus::Result<zbus::Message>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let manager = Some("org.freedesktop.login1.Manager");
        let path = "/org/freedesktop/login1";
        block_on(
            self.0
                .call_method(Some("org.freedesktop.login1"), path, manager, method, body),
        )
    }

    /// Whether logind or elogind is there and allows this, maybe for a password.
    fn can(&self) -> Can {
        let may = |method| {
            let reply = self.manager(method, &()).ok();
            let answer: Option<String> = reply.and_then(|reply| reply.body().deserialize().ok());
            answer.is_some_and(|answer| ["yes", "challenge"].contains(&answer.as_str()))
        };
        Can {
            sleep: may("CanSuspend"),
            reboot: may("CanReboot"),
            power_off: may("CanPowerOff"),
        }
    }

    fn logind(&self, method: &str) {
        let may_ask = true;
        if let Err(err) = self.manager(method, &(may_ask,)) {
            eprintln!("tap-shell: {method} did not work: {err}");
        }
    }
}
