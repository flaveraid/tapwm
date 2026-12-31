//! The light of the tablet's own screen.
//!
//! The kernel tells about every change, whoever made it. A thread sleeps until that or the
//! panel has something to say.

use std::{
    error::Error,
    fs::{self, File},
    os::{
        fd::{AsFd, BorrowedFd},
        unix::fs::FileExt,
    },
    path::{Path, PathBuf},
    time::Duration,
};

use rustix::{
    event::{poll, PollFd, PollFlags},
    io::Errno,
};
use zbus::{block_on, Connection};

use crate::{
    bus::{self, Inbox, Outbox},
    system::Sources,
};

/// The screen should never be black.
const DARKEST: f64 = 0.01;
/// If logind does not answer for this long, it is stuck.
const PATIENCE: Duration = Duration::from_secs(1);

/// It ends when this is dropped, after all changes are done.
pub struct Service {
    /// `None` is the end.
    changes: Outbox<Option<f64>>,
    inbox: Inbox<f64>,
}

impl Service {
    /// `None` without a light to control.
    pub fn start(sources: &Sources) -> Result<Option<Self>, Box<dyn Error>> {
        let Some(mut light) = Backlight::find(&sources.backlights) else {
            return Ok(None);
        };
        let Some(level) = light.level() else {
            return Ok(None);
        };
        let (changes, for_light) = bus::channel()?;
        let (outbox, inbox) = bus::channel()?;
        // The panel has a place for it from the start.
        outbox.send(level);
        let mut logind = Logind {
            address: sources.system_bus.clone(),
            connection: None,
        };
        std::thread::Builder::new()
            .name("brightness".into())
            .spawn(move || run(&mut light, &mut logind, &for_light, &outbox, level))?;
        Ok(Some(Self { changes, inbox }))
    }

    /// From 0 to 1.
    pub fn change(&self, level: f64) {
        self.changes.send(Some(level));
    }

    /// The level, if there is news since the last call.
    pub fn update(&self) -> Option<f64> {
        self.inbox.updates().pop()
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.changes.send(None);
    }
}

/// Readable when there is something new.
impl AsFd for Service {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.inbox.as_fd()
    }
}

fn run(
    light: &mut Backlight,
    logind: &mut Logind,
    changes: &Inbox<Option<f64>>,
    outbox: &Outbox<f64>,
    level: f64,
) {
    let mut told = Some(level);
    let mut is_ending = false;
    loop {
        let news = changes.updates();
        is_ending |= news.contains(&None);
        // Only the last position of a finger counts.
        if let Some(level) = news.into_iter().flatten().last() {
            if let Err(err) = light.set(level, logind) {
                eprintln!("tap-shell: could not change the brightness: {err}");
            }
            // The panel already shows the change, so it has to hear what came of it.
            told = None;
            continue;
        }
        if is_ending {
            return;
        }
        let level = light.level();
        if level != told {
            told = level;
            level.into_iter().for_each(|level| outbox.send(level));
        }
        if let Err(err) = light.wait(changes.as_fd()) {
            eprintln!("tap-shell: the brightness slider stopped: {err}");
            return;
        }
    }
}

struct Backlight {
    dir: PathBuf,
    most: f64,
    /// The file that the kernel signals after each change.
    signal: Option<File>,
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
        let signal = File::open(dir.join("actual_brightness")).ok();
        Some(Self { dir, most, signal })
    }

    /// Eyes notice small differences in the dark, so half of the way is a quarter of the light.
    fn level(&mut self) -> Option<f64> {
        // Reading it makes the kernel signal the next change. This fails once the light is gone.
        self.signal
            .take_if(|signal| signal.read_at(&mut [0; 16], 0).is_err());
        let light = number(&self.dir.join("brightness"))? / self.most;
        Some(light.clamp(0.0, 1.0).sqrt())
    }

    /// Sleep until the light changes or `changes` has something.
    fn wait(&self, changes: BorrowedFd<'_>) -> rustix::io::Result<()> {
        let mut waiting = vec![PollFd::from_borrowed_fd(changes, PollFlags::IN)];
        let signal = self.signal.as_ref();
        waiting.extend(signal.map(|signal| PollFd::new(signal, PollFlags::PRI)));
        match poll(&mut waiting, None) {
            Ok(_) | Err(Errno::INTR) => Ok(()),
            Err(err) => Err(err),
        }
    }

    fn set(&self, level: f64, logind: &mut Logind) -> zbus::Result<()> {
        let light = level.clamp(0.0, 1.0).powi(2).max(DARKEST);
        let light = (light * self.most).round().max(1.0) as u32;
        // Some systems let users write to the file. The others have logind for this.
        if fs::write(self.dir.join("brightness"), light.to_string()).is_ok() {
            return Ok(());
        }
        let name = self.dir.file_name().unwrap_or_default().to_string_lossy();
        logind.set_brightness(&name, light)
    }
}

/// logind or elogind, which is only asked if there is no other way.
struct Logind {
    address: Option<String>,
    connection: Option<Connection>,
}

impl Logind {
    fn set_brightness(&mut self, name: &str, light: u32) -> zbus::Result<()> {
        let bus = match &self.connection {
            Some(bus) => bus,
            None => {
                let builder = bus::system(self.address.as_deref())?;
                let bus = block_on(builder.method_timeout(PATIENCE).build())?;
                self.connection.insert(bus)
            }
        };
        let wanted = ("backlight", name, light);
        let call = bus.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1/session/auto",
            Some("org.freedesktop.login1.Session"),
            "SetBrightness",
            &wanted,
        );
        block_on(call).map(drop)
    }
}

fn number(path: &Path) -> Option<f64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    fn light(dir: &Path) -> PathBuf {
        let light = dir.join("panel");
        fs::create_dir_all(&light).unwrap();
        fs::write(light.join("max_brightness"), "400\n").unwrap();
        fs::write(light.join("brightness"), "100\n").unwrap();
        fs::write(light.join("actual_brightness"), "100\n").unwrap();
        light
    }

    fn start(dir: &Path) -> Option<Service> {
        Service::start(&Sources {
            system_bus: Some("unix:path=/nowhere".into()),
            backlights: dir.into(),
            ..Sources::default()
        })
        .unwrap()
    }

    #[test]
    fn brightness_changes() {
        let dir = tempfile::tempdir().unwrap();
        light(dir.path());
        let service = start(dir.path()).unwrap();
        assert_eq!(service.update(), Some(0.5));
        let until = |wanted: f64| {
            let start = Instant::now();
            while service.update() != Some(wanted) {
                assert!(start.elapsed() < Duration::from_secs(8), "{wanted}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        for level in [0.1, 0.9, 1.0] {
            service.change(level);
        }
        until(1.0);
        // It never goes dark.
        service.change(0.0);
        until(0.1);
    }

    #[test]
    fn a_change_is_made_even_if_the_panel_closes() {
        let dir = tempfile::tempdir().unwrap();
        let light = light(dir.path());
        let service = start(dir.path()).unwrap();
        service.change(1.0);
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
        assert!(start(dir.path()).is_none());
        assert!(start(&dir.path().join("nowhere")).is_none());
    }
}
