//! The light of the tablet's own screen and of monitors.
//!
//! Each has a thread that sleeps until the panel has something to say, or the kernel does about
//! the tablet's own screen. A slow monitor holds up nothing else that way.

use std::{
    borrow::Cow,
    error::Error,
    fs::File,
    os::fd::{AsFd, BorrowedFd},
    path::Path,
};

use rustix::{
    event::{poll, PollFd, PollFlags},
    io::Errno,
};

use crate::{
    bus::{self, Inbox, Outbox},
    system::Sources,
};

mod backlight;
mod monitor;

use backlight::Backlight;
use monitor::{Monitor, Socket};

/// Monitors have the number of their I2C bus plus one.
const BUILT_IN: u32 = 0;
/// A screen should never be black.
const DARKEST: f64 = 0.01;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Screen {
    pub id: u32,
    pub name: String,
    /// Where it is plugged in.
    pub socket: String,
    /// From 0 to 1.
    pub level: f64,
}

/// All screens that have a light to control.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Screens {
    /// The tablet's own comes first.
    pub all: Vec<Screen>,
    /// The one that the slider is for.
    active: u32,
}

impl Screens {
    pub fn active(&self) -> Option<&Screen> {
        self.all.iter().find(|screen| screen.id == self.active)
    }

    pub fn active_mut(&mut self) -> Option<&mut Screen> {
        let active = self.active;
        self.all.iter_mut().find(|screen| screen.id == active)
    }

    pub fn choose(&mut self, id: u32) {
        self.active = id;
        self.settle();
    }

    /// Monitors of the same model also need the name of their socket.
    pub fn title<'a>(&self, screen: &'a Screen) -> Cow<'a, str> {
        let is_twin = |other: &Screen| other.id != screen.id && other.name == screen.name;
        if self.all.iter().any(is_twin) {
            return format!("{} ({})", screen.name, screen.socket).into();
        }
        screen.name.as_str().into()
    }

    pub fn apply(&mut self, news: News) {
        let id = match &news {
            News::Is(screen) => screen.id,
            News::Gone(id) => *id,
        };
        self.all.retain(|screen| screen.id != id);
        if let News::Is(screen) = news {
            let at = self.all.partition_point(|other| other.id < id);
            self.all.insert(at, screen);
        }
        self.settle();
    }

    /// Forget those that are not plugged in anymore.
    pub fn keep(&mut self, service: Option<&Service>) {
        let is_there = |screen: &Screen| service.is_some_and(|it| it.has(screen.id));
        self.all.retain(is_there);
        self.settle();
    }

    /// There always is an active one if there are any.
    fn settle(&mut self) {
        if self.active().is_none() {
            self.active = self.all.first().map_or(BUILT_IN, |screen| screen.id);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum News {
    Is(Screen),
    /// Nothing controls it anymore, or nothing ever did.
    Gone(u32),
}

/// It ends when this is dropped, after all changes are done.
pub struct Service {
    /// For each screen. `None` is the end.
    changes: Vec<(u32, Outbox<Option<f64>>)>,
    inbox: Inbox<News>,
}

impl Service {
    pub fn start(sources: &Sources) -> Result<Self, Box<dyn Error>> {
        let (outbox, inbox) = bus::channel()?;
        let mut service = Self {
            changes: Vec::new(),
            inbox,
        };
        let built_in = Backlight::find(&sources.backlights, sources.system_bus.clone());
        if let Some(mut light) = built_in {
            let screen = Screen {
                id: BUILT_IN,
                name: "Built-in display".into(),
                ..Screen::default()
            };
            if let Some(level) = light.level() {
                // The panel has a place for it from the start.
                let first = News::Is(Screen {
                    level,
                    ..screen.clone()
                });
                outbox.send(first.clone());
                service.add(BUILT_IN, &outbox, move |changes, outbox| {
                    run(&mut light, &screen, Some(first), &changes, &outbox);
                })?;
            }
        }
        for socket in Socket::all(&sources.connectors) {
            let devices = sources.devices.clone();
            let id = socket.bus + 1;
            service.add(id, &outbox, move |changes, outbox| {
                run_monitor(&socket, id, &devices, &changes, &outbox);
            })?;
        }
        Ok(service)
    }

    /// Start the thread of a screen.
    fn add(
        &mut self,
        id: u32,
        outbox: &Outbox<News>,
        work: impl FnOnce(Inbox<Option<f64>>, Outbox<News>) + Send + 'static,
    ) -> std::io::Result<()> {
        let (changes, for_light) = bus::channel()?;
        let outbox = outbox.clone();
        std::thread::Builder::new()
            .name("brightness".into())
            .spawn(move || work(for_light, outbox))?;
        self.changes.push((id, changes));
        Ok(())
    }

    /// Whether this screen is plugged in.
    fn has(&self, id: u32) -> bool {
        self.changes.iter().any(|(known, _)| *known == id)
    }

    /// From 0 to 1.
    pub fn change(&self, id: u32, level: f64) {
        if let Some((_, changes)) = self.changes.iter().find(|(known, _)| *known == id) {
            changes.send(Some(level));
        }
    }

    /// What happened since the last call.
    pub fn updates(&self) -> Vec<News> {
        self.inbox.updates()
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        for (_, changes) in &self.changes {
            changes.send(None);
        }
    }
}

/// Readable when there is something new.
impl AsFd for Service {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.inbox.as_fd()
    }
}

/// Something with a brightness.
trait Light {
    /// From 0 to 1. `None` once it is gone.
    fn level(&mut self) -> Option<f64>;
    fn set(&mut self, level: f64) -> Result<(), Box<dyn Error>>;
    /// Wait until it is ready for the next change.
    fn rest(&self) {}
    /// A file that the kernel signals after each change, if there is one.
    fn signal(&self) -> Option<&File> {
        None
    }
}

fn run_monitor(
    socket: &Socket,
    id: u32,
    devices: &Path,
    changes: &Inbox<Option<f64>>,
    outbox: &Outbox<News>,
) {
    let name = &socket.name;
    let monitor = Monitor::open(devices, socket.bus).unwrap_or_else(|err| {
        eprintln!("tap-shell: cannot control the brightness of {name}: {err}");
        None
    });
    let Some(mut monitor) = monitor else {
        return outbox.send(News::Gone(id));
    };
    let screen = Screen {
        id,
        name: socket.model().unwrap_or_else(|| name.clone()),
        socket: name.clone(),
        level: 0.0,
    };
    run(&mut monitor, &screen, None, changes, outbox);
}

/// `told` is what the panel knows already.
fn run(
    light: &mut impl Light,
    screen: &Screen,
    mut told: Option<News>,
    changes: &Inbox<Option<f64>>,
    outbox: &Outbox<News>,
) {
    let mut is_ending = false;
    loop {
        let mut news = changes.updates();
        if !news.is_empty() {
            light.rest();
            // The finger may have moved on meanwhile.
            news.extend(changes.updates());
        }
        is_ending |= news.contains(&None);
        // Only the last position of a finger counts.
        if let Some(level) = news.into_iter().flatten().last() {
            if let Err(err) = light.set(level) {
                let name = &screen.name;
                eprintln!("tap-shell: could not change the brightness of {name}: {err}");
            }
            // The panel already shows the change, so it has to hear what came of it.
            told = None;
            continue;
        }
        if is_ending {
            return;
        }
        let Some(level) = light.level() else {
            return outbox.send(News::Gone(screen.id));
        };
        let news = News::Is(Screen {
            level,
            ..screen.clone()
        });
        if told.as_ref() != Some(&news) {
            told = Some(news.clone());
            outbox.send(news);
        }
        if let Err(err) = wait(light.signal(), changes.as_fd()) {
            eprintln!("tap-shell: the brightness slider stopped: {err}");
            return;
        }
    }
}

/// Sleep until the light changes or `changes` has something.
fn wait(signal: Option<&File>, changes: BorrowedFd<'_>) -> rustix::io::Result<()> {
    let mut waiting = vec![PollFd::from_borrowed_fd(changes, PollFlags::IN)];
    waiting.extend(signal.map(|signal| PollFd::new(signal, PollFlags::PRI)));
    match poll(&mut waiting, None) {
        Ok(_) | Err(Errno::INTR) => Ok(()),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        time::{Duration, Instant},
    };

    use super::*;

    fn light(dir: &Path) -> PathBuf {
        let light = dir.join("panel");
        fs::create_dir_all(&light).unwrap();
        fs::write(light.join("max_brightness"), "400\n").unwrap();
        fs::write(light.join("brightness"), "100\n").unwrap();
        fs::write(light.join("actual_brightness"), "100\n").unwrap();
        light
    }

    fn start(dir: &Path) -> Service {
        Service::start(&Sources {
            system_bus: Some("unix:path=/nowhere".into()),
            backlights: dir.into(),
            connectors: dir.join("connectors"),
            ..Sources::default()
        })
        .unwrap()
    }

    #[test]
    fn brightness_changes() {
        let dir = tempfile::tempdir().unwrap();
        light(dir.path());
        let service = start(dir.path());
        let level = || match service.updates().pop() {
            Some(News::Is(screen)) => Some(screen.level),
            _ => None,
        };
        assert_eq!(level(), Some(0.5));
        let until = |wanted: f64| {
            let start = Instant::now();
            while level() != Some(wanted) {
                assert!(start.elapsed() < Duration::from_secs(8), "{wanted}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        for level in [0.1, 0.9, 1.0] {
            service.change(BUILT_IN, level);
        }
        until(1.0);
        // It never goes dark.
        service.change(BUILT_IN, 0.0);
        until(0.1);
    }

    #[test]
    fn a_change_is_made_even_if_the_panel_closes() {
        let dir = tempfile::tempdir().unwrap();
        let light = light(dir.path());
        let service = start(dir.path());
        service.change(BUILT_IN, 1.0);
        drop(service);
        let start = Instant::now();
        while fs::read_to_string(light.join("brightness")).unwrap() != "400" {
            assert!(start.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn there_may_be_no_light() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!start(dir.path()).has(BUILT_IN));
        assert!(!start(&dir.path().join("nowhere")).has(BUILT_IN));
    }

    #[test]
    fn a_monitor_that_cannot_be_used_is_not_listed() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("connectors/card1-DP-1");
        fs::create_dir_all(socket.join("i2c-7")).unwrap();
        fs::write(socket.join("status"), "connected\n").unwrap();
        let service = Service::start(&Sources {
            backlights: "/nowhere".into(),
            connectors: dir.path().join("connectors"),
            devices: dir.path().into(),
            ..Sources::default()
        })
        .unwrap();
        assert!(service.has(8));
        let start = Instant::now();
        while service.updates() != [News::Gone(8)] {
            assert!(start.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn there_always_is_an_active_screen() {
        let screen = |id, socket: &str| {
            News::Is(Screen {
                id,
                name: "DELL".into(),
                socket: socket.into(),
                level: 0.5,
            })
        };
        let mut screens = Screens::default();
        let active = |screens: &Screens| screens.active().map(|screen| screen.id);
        screens.apply(screen(9, "DP-1"));
        assert_eq!(screens.title(&screens.all[0]), "DELL");
        // Another one does not take its place.
        screens.apply(screen(3, "DP-2"));
        assert_eq!(active(&screens), Some(9));
        let titles: Vec<_> = screens.all.iter().map(|it| screens.title(it)).collect();
        assert_eq!(titles, ["DELL (DP-2)", "DELL (DP-1)"]);
        screens.apply(News::Gone(9));
        assert_eq!(active(&screens), Some(3));
        screens.keep(None);
        assert_eq!(active(&screens), None);
    }
}
