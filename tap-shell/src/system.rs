//! Brightness, volume and power profiles, and turning the computer off.
//!
//! This only runs while the panel is open, in a thread of its own, as other programs can take
//! long to answer. It looks every now and then instead of waiting for messages, because
//! nobody sees the difference in that time.

use std::{
    error::Error,
    fs,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        mpsc::{self, RecvTimeoutError},
        Arc,
    },
    time::Duration,
};

use rustix::event::{eventfd, EventfdFlags};
use tapdraw::Library;
use zbus::{block_on, connection::Builder, Connection};

use crate::profiles::{Profile, Profiles, Service};
use monitors::Monitors;

mod monitors;

/// How often to look for changes that came from elsewhere.
const PAUSE: Duration = Duration::from_secs(2);
/// A service that does not answer for this long is stuck.
const PATIENCE: Duration = Duration::from_secs(1);
/// The screen should never be black, and louder than this distorts.
const DARKEST: f64 = 0.01;
const LOUDEST: f64 = 1.0;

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
    /// The outputs of the graphics card, and what controls the monitors on them.
    pub connectors: PathBuf,
    pub ddcutil: PathBuf,
    /// The settings app.
    pub settings: PathBuf,
    /// Opens a page in the browser.
    pub browser: PathBuf,
    /// Where certificates for networks may be.
    pub downloads: Option<PathBuf>,
    /// How long another program has to be the first that shows notifications.
    pub others: Duration,
    /// Where apps are installed.
    pub apps: Library,
    /// Keeps the apps that were used last. `None` if there is no place for that.
    pub recent: Option<PathBuf>,
    /// Keeps what is pinned to Home.
    pub pinned: Option<PathBuf>,
    /// Keeps the Home widget layout and All apps groups.
    pub home: Option<PathBuf>,
    /// Program used to fetch weather (normally `curl`). `None` disables network fetches.
    pub weather: Option<PathBuf>,
    /// Keeps what airplane mode turned off.
    pub airplane: Option<PathBuf>,
    /// Keeps when the on-screen keyboard came up by itself, while it does not.
    pub show_keys: Option<PathBuf>,
    /// Keeps which tray icons are on the bar.
    pub tray: Option<PathBuf>,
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
            connectors: "/sys/class/drm".into(),
            ddcutil: "ddcutil".into(),
            settings: "tap-settings".into(),
            browser: "xdg-open".into(),
            downloads: tapdraw::user_folder("DOWNLOAD", "Downloads"),
            others: Duration::from_secs(5),
            apps: Library::system(),
            pinned: state_dir().map(|dir| dir.join("tap-shell/pinned.toml")),
            home: state_dir().map(|dir| dir.join("tap-shell/home.toml")),
            weather: Some("curl".into()),
            recent: state_dir().map(|dir| dir.join("tap-shell/recent-apps")),
            airplane: state_dir().map(|dir| dir.join("tap-shell/airplane-mode")),
            show_keys: state_dir().map(|dir| dir.join("tap-shell/show-keys")),
            tray: state_dir().map(|dir| dir.join("tap-shell/pinned-tray-icons")),
        }
    }
}

/// Something else that shows a picture, or plays or records sound.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Output {
    pub id: u32,
    pub name: String,
    /// From 0 to 1.
    pub level: f64,
}

/// How everything is set. `None` is for what this tablet does not have.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Levels {
    /// These two are from 0 to 1. This one is of the tablet's own screen.
    pub brightness: Option<f64>,
    /// Of what plays sound now.
    pub volume: Option<f64>,
    /// Other monitors.
    pub monitors: Vec<Output>,
    pub speakers: Vec<Output>,
    /// Which of them plays sound.
    pub speaker: Option<u32>,
    /// The same for what records sound.
    pub input: Option<f64>,
    pub microphones: Vec<Output>,
    pub microphone: Option<u32>,
    pub profiles: Option<Profiles>,
    pub can: Can,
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
    Brightness(f64),
    /// Of another monitor.
    Monitor(u32, f64),
    Volume(f64),
    /// Of what records sound.
    Input(f64),
    /// Play or record sound here.
    Sound(u32),
    Profile(Profile),
    Sleep,
    Reboot,
    PowerOff,
}

impl Change {
    /// Whether nothing is left of this once the other one is done.
    fn is_undone_by(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Monitor(id, _), Self::Monitor(other, _)) => id == other,
            // One can be for a speaker and the other for a microphone.
            (Self::Sound(id), Self::Sound(other)) => id == other,
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }
}

/// Whatever is waiting. Only the last position of a finger counts.
fn waiting(first: Change, changes: &mpsc::Receiver<Change>) -> Vec<Change> {
    let mut all = vec![first];
    for change in changes.try_iter() {
        all.retain(|old| !old.is_undone_by(&change));
        all.push(change);
    }
    all
}

/// What is new from the threads.
enum News {
    /// Everything but the other monitors.
    Levels(Levels),
    Monitors(Vec<Output>),
}

/// Where the threads put it.
#[derive(Clone)]
struct Teller {
    sender: mpsc::Sender<News>,
    news: Arc<OwnedFd>,
}

impl Teller {
    fn tell(&self, news: News) {
        if self.sender.send(news).is_ok() {
            let _ = rustix::io::write(&self.news, &1_u64.to_ne_bytes());
        }
    }
}

/// It ends when this is dropped, after all changes are done.
pub struct System {
    changes: mpsc::Sender<Change>,
    /// Monitors can take a second for an answer, which should not hold up the rest.
    monitors: mpsc::Sender<Change>,
    received: mpsc::Receiver<News>,
    news: Arc<OwnedFd>,
}

impl System {
    pub fn start(sources: Sources) -> Result<Self, Box<dyn Error>> {
        let news = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        let news = Arc::new(news);
        let (sender, received) = mpsc::channel();
        let teller = Teller {
            sender,
            news: news.clone(),
        };
        let (changes, for_all) = mpsc::channel();
        let (monitors, for_monitors) = mpsc::channel();
        let start = |name: &str, run: Box<dyn FnOnce() + Send>| {
            std::thread::Builder::new().name(name.into()).spawn(run)
        };
        let (own, own_teller) = (sources.clone(), teller.clone());
        start("system", Box::new(move || run(&own, &for_all, &own_teller)))?;
        start(
            "monitors",
            Box::new(move || run_monitors(&sources, &for_monitors, &teller)),
        )?;
        Ok(Self {
            changes,
            monitors,
            received,
            news,
        })
    }

    pub fn change(&self, change: Change) {
        let to = match change {
            Change::Monitor(..) => &self.monitors,
            _ => &self.changes,
        };
        let _ = to.send(change);
    }

    /// Put what is new since the last call in there. Returns whether anything is, and whether
    /// that is more than monitors.
    pub fn update(&self, levels: &mut Levels) -> (bool, bool) {
        let _ = rustix::io::read(&self.news, &mut [0; 8]);
        let mut is_new = (false, false);
        for news in self.received.try_iter() {
            is_new.0 = true;
            match news {
                News::Levels(new) => {
                    is_new.1 = true;
                    let monitors = std::mem::take(&mut levels.monitors);
                    *levels = Levels { monitors, ..new };
                }
                News::Monitors(monitors) => levels.monitors = monitors,
            }
        }
        is_new
    }
}

/// Readable when there is something new.
impl AsFd for System {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.news.as_fd()
    }
}

fn run(sources: &Sources, changes: &mpsc::Receiver<Change>, teller: &Teller) {
    let bus = Bus::connect(sources.system_bus.as_deref());
    let can = bus.as_ref().map(Bus::can).unwrap_or_default();
    let profiles = bus.as_ref().and_then(|bus| block_on(Service::find(&bus.0)));
    let backlight = Backlight::find(&sources.backlights);
    let mixer = Mixer(&sources.mixer);
    let mut last = None;
    loop {
        let levels = Levels {
            brightness: backlight.as_ref().and_then(Backlight::level),
            profiles: profiles
                .as_ref()
                .and_then(|service| block_on(service.read()).ok()),
            can,
            ..mixer.levels()
        };
        if last.as_ref() != Some(&levels) {
            last = Some(levels.clone());
            teller.tell(News::Levels(levels));
        }
        // After a change, everything gets some time to take effect before the next look.
        loop {
            let first = match changes.recv_timeout(PAUSE) {
                Ok(change) => change,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let mut looks = false;
            for change in waiting(first, changes) {
                let logind = |method| {
                    if let Some(bus) = &bus {
                        bus.logind(method);
                    }
                };
                match change {
                    Change::Brightness(level) => {
                        if let Some(backlight) = &backlight {
                            backlight.set(level, bus.as_ref());
                        }
                    }
                    Change::Monitor(..) => {}
                    Change::Volume(level) => mixer.set(SPEAKER, level),
                    Change::Input(level) => mixer.set(MICROPHONE, level),
                    Change::Sound(id) => {
                        mixer.choose(id);
                        // It has a volume of its own.
                        looks = true;
                    }
                    Change::Profile(profile) => {
                        let result = profiles
                            .as_ref()
                            .map(|service| block_on(service.set(profile)));
                        if let Some(Err(err)) = result {
                            eprintln!("tap-shell: could not change the power profile: {err}");
                        }
                    }
                    Change::Sleep => logind("Suspend"),
                    Change::Reboot => logind("Reboot"),
                    Change::PowerOff => logind("PowerOff"),
                }
                // Whatever comes of it is worth telling, also when it is the same as before.
                last = None;
            }
            if looks {
                break;
            }
        }
    }
}

/// These only change from here, so there is no need to look again.
fn run_monitors(sources: &Sources, changes: &mpsc::Receiver<Change>, teller: &Teller) {
    let monitors = if monitors::are_there(&sources.connectors) {
        Monitors::find(&sources.ddcutil)
    } else {
        Monitors::default()
    };
    teller.tell(News::Monitors(monitors.outputs()));
    while let Ok(first) = changes.recv() {
        for change in waiting(first, changes) {
            if let Change::Monitor(id, level) = change {
                monitors.set(id, level);
            }
        }
    }
}

struct Bus(Connection);

impl Bus {
    fn connect(address: Option<&str>) -> Option<Self> {
        let builder = match address {
            Some(address) => Builder::address(address),
            None => Builder::system(),
        };
        let connection = block_on(builder.ok()?.method_timeout(PATIENCE).build());
        connection.ok().map(Self)
    }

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

/// What plays and records sound, through the program that comes with WirePlumber.
struct Mixer<'a>(&'a Path);

const SPEAKER: &str = "@DEFAULT_AUDIO_SINK@";
const MICROPHONE: &str = "@DEFAULT_AUDIO_SOURCE@";

impl Mixer<'_> {
    fn call(&self, args: &[&str]) -> Option<String> {
        let mut command = Command::new(self.0);
        command.args(args).env("LC_ALL", "C");
        command.stdin(Stdio::null()).stderr(Stdio::null());
        let output = command.output().ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        output.status.success().then_some(text)
    }

    /// The volumes, and everything that can play or record sound.
    fn levels(&self) -> Levels {
        let status = self.call(&["status"]).unwrap_or_default();
        let volume = |all: &[Output], used: Option<u32>, default: &str| {
            let own = all.iter().find(|it| Some(it.id) == used);
            own.map(|own| own.level)
                .or_else(|| parse_volume(&self.call(&["get-volume", default])?))
        };
        let (speakers, speaker) = parse_status(&status, "Sinks");
        let (microphones, microphone) = parse_status(&status, "Sources");
        Levels {
            volume: volume(&speakers, speaker, SPEAKER),
            speakers,
            speaker,
            input: volume(&microphones, microphone, MICROPHONE),
            microphones,
            microphone,
            ..Levels::default()
        }
    }

    fn choose(&self, id: u32) {
        self.call(&["set-default", &id.to_string()]);
    }

    fn set(&self, what: &str, level: f64) {
        let volume = format!("{:.2}", level.clamp(0.0, LOUDEST));
        self.call(&["set-volume", what, &volume]);
        self.call(&["set-mute", what, "0"]);
    }
}

/// Such as `Volume: 0.45 [MUTED]`.
fn parse_volume(text: &str) -> Option<f64> {
    let mut words = text.strip_prefix("Volume:")?.split_whitespace();
    let volume: f64 = words.next()?.trim_end_matches(']').parse().ok()?;
    let is_muted = words.next() == Some("[MUTED]");
    Some(if is_muted { 0.0 } else { volume.min(LOUDEST) })
}

/// The speakers ("Sinks") or microphones ("Sources") in what `wpctl status` says, and which one
/// is in use. They look like
/// ` │  *   49. Built-in Audio Analog Stereo        [vol: 0.40 MUTED]`.
fn parse_status(text: &str, kind: &str) -> (Vec<Output>, Option<u32>) {
    let lines = text.lines().skip_while(|line| *line != "Audio");
    let title = format!("─ {kind}:");
    let lines = lines.skip_while(|line| !line.ends_with(&title)).skip(1);
    let mut used = None;
    let lines = lines.take_while(|line| !line.is_empty() && !line.contains('─'));
    let read = |line: &str| {
        let line = line.trim_start_matches([' ', '│']);
        let (is_used, line) = match line.strip_prefix('*') {
            Some(line) => (true, line.trim_start()),
            None => (false, line),
        };
        let (id, rest) = line.split_once(". ")?;
        let id = id.parse().ok()?;
        let (name, volume) = rest.rsplit_once("[vol: ")?;
        let level = parse_volume(&format!("Volume: {}", volume.replace("MUTED", "[MUTED")))?;
        if is_used {
            used = Some(id);
        }
        Some(Output {
            id,
            name: tapdraw::tidy(name.trim()),
            level,
        })
    };
    let all = lines.filter_map(read).collect();
    (all, used)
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

    /// As wpctl 1.0.5 and others write it.
    const STATUS: &str = "PipeWire 'pipewire-0' [1.0.5, me@tablet, cookie:1]
 └─ Clients:
        33. wpctl                               [1.0.5, me@tablet, pid:5546]

Audio
 ├─ Devices:
 │      42. Built-in Audio                      [alsa]
 │  
 ├─ Sinks:
 │  *   49. Built-in Audio Analog Stereo        [vol: 0.30 MUTED]
 │      64. Dell [best. one]                    [vol: 1.20]
 │  
 ├─ Sources:
 │  *   50. Built-in Audio Analog Stereo        [vol: 1.00]
 │      51. Webcam                              [vol: 0.50]
 │  
 └─ Streams:

Video
 ├─ Sinks:
 │      70. Not for sound                       [vol: 1.00]
";

    #[test]
    fn speakers_and_microphones_are_read() {
        let speaker = |id, name: &str, level| Output {
            id,
            name: name.into(),
            level,
        };
        let all = vec![
            speaker(49, "Built-in Audio Analog Stereo", 0.0),
            speaker(64, "Dell [best. one]", 1.0),
        ];
        assert_eq!(parse_status(STATUS, "Sinks"), (all, Some(49)));
        let all = vec![
            speaker(50, "Built-in Audio Analog Stereo", 1.0),
            speaker(51, "Webcam", 0.5),
        ];
        assert_eq!(parse_status(STATUS, "Sources"), (all, Some(50)));
        assert_eq!(parse_status("", "Sinks"), (Vec::new(), None));
    }

    #[test]
    fn brightness_and_volume_change() {
        let dir = tempfile::tempdir().unwrap();
        let light = dir.path().join("lights/panel");
        fs::create_dir_all(&light).unwrap();
        fs::write(light.join("max_brightness"), "400\n").unwrap();
        fs::write(light.join("brightness"), "100\n").unwrap();
        // Remembers each volume in a file.
        let mixer = dir.path().join("mixer");
        for (name, volume) in [
            ("@DEFAULT_AUDIO_SINK@", "0.30"),
            ("@DEFAULT_AUDIO_SOURCE@", "0.60"),
        ] {
            fs::write(dir.path().join(name), volume).unwrap();
        }
        let script = format!(
            "#!/bin/sh\ncase $1 in\nget-volume) echo \"Volume: $(cat {0}/$2)\";;\n\
             set-volume) echo $3 > {0}/$2;;\n*) false;;\nesac\n",
            dir.path().display()
        );
        fs::write(&mixer, script).unwrap();
        fs::set_permissions(&mixer, fs::Permissions::from_mode(0o755)).unwrap();
        let system = System::start(Sources {
            session_bus: None,
            system_bus: Some("unix:path=/nowhere".into()),
            backlights: dir.path().join("lights"),
            batteries: "/nowhere".into(),
            mixer,
            connectors: "/nowhere".into(),
            others: Duration::ZERO,
            ..Sources::default()
        })
        .unwrap();
        let mut now = Levels::default();
        let mut until = |wanted: &Levels| {
            let start = Instant::now();
            while !system.update(&mut now).1 || now != *wanted {
                assert!(start.elapsed() < Duration::from_secs(8), "{wanted:?}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let mut levels = Levels {
            brightness: Some(0.5),
            volume: Some(0.3),
            input: Some(0.6),
            ..Levels::default()
        };
        until(&levels);
        for level in [0.1, 0.9, 1.0] {
            system.change(Change::Brightness(level));
            system.change(Change::Volume(level));
            system.change(Change::Input(level / 2.0));
        }
        (levels.brightness, levels.volume, levels.input) = (Some(1.0), Some(1.0), Some(0.5));
        until(&levels);
        // It never goes dark.
        system.change(Change::Brightness(0.0));
        levels.brightness = Some(0.1);
        until(&levels);
    }
}
