//! Bluetooth devices, through BlueZ.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender};
use futures_util::{
    future::LocalBoxFuture, pin_mut, select, stream::FuturesUnordered, FutureExt, StreamExt,
};
use zbus::{interface, zvariant::OwnedObjectPath, Connection, DBusError};

use super::{read, wait_until, Bluetooth, Link, Numbers, Objects, Properties, Service, CALM};

const NAME: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const AGENTS: &str = "org.bluez.AgentManager1";
/// Where BlueZ asks for numbers and the like.
const AGENT_PATH: &str = "/org/tapwm/shell/agent";

/// There is time to type a number on both sides.
const PAIRING: Duration = Duration::from_secs(90);
const CONNECTING: Duration = Duration::from_secs(30);

/// What a device is, for its symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    Sound,
    Keyboard,
    Mouse,
    Phone,
    Computer,
    Gamepad,
    #[default]
    Other,
}

impl Kind {
    /// From the name of an icon.
    fn of(icon: &str) -> Self {
        match icon {
            "input-keyboard" => Self::Keyboard,
            "input-mouse" | "input-tablet" => Self::Mouse,
            "input-gaming" => Self::Gamepad,
            "phone" => Self::Phone,
            "computer" => Self::Computer,
            icon if icon.starts_with("audio-") => Self::Sound,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Device {
    pub id: u32,
    pub name: String,
    pub kind: Kind,
    pub paired: bool,
    pub link: Link,
    /// In percent.
    pub battery: Option<u8>,
}

/// What it takes to go on with pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Need {
    /// The device should show the same number.
    Compare(String),
    /// This has to be typed on the device.
    Type(String),
    /// The device shows a number, or has a fixed one.
    Number,
    Pin,
    Consent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub device: u32,
    pub need: Need,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Turn(bool),
    /// Whether to look for devices.
    Look(bool),
    /// Pair with it first if necessary.
    Connect(u32),
    Disconnect(u32),
    Forget(u32),
    /// `None` to stop pairing, or what was typed.
    Answer(Option<String>),
}

/// What BlueZ gets to hear if there is no answer.
#[derive(Debug, DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum Refusal {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
}

struct Asked {
    device: OwnedObjectPath,
    need: Need,
    /// Without this, BlueZ goes on by itself.
    answer: Option<Sender<Option<String>>>,
}

/// Asks what BlueZ wants to know, or `None` when it does not any more.
struct Agent(Sender<Option<Asked>>);

impl Agent {
    async fn ask(&self, device: OwnedObjectPath, need: Need) -> Result<String, Refusal> {
        let (answer, answered) = async_channel::bounded(1);
        let answer = Some(answer);
        let asked = Asked {
            device,
            need,
            answer,
        };
        let _ = self.0.send(Some(asked)).await;
        let answer = answered.recv().await.ok().flatten();
        answer.ok_or_else(|| Refusal::Rejected("nobody agreed".into()))
    }

    async fn show(&self, device: OwnedObjectPath, text: String) {
        let asked = Asked {
            device,
            need: Need::Type(text),
            answer: None,
        };
        let _ = self.0.send(Some(asked)).await;
    }
}

#[interface(name = "org.bluez.Agent1")]
impl Agent {
    async fn request_pin_code(&self, device: OwnedObjectPath) -> Result<String, Refusal> {
        self.ask(device, Need::Pin).await
    }

    async fn display_pin_code(&self, device: OwnedObjectPath, pin: String) {
        self.show(device, pin).await;
    }

    async fn request_passkey(&self, device: OwnedObjectPath) -> Result<u32, Refusal> {
        let number = self.ask(device, Need::Number).await?;
        let number = number.trim().parse();
        number.map_err(|_| Refusal::Rejected("that is no number".into()))
    }

    /// This comes again with each key that was typed there.
    async fn display_passkey(&self, device: OwnedObjectPath, number: u32, _typed: u16) {
        self.show(device, six(number)).await;
    }

    async fn request_confirmation(
        &self,
        device: OwnedObjectPath,
        number: u32,
    ) -> Result<(), Refusal> {
        self.ask(device, Need::Compare(six(number))).await.map(drop)
    }

    async fn request_authorization(&self, device: OwnedObjectPath) -> Result<(), Refusal> {
        self.ask(device, Need::Consent).await.map(drop)
    }

    /// Only the device that is being paired can ask this.
    async fn authorize_service(&self, _device: OwnedObjectPath, _service: String) {}

    async fn cancel(&self) {
        let _ = self.0.send(None).await;
    }

    async fn release(&self) {}
}

fn six(number: u32) -> String {
    format!("{number:06}")
}

struct Work<'a> {
    service: Service<'a>,
    numbers: Numbers<OwnedObjectPath>,
    /// All of them, with whether they are on.
    adapters: Vec<(OwnedObjectPath, bool)>,
    devices: Vec<(OwnedObjectPath, Device)>,
    /// Those that something is done with.
    busy: HashSet<u32>,
    pairing: Option<u32>,
    /// To be paired once that has ended, which takes a moment after someone refuses it.
    next: Option<u32>,
    failures: HashSet<u32>,
    asked: Option<Asked>,
    looks: bool,
    /// This one looks for devices because of us.
    looking: Option<OwnedObjectPath>,
}

type Attempt<'a> = LocalBoxFuture<'a, (u32, zbus::Result<()>)>;

pub async fn run(
    connection: &Connection,
    commands: Receiver<Command>,
    tell: impl Fn(Bluetooth),
) -> zbus::Result<()> {
    let service = Service {
        connection,
        name: NAME,
        root: "/",
        paths: "/org/bluez",
    };
    let (questions, asked) = async_channel::unbounded();
    let agent = Agent(questions);
    connection.object_server().at(AGENT_PATH, agent).await?;
    let (heard, _listening) = service.listen().await?;
    let mut work = Work {
        service,
        numbers: Numbers::default(),
        adapters: Vec::new(),
        devices: Vec::new(),
        busy: HashSet::new(),
        pairing: None,
        next: None,
        failures: HashSet::new(),
        asked: None,
        looks: false,
        looking: None,
    };
    let mut attempts: FuturesUnordered<Attempt> = FuturesUnordered::new();
    let (commands, heard, asked) = (commands.fuse(), heard.fuse(), asked.fuse());
    pin_mut!(commands, heard, asked);
    let mut last = None;
    let mut read_at = Some(Instant::now());
    loop {
        let mut rest = wait_until(read_at);
        select! {
            command = commands.next() => {
                // BlueZ stops looking and pairing when the connection ends.
                let Some(command) = command else { return Ok(()) };
                if let Some(attempt) = work.perform(command, connection).await {
                    attempts.push(attempt);
                }
                read_at = Some(Instant::now());
            }
            // Strengths change all the time, and other things do not have to be as quick.
            _ = heard.select_next_some() => {
                read_at = read_at.or_else(|| Some(Instant::now() + CALM));
            }
            question = asked.select_next_some() => {
                work.ask(question);
                read_at = Some(Instant::now());
            }
            (id, result) = attempts.select_next_some() => {
                work.finished(id, result);
                if let Some(next) = work.next.take_if(|_| work.pairing.is_none()) {
                    let connect = Command::Connect(next);
                    attempts.extend(work.perform(connect, connection).await);
                }
                read_at = Some(Instant::now());
            }
            _ = rest => {}
        }
        if read_at.is_some_and(|time| time <= Instant::now()) {
            read_at = None;
            work.read().await;
            work.look().await;
            let news = work.list();
            if last.as_ref() != Some(&news) {
                last = Some(news.clone());
                tell(news);
            }
        }
    }
}

impl<'a> Work<'a> {
    /// Learn how everything is now.
    async fn read(&mut self) {
        let objects = self.service.objects().await.unwrap_or_default();
        self.adapters = adapters(&objects);
        if let Some(looking) = &self.looking {
            // It stops when it is turned off.
            let is_on = |(path, on): &(OwnedObjectPath, bool)| path == looking && *on;
            if !self.adapters.iter().any(is_on) {
                self.looking = None;
            }
        }
        let is_on = |adapter: &OwnedObjectPath| {
            let on = |(path, on): &(OwnedObjectPath, bool)| path == adapter && *on;
            self.adapters.iter().any(on)
        };
        let mut found: Vec<_> = objects
            .iter()
            .filter_map(|(path, has)| {
                let properties = has.get(DEVICE)?;
                let adapter = read(properties, "Adapter")?;
                let battery = has.get(BATTERY);
                let battery = battery.and_then(|battery| read(battery, "Percentage"));
                let device = device(properties, battery)?;
                is_on(&adapter).then(|| (path.clone(), device))
            })
            .collect();
        // So that numbers do not depend on chance.
        found.sort_by(|(a, _), (b, _)| a.as_str().cmp(b.as_str()));
        for (path, device) in &mut found {
            device.id = self.numbers.of(path);
            // While pairing, BlueZ already calls it connected.
            if self.busy.contains(&device.id) || self.next == Some(device.id) {
                device.link = Link::Joining;
            } else if device.link == Link::On {
                self.failures.remove(&device.id);
            } else if self.failures.contains(&device.id) {
                device.link = Link::Failed;
            }
        }
        self.devices = found;
    }

    fn list(&self) -> Bluetooth {
        let question = self.asked.as_ref().map(|asked| {
            let known = self.devices.iter().find(|(path, _)| *path == asked.device);
            Question {
                device: known.map_or(u32::MAX, |(_, device)| device.id),
                need: asked.need.clone(),
            }
        });
        let on = self.adapters.iter().any(|(_, on)| *on);
        Bluetooth {
            on: (!self.adapters.is_empty()).then_some(on),
            devices: self.devices.iter().map(|(_, d)| d.clone()).collect(),
            question,
        }
    }

    /// Look for devices, or stop that. Pairing works better without.
    async fn look(&mut self) {
        let wants = self.looks && self.pairing.is_none();
        if !wants {
            if let Some(adapter) = self.looking.take() {
                let stop = self.service.call(&adapter, (ADAPTER, "StopDiscovery"), &());
                let _ = stop.await;
            }
        } else if self.looking.is_none() {
            let on = self.adapters.iter().find(|(_, on)| *on);
            let Some((adapter, _)) = on.cloned() else {
                return;
            };
            let start = self
                .service
                .call(&adapter, (ADAPTER, "StartDiscovery"), &());
            match start.await {
                Ok(_) => self.looking = Some(adapter),
                Err(err) => eprintln!("tap-shell: could not look for Bluetooth devices: {err}"),
            }
        }
    }

    async fn perform(
        &mut self,
        command: Command,
        connection: &'a Connection,
    ) -> Option<Attempt<'a>> {
        match command {
            Command::Turn(on) => {
                for (adapter, _) in &self.adapters {
                    self.service.set(adapter, ADAPTER, "Powered", on).await;
                }
            }
            Command::Look(looks) => self.looks = looks,
            Command::Connect(id) => {
                let known = self.devices.iter().find(|(_, device)| device.id == id);
                let (path, is_paired) =
                    known.map(|(path, device)| (path.clone(), device.paired))?;
                if self.busy.contains(&id) {
                    return None;
                }
                if !is_paired && self.pairing.is_some() {
                    self.next = Some(id);
                    return None;
                }
                self.failures.remove(&id);
                self.busy.insert(id);
                if !is_paired {
                    self.pairing = Some(id);
                    self.look().await;
                }
                let service = Service {
                    connection,
                    ..self.service
                };
                let attempt = async move { (id, connect(&service, &path, is_paired).await) };
                return Some(attempt.boxed_local());
            }
            Command::Disconnect(id) => {
                let path = self.numbers.get(id)?;
                let call = self.service.call(&path, (DEVICE, "Disconnect"), &());
                complain(call.await);
            }
            Command::Forget(id) => {
                let path = self.numbers.get(id)?;
                self.failures.remove(&id);
                // The path of a device is below that of its adapter.
                let (adapter, _) = path.rsplit_once('/')?;
                let call = self.service.call(adapter, (ADAPTER, "RemoveDevice"), &path);
                complain(call.await);
            }
            Command::Answer(answer) => {
                let is_no = answer.is_none();
                let asked = self.asked.take();
                if let Some(to) = asked.and_then(|asked| asked.answer) {
                    let _ = to.try_send(answer);
                }
                if let Some(id) = self.pairing.filter(|_| is_no) {
                    // That is no failure.
                    self.busy.remove(&id);
                    let path = self.numbers.get(id)?;
                    let call = self.service.call(&path, (DEVICE, "CancelPairing"), &());
                    let _ = call.await;
                }
            }
        }
        None
    }

    fn ask(&mut self, question: Option<Asked>) {
        let pairing = self.pairing.and_then(|id| self.numbers.get(id));
        // Dropping a question refuses it.
        self.asked = question.filter(|asked| Some(&asked.device) == pairing.as_ref());
    }

    fn finished(&mut self, id: u32, result: zbus::Result<()>) {
        if self.pairing == Some(id) {
            self.pairing = None;
            self.asked = None;
        }
        let was_wanted = self.busy.remove(&id);
        if let Err(err) = result {
            if was_wanted {
                eprintln!("tap-shell: could not connect a Bluetooth device: {err}");
                self.failures.insert(id);
            }
        }
    }
}

fn complain<T>(result: zbus::Result<T>) {
    if let Err(err) = result {
        eprintln!("tap-shell: BlueZ could not do that: {err}");
    }
}

async fn connect(service: &Service<'_>, path: &str, is_paired: bool) -> zbus::Result<()> {
    if !is_paired {
        let agent = (super::object_path(AGENT_PATH)?, "KeyboardDisplay");
        let sign_up = service.call("/org/bluez", (AGENTS, "RegisterAgent"), &agent);
        // It may be there from the last time.
        let _ = sign_up.await;
        let pair = service.call_for(PAIRING, path, (DEVICE, "Pair"), &());
        if let Err(err) = pair.await {
            let _ = service.call(path, (DEVICE, "CancelPairing"), &()).await;
            return Err(err);
        }
        // From now on it may connect by itself.
        service.set(path, DEVICE, "Trusted", true).await;
    }
    let connect = service.call_for(CONNECTING, path, (DEVICE, "Connect"), &());
    connect.await.map(drop)
}

fn adapters(objects: &Objects) -> Vec<(OwnedObjectPath, bool)> {
    let on = |has: &HashMap<String, Properties>| read(has.get(ADAPTER)?, "Powered");
    let adapters = objects.iter();
    let adapters = adapters.filter_map(|(path, has)| Some((path.clone(), on(has)?)));
    let mut adapters: Vec<_> = adapters.collect();
    adapters.sort_by(|(a, _), (b, _)| a.as_str().cmp(b.as_str()));
    adapters
}

/// Those that say nothing about themselves are left out, as nobody could tell what they are.
fn device(properties: &Properties, battery: Option<u8>) -> Option<Device> {
    let paired = read(properties, "Paired").unwrap_or(false);
    let is_connected = read(properties, "Connected").unwrap_or(false);
    if !properties.contains_key("Name") && !paired {
        return None;
    }
    let name: String = read(properties, "Alias").or_else(|| read(properties, "Address"))?;
    let icon: Option<String> = read(properties, "Icon");
    Some(Device {
        id: 0,
        name: tapdraw::tidy(&name),
        kind: icon.map_or(Kind::Other, |icon| Kind::of(&icon)),
        paired,
        link: if is_connected { Link::On } else { Link::Off },
        battery: battery.filter(|_| is_connected),
    })
}
