//! Brightness, volume, Wi-Fi and Bluetooth.
//!
//! This only runs while the panel is open, in a thread of its own, as other programs can take
//! long to answer. It looks every now and then instead of waiting for messages, because
//! nobody sees the difference in that time.

use std::{
    collections::HashMap,
    error::Error,
    fs,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    time::Duration,
};

use rustix::event::{eventfd, EventfdFlags};
use tapdraw::Library;
use zbus::{
    block_on,
    connection::Builder,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
    Connection,
};

/// How often to look for changes that came from elsewhere.
const PAUSE: Duration = Duration::from_secs(2);
/// A service that does not answer for this long is stuck.
const PATIENCE: Duration = Duration::from_secs(1);
/// The screen should never be black, and louder than this distorts.
const DARKEST: f64 = 0.01;
const LOUDEST: f64 = 1.0;

const BUS: &str = "org.freedesktop.DBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const NETWORK: (&str, &str) = (
    "org.freedesktop.NetworkManager",
    "/org/freedesktop/NetworkManager",
);
const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";

/// Where to find these things.
#[derive(Debug, Clone)]
pub struct Sources {
    /// Addresses of the D-Bus of the session and of the system, if they are not the usual ones.
    pub session_bus: Option<String>,
    pub system_bus: Option<String>,
    pub backlights: PathBuf,
    pub batteries: PathBuf,
    /// Controls the volume.
    pub mixer: PathBuf,
    /// How long another program has to be the first that shows notifications.
    pub others: Duration,
    /// Where apps are installed.
    pub apps: Library,
    /// Keeps the apps that were started last. `None` if there is no place for that.
    pub recent: Option<PathBuf>,
}

/// Something that programs may keep between sessions.
fn state_dir() -> Option<PathBuf> {
    let path = |name: &str| std::env::var_os(name).map(PathBuf::from);
    path("XDG_STATE_HOME")
        .filter(|dir| dir.is_absolute())
        .or_else(|| Some(path("HOME")?.join(".local/state")))
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            session_bus: None,
            system_bus: None,
            backlights: "/sys/class/backlight".into(),
            batteries: "/sys/class/power_supply".into(),
            mixer: "wpctl".into(),
            others: Duration::from_secs(5),
            apps: Library::system(),
            recent: state_dir().map(|dir| dir.join("tap-shell/recent-apps")),
        }
    }
}

/// How everything is set. `None` is for what this tablet does not have.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Levels {
    /// These two are from 0 to 1.
    pub brightness: Option<f64>,
    pub volume: Option<f64>,
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    Brightness(f64),
    Volume(f64),
    Wifi(bool),
    Bluetooth(bool),
}

/// It ends when this is dropped.
pub struct System {
    changes: mpsc::Sender<Change>,
    levels: mpsc::Receiver<Levels>,
    news: OwnedFd,
}

impl System {
    pub fn start(sources: Sources) -> Result<Self, Box<dyn Error>> {
        let news = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        let (changes, received) = mpsc::channel();
        let (sender, levels) = mpsc::channel();
        let wake = news.try_clone()?;
        let tell = move |levels| {
            let sent = sender.send(levels).is_ok();
            let _ = rustix::io::write(&wake, &1_u64.to_ne_bytes());
            sent
        };
        std::thread::Builder::new()
            .name("system".into())
            .spawn(move || run(&sources, &received, &tell))?;
        Ok(Self {
            changes,
            levels,
            news,
        })
    }

    pub fn change(&self, change: Change) {
        let _ = self.changes.send(change);
    }

    /// What changed since the last call, if anything did.
    pub fn levels(&self) -> Option<Levels> {
        let _ = rustix::io::read(&self.news, &mut [0; 8]);
        self.levels.try_iter().last()
    }
}

/// Readable when there is something new.
impl AsFd for System {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.news.as_fd()
    }
}

fn run(sources: &Sources, changes: &mpsc::Receiver<Change>, tell: &dyn Fn(Levels) -> bool) {
    let bus = Bus::connect(sources.system_bus.as_deref());
    let backlight = Backlight::find(&sources.backlights);
    let mixer = Mixer(&sources.mixer);
    let mut last = None;
    loop {
        let levels = Levels {
            brightness: backlight.as_ref().and_then(Backlight::level),
            volume: mixer.level(),
            wifi: bus.as_ref().and_then(Bus::wifi),
            bluetooth: bus.as_ref().and_then(Bus::bluetooth),
        };
        if last != Some(levels) {
            last = Some(levels);
            if !tell(levels) {
                return;
            }
        }
        // After a change, everything gets some time to take effect before the next look.
        loop {
            let first = match changes.recv_timeout(PAUSE) {
                Ok(change) => change,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // Only the last position of a finger counts.
            let mut all = vec![first];
            for change in changes.try_iter() {
                let kind = std::mem::discriminant(&change);
                all.retain(|old| std::mem::discriminant(old) != kind);
                all.push(change);
            }
            for change in all {
                match change {
                    Change::Brightness(level) => {
                        if let Some(backlight) = &backlight {
                            backlight.set(level, bus.as_ref());
                        }
                    }
                    Change::Volume(level) => mixer.set(level),
                    Change::Wifi(on) => {
                        if let Some(bus) = &bus {
                            bus.set(NETWORK, NETWORK.0, "WirelessEnabled", on);
                        }
                    }
                    Change::Bluetooth(on) => {
                        for path in bus.iter().flat_map(Bus::adapters) {
                            if let Some(bus) = &bus {
                                bus.set((BLUEZ, &path), ADAPTER, "Powered", on);
                            }
                        }
                    }
                }
                // Whatever comes of it is worth telling, also when it is the same as before.
                last = None;
            }
        }
    }
}

struct Bus(Connection);

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

impl Bus {
    fn connect(address: Option<&str>) -> Option<Self> {
        let builder = match address {
            Some(address) => Builder::address(address),
            None => Builder::system(),
        };
        let connection = block_on(builder.ok()?.method_timeout(PATIENCE).build());
        connection.ok().map(Self)
    }

    /// Asking a service that does not run would start it.
    fn is_there(&self, name: &str) -> bool {
        let to = (Some(BUS), "/org/freedesktop/DBus", Some(BUS));
        let call = self.0.call_method(to.0, to.1, to.2, "NameHasOwner", &name);
        block_on(call).is_ok_and(|reply| reply.body().deserialize().unwrap_or(false))
    }

    fn get(&self, (service, path): (&str, &str), interface: &str, name: &str) -> Option<bool> {
        let property = (interface, name);
        let call = self
            .0
            .call_method(Some(service), path, Some(PROPERTIES), "Get", &property);
        let reply = block_on(call).ok()?;
        let value: OwnedValue = reply.body().deserialize().ok()?;
        value.try_into().ok()
    }

    fn set(&self, (service, path): (&str, &str), interface: &str, name: &str, on: bool) {
        let property = (interface, name, Value::from(on));
        let call = self
            .0
            .call_method(Some(service), path, Some(PROPERTIES), "Set", &property);
        if let Err(err) = block_on(call) {
            eprintln!("tap-shell: could not change {name}: {err}");
        }
    }

    fn wifi(&self) -> Option<bool> {
        if !self.is_there(NETWORK.0) {
            return None;
        }
        // Without this, there is no Wi-Fi in the device or it is off by a switch.
        self.get(NETWORK, NETWORK.0, "WirelessHardwareEnabled")
            .filter(|usable| *usable)?;
        self.get(NETWORK, NETWORK.0, "WirelessEnabled")
    }

    fn adapters(&self) -> Vec<String> {
        if !self.is_there(BLUEZ) {
            return Vec::new();
        }
        let manager = Some("org.freedesktop.DBus.ObjectManager");
        let call = self
            .0
            .call_method(Some(BLUEZ), "/", manager, "GetManagedObjects", &());
        let Ok(reply) = block_on(call) else {
            return Vec::new();
        };
        let objects: Objects = reply.body().deserialize().unwrap_or_default();
        let adapters = objects
            .into_iter()
            .filter(|(_, has)| has.contains_key(ADAPTER));
        adapters.map(|(path, _)| path.to_string()).collect()
    }

    fn bluetooth(&self) -> Option<bool> {
        let adapters = self.adapters();
        let on = |path: &String| self.get((BLUEZ, path), ADAPTER, "Powered");
        let all: Vec<bool> = adapters.iter().filter_map(on).collect();
        (!all.is_empty()).then(|| all.contains(&true))
    }
}

/// The light of the tablet's own screen.
struct Backlight {
    dir: PathBuf,
    most: f64,
}

impl Backlight {
    fn find(dir: &Path) -> Option<Self> {
        // The kernel recommends this order.
        let rank = |dir: &Path| {
            let kind = fs::read_to_string(dir.join("type")).unwrap_or_default();
            let order = ["firmware", "platform", "raw"];
            order.iter().position(|known| *known == kind.trim())
        };
        let all = fs::read_dir(dir).ok()?.flatten().map(|entry| entry.path());
        let dir = all.min_by_key(|dir| (rank(dir).unwrap_or(9), dir.clone()))?;
        let most = number(&dir.join("max_brightness")).filter(|most| *most > 0.0)?;
        Some(Self { dir, most })
    }

    /// Eyes notice small differences in the dark, so half of the way is a quarter of the light.
    fn level(&self) -> Option<f64> {
        let light = number(&self.dir.join("brightness"))? / self.most;
        Some(light.clamp(0.0, 1.0).sqrt())
    }

    fn set(&self, level: f64, bus: Option<&Bus>) {
        let light = level.clamp(0.0, 1.0).powi(2).max(DARKEST);
        let light = (light * self.most).round().max(1.0) as u32;
        // Some systems let users write to the file. The others have logind for this.
        if fs::write(self.dir.join("brightness"), light.to_string()).is_ok() {
            return;
        }
        let name = self.dir.file_name().unwrap_or_default().to_string_lossy();
        let Some(bus) = bus else { return };
        let wanted = ("backlight", name.as_ref(), light);
        let call = bus.0.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1/session/auto",
            Some("org.freedesktop.login1.Session"),
            "SetBrightness",
            &wanted,
        );
        if let Err(err) = block_on(call) {
            eprintln!("tap-shell: could not change the brightness: {err}");
        }
    }
}

fn number(path: &Path) -> Option<f64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// The volume of what plays sound now, through the program that comes with WirePlumber.
struct Mixer<'a>(&'a Path);

const SPEAKER: &str = "@DEFAULT_AUDIO_SINK@";

impl Mixer<'_> {
    fn call(&self, args: &[&str]) -> Option<String> {
        let mut command = Command::new(self.0);
        command.args(args).env("LC_ALL", "C");
        command.stdin(Stdio::null()).stderr(Stdio::null());
        let output = command.output().ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        output.status.success().then_some(text)
    }

    fn level(&self) -> Option<f64> {
        parse_volume(&self.call(&["get-volume", SPEAKER])?)
    }

    fn set(&self, level: f64) {
        let volume = format!("{:.2}", level.clamp(0.0, LOUDEST));
        self.call(&["set-volume", SPEAKER, &volume]);
        self.call(&["set-mute", SPEAKER, "0"]);
    }
}

/// Such as `Volume: 0.45 [MUTED]`.
fn parse_volume(text: &str) -> Option<f64> {
    let mut words = text.strip_prefix("Volume:")?.split_whitespace();
    let volume: f64 = words.next()?.parse().ok()?;
    let is_muted = words.next() == Some("[MUTED]");
    Some(if is_muted { 0.0 } else { volume.min(LOUDEST) })
}

#[cfg(test)]
mod tests {
    use std::{os::unix::fs::PermissionsExt, time::Instant};

    use super::*;

    #[test]
    fn volumes_are_read() {
        assert_eq!(parse_volume("Volume: 0.45\n"), Some(0.45));
        assert_eq!(parse_volume("Volume: 0.45 [MUTED]\n"), Some(0.0));
        assert_eq!(parse_volume("Volume: 1.30\n"), Some(1.0));
        assert_eq!(parse_volume("Object not found"), None);
    }

    #[test]
    fn brightness_and_volume_change() {
        let dir = tempfile::tempdir().unwrap();
        let light = dir.path().join("lights/panel");
        fs::create_dir_all(&light).unwrap();
        fs::write(light.join("max_brightness"), "400\n").unwrap();
        fs::write(light.join("brightness"), "100\n").unwrap();
        // Remembers the volume in a file.
        let (mixer, volume) = (dir.path().join("mixer"), dir.path().join("volume"));
        fs::write(&volume, "0.30").unwrap();
        let script = format!(
            "#!/bin/sh\ncase $1 in\nget-volume) echo \"Volume: $(cat {0})\";;\n\
             set-volume) echo $3 > {0};;\nesac\n",
            volume.display()
        );
        fs::write(&mixer, script).unwrap();
        fs::set_permissions(&mixer, fs::Permissions::from_mode(0o755)).unwrap();
        let system = System::start(Sources {
            session_bus: None,
            system_bus: Some("unix:path=/nowhere".into()),
            backlights: dir.path().join("lights"),
            batteries: "/nowhere".into(),
            mixer,
            others: Duration::ZERO,
            ..Sources::default()
        })
        .unwrap();
        let until = |wanted: Levels| {
            let start = Instant::now();
            while system.levels() != Some(wanted) {
                assert!(start.elapsed() < Duration::from_secs(8), "{wanted:?}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let mut levels = Levels {
            brightness: Some(0.5),
            volume: Some(0.3),
            ..Levels::default()
        };
        until(levels);
        for level in [0.1, 0.9, 1.0] {
            system.change(Change::Brightness(level));
            system.change(Change::Volume(level));
        }
        (levels.brightness, levels.volume) = (Some(1.0), Some(1.0));
        until(levels);
        // It never goes dark.
        system.change(Change::Brightness(0.0));
        levels.brightness = Some(0.1);
        until(levels);
    }
}
