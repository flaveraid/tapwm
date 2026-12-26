//! Mobile data, through NetworkManager. ModemManager knows about the SIM cards.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use async_channel::Receiver;
use futures_util::{pin_mut, select, StreamExt};
use zbus::{
    zvariant::{OwnedObjectPath, OwnedValue, Value},
    Connection,
};

use super::{
    read, wait_until, wifi, Link, Mobile, Objects, Properties, Secret, Service, CALM, PATIENCE,
    PROPERTIES,
};

const NAME: &str = "org.freedesktop.NetworkManager";
const PATH: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const SAVED: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const MODEMS: &str = "org.freedesktop.ModemManager1";
const MODEMS_PATH: &str = "/org/freedesktop/ModemManager1";
const MODEM: &str = "org.freedesktop.ModemManager1.Modem";
const MODEM_3GPP: &str = "org.freedesktop.ModemManager1.Modem.Modem3gpp";
const SIM: &str = "org.freedesktop.ModemManager1.Sim";
/// The part of the settings of a connection.
const SECTION: &str = "gsm";

/// Numbers of NetworkManager for what a device is and how it is.
const IS_MODEM: u32 = 8;
const READY: u32 = 30;
const ACTIVATED: u32 = 100;
const FAILED: u32 = 120;
/// A modem that was just turned on can take this long to be ready.
const GET_READY: Duration = Duration::from_secs(40);
/// Modems are slow to answer about SIM cards.
const SIM_PATIENCE: Duration = Duration::from_secs(20);

/// Numbers of ModemManager for what a SIM card waits for.
const PIN: u32 = 2;
const PUK: u32 = 4;
const IS_ESIM: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SimLock {
    #[default]
    Open,
    /// It wants its PIN, and there are this many tries left.
    Pin(Option<u32>),
    /// There were too many wrong ones.
    Puk,
}

/// A SIM card in the tablet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sim {
    /// The number of its slot, from 1 on.
    pub id: u32,
    pub name: String,
    pub is_esim: bool,
    /// The modem uses this one.
    pub is_used: bool,
    pub lock: SimLock,
    pub link: Link,
    /// Such as "5G".
    pub kind: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Turn(bool),
    /// Use the SIM card in this slot.
    Use(u32),
    /// Whether to go on abroad.
    Roam(bool),
    /// The PIN of the SIM card in use.
    Unlock(Secret),
}

/// Settings of a connection.
struct Saved {
    is_mobile: bool,
    stays_home: bool,
}

struct Work<'a> {
    service: Service<'a>,
    modems: Service<'a>,
    enabled: Option<bool>,
    device: Option<OwnedObjectPath>,
    state: u32,
    modem: Option<OwnedObjectPath>,
    /// The SIM card in use.
    sim: Option<OwnedObjectPath>,
    saved: HashMap<OwnedObjectPath, Saved>,
    signal: Option<u8>,
    sims: Vec<Sim>,
    /// It was turned on, and has to connect until then.
    wanted: Option<Instant>,
}

pub async fn run(
    connection: &Connection,
    commands: Receiver<Command>,
    tell: impl Fn(Mobile),
) -> zbus::Result<()> {
    let service = Service {
        connection,
        name: NAME,
        root: "/org/freedesktop",
        paths: PATH,
    };
    let modems = Service {
        connection,
        name: MODEMS,
        root: MODEMS_PATH,
        paths: MODEMS_PATH,
    };
    let (heard, _listening) = service.listen().await?;
    let (heard_modems, _listening_modems) = modems.listen().await?;
    let mut work = Work {
        service,
        modems,
        enabled: None,
        device: None,
        state: 0,
        modem: None,
        sim: None,
        saved: HashMap::new(),
        signal: None,
        sims: Vec::new(),
        wanted: None,
    };
    let commands = commands.fuse();
    let (heard, heard_modems) = (heard.fuse(), heard_modems.fuse());
    pin_mut!(commands, heard, heard_modems);
    let mut last = None;
    let mut read_at = Some(Instant::now());
    let mut is_over = false;
    loop {
        // It still connects when the panel closes right after a tap.
        if is_over && work.wanted.is_none() {
            return Ok(());
        }
        let next = [read_at, work.wanted].into_iter().flatten().min();
        let mut rest = wait_until(next);
        select! {
            command = commands.next() => match command {
                Some(command) => {
                    if let Err(err) = work.perform(command).await {
                        eprintln!("tap-shell: mobile data could not do that: {err}");
                    }
                    read_at = Some(Instant::now());
                }
                None => is_over = true,
            },
            signal = heard.select_next_some() => {
                if let Some(signal) = signal {
                    let header = signal.header();
                    let what = (header.interface(), header.member(), header.path());
                    if let (Some(interface), Some(member), Some(path)) = what {
                        if interface.as_str() == SAVED && member.as_str() == "Updated" {
                            work.saved.retain(|known, _| **known != *path);
                        }
                    }
                }
                read_at = read_at.or_else(|| Some(Instant::now() + CALM));
            }
            _ = heard_modems.select_next_some() => {
                read_at = read_at.or_else(|| Some(Instant::now() + CALM));
            }
            _ = rest => {}
        }
        let now = Instant::now();
        if work.wanted.is_some_and(|until| until <= now) {
            work.wanted = None;
        }
        if read_at.is_some_and(|time| time <= now) {
            read_at = None;
            work.read().await;
            work.connect_if_wanted().await;
            let news = work.list();
            if last.as_ref() != Some(&news) {
                last = Some(news.clone());
                tell(news);
            }
        }
    }
}

type Settings = HashMap<String, HashMap<String, OwnedValue>>;

impl Work<'_> {
    /// Learn how everything is now.
    async fn read(&mut self) {
        let objects = self.service.objects().await.unwrap_or_default();
        let manager = objects.iter().find(|(path, _)| path.as_str() == PATH);
        self.enabled = manager.and_then(|(_, has)| {
            let properties = has.get(NAME)?;
            read::<bool>(properties, "WwanHardwareEnabled").filter(|usable| *usable)?;
            read(properties, "WwanEnabled")
        });
        self.read_saved(&objects).await;
        let device = objects.iter().find_map(|(path, has)| {
            let device = has.get(DEVICE)?;
            (read::<u32>(device, "DeviceType")? == IS_MODEM).then_some((path, device))
        });
        self.device = device.map(|(path, _)| path.clone());
        self.state = device.map_or(0, |(_, device)| read(device, "State").unwrap_or(0));
        let modem = device.and_then(|(_, device)| read::<String>(device, "Udi"));
        self.read_sims(modem.as_deref()).await;
    }

    /// These have to be asked for one by one, so only new ones are.
    async fn read_saved(&mut self, objects: &Objects) {
        let has_settings = |path: &OwnedObjectPath| {
            let has = objects.get(path);
            has.is_some_and(|has| has.contains_key(SAVED))
        };
        self.saved.retain(|path, _| has_settings(path));
        let new = objects.keys().filter(|path| has_settings(path));
        let new: Vec<_> = new.filter(|path| !self.saved.contains_key(*path)).collect();
        for path in new {
            let Ok(settings) = self.settings(path).await else {
                continue;
            };
            let kind = settings
                .get("connection")
                .and_then(|section| read::<String>(section, "type"));
            let own = settings.get(SECTION);
            let saved = Saved {
                is_mobile: kind.as_deref() == Some(SECTION),
                stays_home: own
                    .and_then(|own| read(own, "home-only"))
                    .unwrap_or_default(),
            };
            self.saved.insert(path.clone(), saved);
        }
    }

    async fn settings(&self, path: &OwnedObjectPath) -> zbus::Result<Settings> {
        let reply = self.service.call(path, (SAVED, "GetSettings"), &()).await?;
        reply.body().deserialize()
    }

    /// The first of the connections, which NetworkManager uses if there are several.
    fn connection(&self) -> Option<(&OwnedObjectPath, &Saved)> {
        let own = self.saved.iter().filter(|(_, saved)| saved.is_mobile);
        own.min_by_key(|(path, _)| path.as_str())
    }

    async fn read_sims(&mut self, wanted: Option<&str>) {
        self.sims.clear();
        (self.modem, self.sim) = (None, None);
        let modems = self.modems.objects().await.unwrap_or_default();
        let modem = modems.iter().filter(|(_, has)| has.contains_key(MODEM));
        // The one that NetworkManager uses, or any while it uses none.
        let modem = modem.min_by_key(|(path, _)| (Some(path.as_str()) != wanted, path.as_str()));
        let Some((path, has)) = modem else { return };
        self.modem = Some(path.clone());
        let modem = &has[MODEM];
        let quality = modem
            .get("SignalQuality")
            .and_then(|value| value.try_clone().ok())
            .and_then(|value| <(u32, bool)>::try_from(value).ok());
        self.signal = quality.and_then(bars);
        let is_there = |sim: &OwnedObjectPath| sim.as_str() != "/";
        let used: Option<OwnedObjectPath> = read(modem, "Sim").filter(is_there);
        self.sim = used.clone();
        let slots = modem
            .get("SimSlots")
            .and_then(|value| value.try_clone().ok())
            .and_then(|value| Vec::<OwnedObjectPath>::try_from(value).ok());
        // Modems with a single slot do not have to list it.
        let slots = slots.filter(|slots| slots.iter().any(is_there));
        let slots = slots.unwrap_or_else(|| used.clone().into_iter().collect());
        let network = has
            .get(MODEM_3GPP)
            .and_then(|own| read::<String>(own, "OperatorName"))
            .filter(|name| !name.is_empty());
        for (sim, id) in slots.iter().zip(1..).filter(|(sim, _)| is_there(sim)) {
            let own = self.sim_properties(sim).await;
            let is_esim = read::<u32>(&own, "SimType") == Some(IS_ESIM);
            let is_used = used.as_ref() == Some(sim);
            let name = read::<String>(&own, "OperatorName").filter(|name| !name.is_empty());
            let name = name.or_else(|| network.clone().filter(|_| is_used));
            self.sims.push(Sim {
                id,
                name: tapdraw::tidy(&name.unwrap_or_else(|| format!("SIM {id}"))),
                is_esim,
                is_used,
                lock: if is_used {
                    sim_lock(modem)
                } else {
                    SimLock::Open
                },
                link: if is_used { self.link() } else { Link::Off },
                kind: is_used
                    .then(|| read(modem, "AccessTechnologies").and_then(kind))
                    .flatten(),
            });
        }
    }

    /// ModemManager does not list these along with the modem.
    async fn sim_properties(&self, sim: &OwnedObjectPath) -> Properties {
        let reply = self.modems.call(sim, (PROPERTIES, "GetAll"), &SIM).await;
        let properties = reply.ok().map(|reply| reply.body().deserialize());
        properties.and_then(Result::ok).unwrap_or_default()
    }

    fn link(&self) -> Link {
        match self.state {
            ACTIVATED => Link::On,
            FAILED => Link::Failed,
            state if state > READY && state < ACTIVATED => Link::Joining,
            _ if self.wanted.is_some() => Link::Joining,
            _ => Link::Off,
        }
    }

    fn list(&self) -> Mobile {
        let has_connection = self.connection().is_some();
        // Some modems are gone while they are off.
        let is_there = self.device.is_some() || self.modem.is_some() || has_connection;
        // Without a connection, nothing uses it yet.
        let is_on = |on: bool| on && (has_connection || self.wanted.is_some());
        Mobile {
            on: self.enabled.filter(|_| is_there).map(is_on),
            signal: self.signal,
            sims: self.sims.clone(),
            roams: self.connection().map(|(_, saved)| !saved.stays_home),
        }
    }

    async fn perform(&mut self, command: Command) -> zbus::Result<()> {
        match command {
            Command::Turn(on) => {
                self.service.set(PATH, NAME, "WwanEnabled", on).await;
                self.wanted = on.then(|| Instant::now() + GET_READY);
                if on && self.enabled.is_some() && self.connection().is_none() {
                    self.add_connection().await?;
                }
                Ok(())
            }
            Command::Use(slot) => {
                let Some(modem) = &self.modem else {
                    return Ok(());
                };
                let method = (MODEM, "SetPrimarySimSlot");
                self.modems
                    .call_for(SIM_PATIENCE, modem, method, &slot)
                    .await?;
                // The modem starts again with it.
                if self.enabled == Some(true) && self.connection().is_some() {
                    self.wanted = Some(Instant::now() + GET_READY);
                }
                Ok(())
            }
            Command::Roam(roams) => self.set_roaming(roams).await,
            Command::Unlock(pin) => {
                let Some(sim) = &self.sim else { return Ok(()) };
                let method = (SIM, "SendPin");
                self.modems
                    .call_for(SIM_PATIENCE, sim, method, &pin.0)
                    .await?;
                Ok(())
            }
        }
    }

    /// NetworkManager finds out what the network needs from a list that it has.
    async fn add_connection(&self) -> zbus::Result<()> {
        let id = std::fs::read_to_string("/proc/sys/kernel/random/uuid");
        let id = id.map_err(|err| zbus::Error::InputOutput(err.into()))?;
        let mut settings: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
        let connection = settings.entry("connection").or_default();
        connection.insert("id", "Mobile data".into());
        connection.insert("type", SECTION.into());
        connection.insert("uuid", id.trim().to_string().into());
        if let Some(only) = wifi::only_for_user(&self.service).await {
            connection.insert("permissions", only.into());
        }
        let own = settings.entry(SECTION).or_default();
        own.insert("auto-config", true.into());
        // Going on abroad can cost a lot, so that takes a tap.
        own.insert("home-only", true.into());
        let method = (SETTINGS, "AddConnection");
        self.service.call(SETTINGS_PATH, method, &settings).await?;
        Ok(())
    }

    /// NetworkManager only connects by itself if the settings say so, and not after someone
    /// disconnected it.
    async fn connect_if_wanted(&mut self) {
        if self.wanted.is_none() || self.enabled != Some(true) {
            return;
        }
        if self.state == ACTIVATED {
            self.wanted = None;
        }
        let (Some(device), Some((saved, _))) = (&self.device, self.connection()) else {
            return;
        };
        if self.state != READY {
            return;
        }
        let Ok(any) = super::object_path("/") else {
            return;
        };
        let method = (NAME, "ActivateConnection");
        let what = (saved, device, any);
        let call = self.service.call_for(PATIENCE, PATH, method, &what);
        if let Err(err) = call.await {
            eprintln!("tap-shell: mobile data does not connect: {err}");
        }
        // Once is enough. The rest is up to NetworkManager.
        self.wanted = None;
    }

    async fn set_roaming(&mut self, roams: bool) -> zbus::Result<()> {
        let all = self.saved.iter().filter(|(_, saved)| saved.is_mobile);
        let all: Vec<_> = all.map(|(path, _)| path.clone()).collect();
        for path in all {
            let mut settings = self.settings(&path).await?;
            // Without its passwords, it would lose them.
            let secrets = self.service.call(&path, (SAVED, "GetSecrets"), &SECTION);
            let secrets: Settings = match secrets.await {
                Ok(reply) => reply.body().deserialize()?,
                Err(_) => Settings::new(),
            };
            let own = settings.entry(SECTION.into()).or_default();
            own.extend(secrets.into_values().flatten());
            own.insert("home-only".into(), Value::from(!roams).try_to_owned()?);
            self.service
                .call(&path, (SAVED, "Update"), &settings)
                .await?;
            self.saved.remove(&path);
        }
        // It only counts from the next time that it connects.
        if self.state > READY {
            if let Some(device) = &self.device {
                let method = (DEVICE, "Disconnect");
                self.service
                    .call_for(SIM_PATIENCE, device, method, &())
                    .await?;
                self.wanted = Some(Instant::now() + GET_READY);
            }
        }
        Ok(())
    }
}

/// How many bars there are for what ModemManager says: the percentage, and whether that is recent.
/// Without a report from the modem, it says 0 and not recent.
fn bars(quality: (u32, bool)) -> Option<u8> {
    match quality {
        (0, false) => None,
        (0..=20, _) => Some(0),
        (21..=45, _) => Some(1),
        (46..=70, _) => Some(2),
        _ => Some(3),
    }
}

fn sim_lock(modem: &Properties) -> SimLock {
    let lock: u32 = read(modem, "UnlockRequired").unwrap_or_default();
    let tries = modem
        .get("UnlockRetries")
        .and_then(|value| value.try_clone().ok())
        .and_then(|value| HashMap::<u32, u32>::try_from(value).ok());
    match lock {
        PIN => SimLock::Pin(tries.and_then(|tries| tries.get(&PIN).copied())),
        PUK => SimLock::Puk,
        _ => SimLock::Open,
    }
}

/// From the best of these flags of ModemManager.
fn kind(flags: u32) -> Option<&'static str> {
    let has = |bits: u32| flags != u32::MAX && flags & bits != 0;
    if has(1 << 15) {
        Some("5G")
    } else if has(1 << 14) {
        Some("4G")
    } else if has(0b11_1110_0000) {
        Some("3G")
    } else if has(0b1_1110) {
        Some("2G")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{bars, kind};

    #[test]
    fn a_modem_that_reports_no_strength_is_not_a_weak_one() {
        assert_eq!(bars((0, false)), None);
        assert_eq!(bars((0, true)), Some(0));
        // An old report is still the best there is.
        assert_eq!(bars((15, false)), Some(0));
        assert_eq!(bars((100, true)), Some(3));
    }

    #[test]
    fn the_best_kind_of_network_counts() {
        assert_eq!(kind(1 << 15 | 1 << 14), Some("5G"));
        assert_eq!(kind(1 << 9), Some("3G"));
        assert_eq!(kind(1 << 4), Some("2G"));
        assert_eq!(kind(0), None);
        assert_eq!(kind(u32::MAX), None);
    }
}
