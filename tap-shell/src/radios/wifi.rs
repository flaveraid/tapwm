//! Networks, through NetworkManager.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use async_channel::Receiver;
use futures_util::{pin_mut, select, StreamExt};
use zbus::{
    message::Message,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
    Connection,
};

use super::{
    account::{self, Account},
    read, wait_until, Link, Numbers, Objects, Properties, Secret, Service, Wifi, CALM, PATIENCE,
};

const NAME: &str = "org.freedesktop.NetworkManager";
const PATH: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const SAVED: &str = "org.freedesktop.NetworkManager.Settings.Connection";
/// Whether this user may add a network for everyone on this computer.
const FOR_ALL: &str = "org.freedesktop.NetworkManager.settings.modify.system";

/// These parts of the settings of a network.
const SECTION: &str = "802-11-wireless";
const SECURITY: &str = "802-11-wireless-security";

/// How often to look for networks while the list is open.
const SCAN: Duration = Duration::from_secs(10);
/// How often to look for a hidden network, and for how long. It only answers to its name, and
/// may miss that.
const SEARCH: Duration = Duration::from_secs(4);
const SEARCH_ENDS: Duration = Duration::from_secs(20);
/// An access point that has not let this device in after this long does not like the password.
/// With WPA3, NetworkManager would go on trying for more than a minute.
const LET_IN: Duration = Duration::from_secs(35);
/// Then there still has to be an address.
const GIVE_UP: Duration = Duration::from_secs(60);

/// NetworkManager may leave another network before it answers.
const JOIN_PATIENCE: Duration = Duration::from_secs(25);

/// Numbers of NetworkManager for what a device is and how it is.
const IS_WIFI: u32 = 2;
const GETS_ADDRESS: u32 = 70;
const ACTIVATED: u32 = 100;
const FAILED: u32 = 120;
/// Why it failed: there was no password that works, or the access point did not go on.
const MAYBE_PASSWORD: [u32; 3] = [7, 8, 11];
/// How far into the internet a device gets: to a page to sign in on, or everywhere.
const TO_PORTAL: u32 = 2;
const EVERYWHERE: u32 = 4;

/// What it takes to join a network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Lock {
    #[default]
    Open,
    /// Open, but nobody can listen in.
    Private,
    /// WPA or WPA2.
    Password,
    /// WPA3 only.
    Sae,
    /// The name of a user along with the password, as companies and universities have it.
    Account,
    /// Only a certificate will do, or it is too old to be safe.
    Other,
}

impl Lock {
    /// From the flags of an access point.
    fn of(flags: u32, wpa: u32, rsn: u32) -> Self {
        let has = |bit: u32| (wpa | rsn) & bit != 0;
        if has(0x100) {
            Self::Password
        } else if has(0x400) {
            Self::Sae
        } else if has(0x800) {
            Self::Private
        } else if has(0x200) {
            Self::Account
        } else if (wpa | rsn) & !0x1000 != 0 || flags & 1 != 0 {
            Self::Other
        } else {
            Self::Open
        }
    }

    pub fn has_password(self) -> bool {
        matches!(self, Self::Password | Self::Sae)
    }

    /// Whether this can be the password at all.
    pub fn accepts(self, password: &str) -> bool {
        let is_key = password.len() == 64 && password.bytes().all(|b| b.is_ascii_hexdigit());
        match self {
            Self::Password => (8..=63).contains(&password.len()) || is_key,
            _ => !password.is_empty(),
        }
    }

    /// What NetworkManager calls it.
    fn key(self) -> Option<&'static str> {
        match self {
            Self::Password => Some("wpa-psk"),
            Self::Sae => Some("sae"),
            Self::Private => Some("owe"),
            Self::Account => Some("wpa-eap"),
            Self::Open | Self::Other => None,
        }
    }

    /// Whether settings with this kind of security are for such a network.
    fn fits(self, kind: Option<&str>) -> bool {
        let has_account = matches!(kind, Some("wpa-eap" | "wpa-eap-suite-b-192" | "ieee8021x"));
        match self {
            Self::Open => kind.is_none(),
            Self::Account => has_account,
            Self::Password | Self::Sae | Self::Private => kind.is_some() && !has_account,
            Self::Other => kind.is_some(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Network {
    pub id: u32,
    pub name: String,
    /// From 0 to 3.
    pub signal: u8,
    pub lock: Lock,
    /// NetworkManager has settings for it.
    pub known: bool,
    pub link: Link,
    /// Whose account NetworkManager uses there.
    pub user: String,
    pub portal: Portal,
}

/// Whether a network wants something on a page in the browser first, as those of hotels do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Portal {
    #[default]
    No,
    /// It is open, and NetworkManager does not look whether the internet is there.
    Maybe,
    Yes,
}

/// What it takes to get in.
#[derive(Debug, Clone, PartialEq)]
pub enum Login {
    Password(Secret),
    Account(Account),
}

/// How it is with the search for a hidden network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Search {
    Looking,
    Found(u32),
    Missing,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Turn(bool),
    /// Whether to look for networks.
    Look(bool),
    /// Look for a network that hides its name, which is this.
    Find(String),
    /// With a password or an account if it needs a new one.
    Join(u32, Option<Login>),
    Leave(u32),
    Forget(u32),
}

/// What makes a network the same as another.
type Key = (Vec<u8>, Lock);

/// Settings of a network.
#[derive(Debug, Clone, PartialEq)]
struct Saved {
    name: Vec<u8>,
    /// What NetworkManager calls the kind of its security.
    kind: Option<String>,
    user: String,
}

/// A network that was found, and how to get there.
struct Found {
    key: Key,
    point: OwnedObjectPath,
    strength: u8,
}

/// A network that someone chose, until it works or not.
struct Joining {
    id: u32,
    /// Its settings, as soon as there are any.
    saved: Option<OwnedObjectPath>,
    /// These settings are new.
    is_new: bool,
    /// Someone typed one just now.
    has_password: bool,
    is_let_in: bool,
    until: Instant,
}

struct Work<'a> {
    service: Service<'a>,
    numbers: Numbers<Key>,
    on: Option<bool>,
    device: Option<OwnedObjectPath>,
    /// The connection that is there or on the way, and its settings.
    active: Option<(OwnedObjectPath, OwnedObjectPath)>,
    state: u32,
    saved: HashMap<OwnedObjectPath, Saved>,
    found: Vec<Found>,
    joining: Option<Joining>,
    failures: HashMap<u32, Link>,
    /// Hidden networks that someone looked for. The access points only show to those who ask.
    hidden: Vec<Vec<u8>>,
    search: Option<(String, Search)>,
    /// What a new connection may need in the browser.
    portal: Portal,
}

pub async fn run(
    connection: &Connection,
    commands: Receiver<Command>,
    tell: impl Fn(Wifi),
) -> zbus::Result<()> {
    let service = Service {
        connection,
        name: NAME,
        root: "/org/freedesktop",
        paths: PATH,
    };
    let (heard, _listening) = service.listen().await?;
    let mut work = Work {
        service,
        numbers: Numbers::default(),
        on: None,
        device: None,
        active: None,
        state: 0,
        saved: HashMap::new(),
        found: Vec::new(),
        joining: None,
        failures: HashMap::new(),
        hidden: Vec::new(),
        search: None,
        portal: Portal::No,
    };
    let commands = commands.fuse();
    let heard = heard.fuse();
    pin_mut!(commands, heard);
    let mut last = None;
    let mut read_at = Some(Instant::now());
    let mut scan_at = None;
    let mut search_ends = None;
    let mut is_over = false;
    loop {
        // The panel can close before it is clear whether a password works. If it does not,
        // its settings have to go.
        if is_over && work.joining.is_none() {
            return Ok(());
        }
        let give_up = work.joining.as_ref().map(|joining| joining.until);
        let next = [read_at, scan_at, give_up, search_ends]
            .into_iter()
            .flatten()
            .min();
        let mut rest = wait_until(next);
        select! {
            command = commands.next() => match command {
                Some(Command::Look(looks)) => scan_at = looks.then(Instant::now),
                Some(Command::Find(name)) => {
                    work.find(name);
                    let now = Instant::now();
                    (read_at, scan_at) = (Some(now), Some(now));
                    search_ends = Some(now + SEARCH_ENDS);
                }
                Some(command) => {
                    work.perform(command).await;
                    read_at = Some(Instant::now());
                }
                None => {
                    is_over = true;
                    (scan_at, search_ends) = (None, None);
                }
            },
            signal = heard.select_next_some() => {
                if let Some(signal) = signal {
                    work.hear(&signal).await;
                }
                read_at = read_at.or_else(|| Some(Instant::now() + CALM));
            }
            _ = rest => {}
        }
        let now = Instant::now();
        let is_due = |time: Option<Instant>| time.is_some_and(|time| time <= now);
        if is_due(give_up) {
            work.late().await;
            read_at = Some(now);
        }
        if is_due(scan_at) {
            work.scan().await;
            let pause = if work.is_searching() { SEARCH } else { SCAN };
            scan_at = Some(now + pause);
        }
        if is_due(search_ends) {
            search_ends = None;
            work.end_search();
            read_at = Some(now);
        }
        if is_due(read_at) {
            read_at = None;
            work.read().await;
            let news = work.list();
            if last.as_ref() != Some(&news) {
                last = Some(news.clone());
                tell(news);
            }
        }
    }
}

impl Work<'_> {
    /// Learn how everything is now.
    async fn read(&mut self) {
        let objects = self.service.objects().await.unwrap_or_default();
        let manager = objects.iter().find(|(path, _)| path.as_str() == PATH);
        self.on = manager.and_then(|(_, has)| {
            let properties = has.get(NAME)?;
            // Without this, it is off by a switch.
            read::<bool>(properties, "WirelessHardwareEnabled").filter(|usable| *usable)?;
            read(properties, "WirelessEnabled")
        });
        self.read_saved(&objects).await;
        let device = device(&objects);
        self.device = device.map(|(path, ..)| path.clone());
        self.state = device.map_or(0, |(.., state)| state);
        let get = |path: &OwnedObjectPath, interface| objects.get(path)?.get(interface);
        self.active = device.and_then(|(path, ..)| {
            let active: OwnedObjectPath = read(get(path, DEVICE)?, "ActiveConnection")?;
            let saved = read(get(&active, ACTIVE)?, "Connection")?;
            Some((active, saved))
        });
        let can_check = manager.is_some_and(|(_, has)| {
            let says = |name| has.get(NAME).and_then(|has| read(has, name)) == Some(true);
            says("ConnectivityCheckAvailable") && says("ConnectivityCheckEnabled")
        });
        let device_has = device.and_then(|(path, ..)| get(path, DEVICE));
        let reach = ["Ip4Connectivity", "Ip6Connectivity"];
        let reach = reach.map(|name| read::<u32>(device_has?, name));
        self.portal = if reach.contains(&Some(EVERYWHERE)) {
            Portal::No
        } else if reach.contains(&Some(TO_PORTAL)) {
            Portal::Yes
        } else if can_check {
            Portal::No
        } else {
            Portal::Maybe
        };
        let points = device.and_then(|(path, ..)| {
            let points = get(path, WIRELESS)?.get("AccessPoints")?.try_clone().ok()?;
            Vec::<OwnedObjectPath>::try_from(points).ok()
        });
        let points = points.unwrap_or_default().into_iter();
        let points = points.filter_map(|path| {
            let (key, strength) = access_point(get(&path, ACCESS_POINT)?)?;
            let point = path;
            Some(Found {
                key,
                point,
                strength,
            })
        });
        self.found = strongest(points.collect());
        self.look_at_search();

        if let (Some(joining), Some((_, saved))) = (&self.joining, &self.active) {
            if self.state == ACTIVATED && joining.saved.as_ref() == Some(saved) {
                self.joining = None;
            }
        }
    }

    /// The settings of networks. These have to be asked for one by one, so only new ones are.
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
            let wireless = settings.get(SECTION);
            let name = wireless.and_then(|section| bytes(section, "ssid"));
            let text = |section: &str, name| read::<String>(settings.get(section)?, name);
            let is_open = !settings.contains_key(SECURITY);
            // Others get no name, so that they are not asked for again.
            let saved = Saved {
                name: name.unwrap_or_default(),
                kind: (!is_open).then(|| text(SECURITY, "key-mgmt").unwrap_or_default()),
                user: text(account::SECTION, "identity").unwrap_or_default(),
            };
            self.saved.insert(path.clone(), saved);
        }
    }

    async fn settings(
        &self,
        path: &ObjectPath<'_>,
    ) -> zbus::Result<HashMap<String, HashMap<String, OwnedValue>>> {
        let reply = self.service.call(path, (SAVED, "GetSettings"), &()).await?;
        reply.body().deserialize()
    }

    fn saved_for<'s>(&'s self, key: &'s Key) -> impl Iterator<Item = &'s OwnedObjectPath> {
        let own = |saved: &Saved| saved.name == key.0 && key.1.fits(saved.kind.as_deref());
        let saved = self.saved.iter().filter(move |(_, saved)| own(saved));
        saved.map(|(path, _)| path)
    }

    fn list(&mut self) -> Wifi {
        let mut networks = Vec::new();
        for found in &self.found {
            let id = self.numbers.of(&found.key);
            let active = self.active.as_ref().map(|(_, saved)| saved);
            let is_active = self.saved_for(&found.key).any(|path| Some(path) == active);
            let is_chosen = self.joining.as_ref().map(|joining| joining.id) == Some(id);
            let link = if is_active && self.state == ACTIVATED {
                self.failures.remove(&id);
                Link::On
            } else if is_chosen || (is_active && (40..ACTIVATED).contains(&self.state)) {
                Link::Joining
            } else {
                self.failures.get(&id).copied().unwrap_or_default()
            };
            let portal = match self.portal {
                _ if link != Link::On => Portal::No,
                Portal::Maybe if !matches!(found.key.1, Lock::Open | Lock::Private) => Portal::No,
                portal => portal,
            };
            let saved = self.saved_for(&found.key).next();
            networks.push(Network {
                id,
                name: tapdraw::tidy(&String::from_utf8_lossy(&found.key.0)),
                signal: bars(found.strength),
                lock: found.key.1,
                known: saved.is_some(),
                link,
                user: saved.map_or(String::new(), |path| self.saved[path].user.clone()),
                portal,
            });
        }
        Wifi {
            on: self.on,
            networks,
            search: self.search.clone(),
        }
    }

    // ---- Hidden networks ----

    fn find(&mut self, name: String) {
        let bytes = name.as_bytes();
        // One that shows its name needs nothing of this.
        let is_there = self.found.iter().any(|found| found.key.0 == bytes);
        if !is_there && !self.hidden.iter().any(|known| known == bytes) {
            self.hidden.push(bytes.to_vec());
        }
        self.search = Some((name, Search::Looking));
    }

    fn is_searching(&self) -> bool {
        matches!(self.search, Some((_, Search::Looking)))
    }

    /// See whether the network that someone looks for has answered.
    fn look_at_search(&mut self) {
        // It can also be late.
        if let Some((name, state @ (Search::Looking | Search::Missing))) = &mut self.search {
            // The strongest is the first.
            let mut found = self.found.iter();
            if let Some(found) = found.find(|found| found.key.0 == name.as_bytes()) {
                *state = Search::Found(self.numbers.of(&found.key));
            }
        }
    }

    fn end_search(&mut self) {
        if let Some((_, state @ Search::Looking)) = &mut self.search {
            *state = Search::Missing;
        }
    }

    // ---- Getting there ----

    async fn perform(&mut self, command: Command) {
        let result = match command {
            Command::Turn(on) => {
                self.service.set(PATH, NAME, "WirelessEnabled", on).await;
                Ok(())
            }
            Command::Look(_) | Command::Find(_) => Ok(()),
            Command::Join(id, login) => {
                let result = self.join(id, login).await;
                if result.is_err() {
                    self.joining = None;
                    self.failures.insert(id, Link::Failed);
                }
                result
            }
            Command::Leave(id) => self.leave(id).await,
            Command::Forget(id) => self.forget(id).await,
        };
        if let Err(err) = result {
            eprintln!("tap-shell: NetworkManager could not do that: {err}");
        }
    }

    async fn join(&mut self, id: u32, login: Option<Login>) -> zbus::Result<()> {
        // Whatever was on the way before is not wanted any more.
        self.drop_joining().await;
        self.failures.remove(&id);
        let found = self.numbers.get(id).and_then(|key| {
            let found = self.found.iter().find(|found| found.key == key)?;
            Some((key, found.point.clone()))
        });
        let (Some((key, point)), Some(device)) = (found, self.device.clone()) else {
            return Err(zbus::Error::Failure("the network is gone".into()));
        };
        let saved = self.saved_for(&key).next().cloned();
        self.joining = Some(Joining {
            id,
            saved: saved.clone(),
            is_new: false,
            has_password: login.is_some(),
            is_let_in: false,
            until: Instant::now() + LET_IN,
        });
        if let Some(saved) = saved {
            if let Some(login) = &login {
                self.change_login(&saved, login).await?;
            }
            let what = (saved, device, point);
            let method = (NAME, "ActivateConnection");
            self.service
                .call_for(JOIN_PATIENCE, PATH, method, &what)
                .await?;
            return Ok(());
        }
        let mut settings: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
        if let Some(kind) = key.1.key() {
            let security = settings.entry(SECURITY).or_default();
            security.insert("key-mgmt", kind.into());
            if let Some(Login::Password(Secret(password))) = &login {
                security.insert("psk", password.as_str().into());
            }
        }
        if let Some(Login::Account(account)) = &login {
            settings.insert(account::SECTION, account.settings()?);
        }
        if self.hidden.contains(&key.0) {
            // So that it is found again later on.
            let wireless = settings.entry(SECTION).or_default();
            wireless.insert("ssid", key.0.as_slice().into());
            wireless.insert("hidden", true.into());
        }
        if let Some(only) = only_for_user(&self.service).await {
            let connection = settings.entry("connection").or_default();
            connection.insert("permissions", only.into());
        }
        let what = (settings, device, point);
        let method = (NAME, "AddAndActivateConnection");
        let reply = self
            .service
            .call_for(JOIN_PATIENCE, PATH, method, &what)
            .await?;
        let (saved, _): (OwnedObjectPath, OwnedObjectPath) = reply.body().deserialize()?;
        if let Some(joining) = &mut self.joining {
            (joining.saved, joining.is_new) = (Some(saved), true);
        }
        Ok(())
    }

    /// The rest of the settings may come from someone who knows the network, so it stays.
    async fn change_login(&self, saved: &ObjectPath<'_>, login: &Login) -> zbus::Result<()> {
        let mut settings = self.settings(saved).await?;
        let (section, name, Secret(password)) = match login {
            Login::Password(password) => (SECURITY, "psk", password),
            Login::Account(account) => (account::SECTION, "password", &account.password),
        };
        let section = settings.entry(section.into()).or_default();
        let owned = |text: &str| Value::from(text).try_to_owned();
        section.insert(name.into(), owned(password)?);
        // Another desktop may have wanted to keep it itself.
        section.remove(&format!("{name}-flags"));
        if let Login::Account(account) = login {
            section.insert("identity".into(), owned(&account.user)?);
        }
        self.service
            .call(saved, (SAVED, "Update"), &settings)
            .await?;
        Ok(())
    }

    async fn leave(&mut self, id: u32) -> zbus::Result<()> {
        let is_chosen = |joining: &mut Joining| joining.id == id;
        if self.joining.as_mut().is_some_and(is_chosen) {
            self.drop_joining().await;
        }
        let key = self.numbers.get(id);
        let active = self.active.clone().filter(|(_, saved)| {
            let own = key.as_ref().map(|key| self.saved_for(key));
            own.is_some_and(|mut own| own.any(|path| path == saved))
        });
        if let Some((active, _)) = active {
            let method = (NAME, "DeactivateConnection");
            self.service.call(PATH, method, &active).await?;
        }
        Ok(())
    }

    async fn forget(&mut self, id: u32) -> zbus::Result<()> {
        self.failures.remove(&id);
        if self
            .joining
            .as_ref()
            .is_some_and(|joining| joining.id == id)
        {
            self.joining = None;
        }
        let Some(key) = self.numbers.get(id) else {
            return Ok(());
        };
        let own: Vec<_> = self.saved_for(&key).cloned().collect();
        for path in own {
            self.service.call(&path, (SAVED, "Delete"), &()).await?;
        }
        Ok(())
    }

    /// Settings that never worked should not stay behind.
    async fn drop_joining(&mut self) -> Option<u32> {
        let joining = self.joining.take()?;
        if let Some(saved) = joining.saved.filter(|_| joining.is_new) {
            let delete = self.service.call(&saved, (SAVED, "Delete"), &());
            if let Err(err) = delete.await {
                eprintln!("tap-shell: could not remove a network that does not work: {err}");
            }
        }
        Some(joining.id)
    }

    /// The chosen network does not work, for this reason, or because it took too long.
    async fn failed(&mut self, reason: Option<u32>) {
        let is_outside = |joining: &Joining| {
            let key = self.numbers.get(joining.id);
            let is_locked =
                key.is_some_and(|(_, lock)| lock.has_password() || lock == Lock::Account);
            // With WPA3, the reason says nothing about the password. An old one can be wrong as
            // well, but then there are other reasons too.
            let is_likely = joining.has_password || reason.is_none();
            is_locked && is_likely && !joining.is_let_in
        };
        let is_outside = self.joining.as_ref().is_some_and(is_outside) && self.state < GETS_ADDRESS;
        if let Some(id) = self.drop_joining().await {
            let link =
                if is_outside || reason.is_some_and(|reason| MAYBE_PASSWORD.contains(&reason)) {
                    Link::Refused
                } else {
                    Link::Failed
                };
            self.failures.insert(id, link);
        }
    }

    /// Joining the chosen network takes long.
    async fn late(&mut self) {
        let Some(joining) = &mut self.joining else {
            return;
        };
        let active = self.active.clone();
        // NetworkManager can also have gone to another network by itself meanwhile.
        let active = active.filter(|(_, saved)| Some(saved) == joining.saved.as_ref());
        if active.is_some() && self.state >= GETS_ADDRESS && !joining.is_let_in {
            joining.is_let_in = true;
            joining.until = Instant::now() + GIVE_UP;
            return;
        }
        if let Some((active, _)) = active {
            let method = (NAME, "DeactivateConnection");
            let _ = self.service.call(PATH, method, &active).await;
        }
        self.failed(None).await;
    }

    /// Only what does not show later is of interest.
    async fn hear(&mut self, signal: &Message) {
        let header = signal.header();
        let what = (header.interface(), header.member(), header.path());
        let (Some(interface), Some(member), Some(path)) = what else {
            return;
        };
        match (interface.as_str(), member.as_str()) {
            (SAVED, "Updated") => {
                self.saved.retain(|known, _| **known != *path);
            }
            (DEVICE, "StateChanged") => {
                let body = signal.body();
                let state: Option<(u32, u32, u32)> = body.deserialize().ok();
                let is_own = self.device.as_ref().is_some_and(|own| **own == *path);
                if let Some((FAILED, _, reason)) = state.filter(|_| is_own) {
                    self.failed(Some(reason)).await;
                }
            }
            _ => {}
        }
    }

    async fn scan(&self) {
        if let Some(device) = self.device.as_ref().filter(|_| self.on == Some(true)) {
            let mut options: HashMap<&str, Value> = HashMap::new();
            if !self.hidden.is_empty() {
                options.insert("ssids", self.hidden.clone().into());
            }
            // It refuses to do this too often, which does not matter.
            let method = (WIRELESS, "RequestScan");
            let scan = self.service.call_for(PATIENCE, device, method, &options);
            let _ = scan.await;
        }
        // Someone may have signed in since. By itself, NetworkManager only looks every few
        // minutes. The answer takes a while, and the news come without it.
        if self.portal == Portal::Yes {
            if let Err(err) = self.service.send(PATH, (NAME, "CheckConnectivity")).await {
                eprintln!("tap-shell: could not see whether the internet is there: {err}");
            }
        }
    }
}

/// Whom something new may be for, if this user may not add it for everyone. That would take the
/// password of an administrator.
pub(super) async fn only_for_user(service: &Service<'_>) -> Option<Vec<String>> {
    let reply = service.call(PATH, (NAME, "GetPermissions"), &()).await;
    let permissions: Option<HashMap<String, String>> =
        reply.ok().and_then(|reply| reply.body().deserialize().ok());
    if permissions.is_some_and(|all| all.get(FOR_ALL).is_some_and(|may| may == "yes")) {
        return None;
    }
    let user = std::env::var("USER").ok().filter(|user| !user.is_empty())?;
    Some(vec![format!("user:{user}:")])
}

/// The Wi-Fi device that is most in use, and its state.
fn device(objects: &Objects) -> Option<(&OwnedObjectPath, u32)> {
    let devices = objects.iter().filter_map(|(path, has)| {
        let device = has.get(DEVICE)?;
        let is_wifi = read::<u32>(device, "DeviceType") == Some(IS_WIFI);
        is_wifi.then(|| (path, read(device, "State").unwrap_or(0)))
    });
    devices.max_by_key(|(path, state)| (*state, std::cmp::Reverse(path.as_str())))
}

fn bytes(properties: &Properties, name: &str) -> Option<Vec<u8>> {
    let value = properties.get(name)?.try_clone().ok()?;
    Vec::<u8>::try_from(value).ok()
}

fn access_point(point: &Properties) -> Option<(Key, u8)> {
    // Hidden networks have an empty name, or one of zeros.
    let name = bytes(point, "Ssid").filter(|name| name.iter().any(|byte| *byte != 0))?;
    let flags = |name| read::<u32>(point, name).unwrap_or(0);
    let lock = Lock::of(flags("Flags"), flags("WpaFlags"), flags("RsnFlags"));
    Some(((name, lock), read(point, "Strength").unwrap_or(0)))
}

/// Large networks have many access points. Only the best of each counts.
fn strongest(mut all: Vec<Found>) -> Vec<Found> {
    all.sort_by_key(|found| std::cmp::Reverse(found.strength));
    let mut seen = HashSet::new();
    all.retain(|found| seen.insert(found.key.clone()));
    all
}

fn bars(strength: u8) -> u8 {
    match strength {
        0..25 => 0,
        25..50 => 1,
        50..70 => 2,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_come_from_the_flags_of_access_points() {
        assert_eq!(Lock::of(0, 0, 0), Lock::Open);
        // WPA2, and together with WPA3.
        assert_eq!(Lock::of(1, 0, 0x188), Lock::Password);
        assert_eq!(Lock::of(1, 0, 0x588), Lock::Password);
        assert_eq!(Lock::of(1, 0, 0x488), Lock::Sae);
        assert_eq!(Lock::of(1, 0, 0x888), Lock::Private);
        // An open network that has a private twin.
        assert_eq!(Lock::of(0, 0, 0x1000), Lock::Open);
        // For companies, those that take nothing but a certificate, and WEP.
        assert_eq!(Lock::of(1, 0, 0x288), Lock::Account);
        assert_eq!(Lock::of(1, 0, 0x2000), Lock::Other);
        assert_eq!(Lock::of(1, 0, 0), Lock::Other);
    }

    #[test]
    fn passwords_that_cannot_be_right_are_known() {
        assert!(!Lock::Password.accepts("seven77"));
        assert!(Lock::Password.accepts("eight888"));
        assert!(!Lock::Password.accepts(&"g".repeat(64)));
        assert!(Lock::Password.accepts(&"a".repeat(64)));
        assert!(Lock::Sae.accepts("a"));
        assert!(!Lock::Sae.accepts(""));
        assert_eq!(format!("{:?}", Secret("hush".into())), "Secret");
    }

    #[test]
    fn settings_only_fit_networks_of_their_kind() {
        assert!(Lock::Open.fits(None) && !Lock::Password.fits(None));
        assert!(Lock::Password.fits(Some("sae")) && !Lock::Password.fits(Some("wpa-eap")));
        assert!(Lock::Account.fits(Some("wpa-eap")) && !Lock::Account.fits(Some("wpa-psk")));
    }

    #[test]
    fn a_network_is_there_once() {
        let found = |name: &[u8], strength| Found {
            key: (name.to_vec(), Lock::Open),
            point: OwnedObjectPath::default(),
            strength,
        };
        let all = strongest(vec![found(b"a", 20), found(b"b", 50), found(b"a", 80)]);
        let all: Vec<_> = all
            .iter()
            .map(|f| (f.key.0.as_slice(), f.strength))
            .collect();
        assert_eq!(all, [(b"a".as_slice(), 80), (b"b".as_slice(), 50)]);
    }
}
