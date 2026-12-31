//! The light of the tablet's own screen, through the files of the kernel.

use std::{
    error::Error,
    fs::{self, File},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
    time::Duration,
};

use zbus::{block_on, Connection};

use super::Light;
use crate::bus;

/// The screen should never be black.
const DARKEST: f64 = 0.01;
/// If logind does not answer for this long, it is stuck.
const PATIENCE: Duration = Duration::from_secs(1);

pub(super) struct Backlight {
    dir: PathBuf,
    most: f64,
    /// The file that the kernel signals after each change.
    signal: Option<File>,
    logind: Logind,
}

impl Backlight {
    /// `system_bus` is where logind is, if that is not the usual one.
    pub(super) fn find(dir: &Path, system_bus: Option<String>) -> Option<Self> {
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
        let logind = Logind {
            address: system_bus,
            connection: None,
        };
        Some(Self {
            dir,
            most,
            signal,
            logind,
        })
    }
}

impl Light for Backlight {
    /// Eyes notice small differences in the dark, so half of the way is a quarter of the light.
    fn level(&mut self) -> Option<f64> {
        // Reading it makes the kernel signal the next change. This fails once the light is gone.
        self.signal
            .take_if(|signal| signal.read_at(&mut [0; 16], 0).is_err());
        let light = number(&self.dir.join("brightness"))? / self.most;
        Some(light.clamp(0.0, 1.0).sqrt())
    }

    fn set(&mut self, level: f64) -> Result<(), Box<dyn Error>> {
        let light = level.clamp(0.0, 1.0).powi(2).max(DARKEST);
        let light = (light * self.most).round().max(1.0) as u32;
        // Some systems let users write to the file. The others have logind for this.
        if fs::write(self.dir.join("brightness"), light.to_string()).is_ok() {
            return Ok(());
        }
        let name = self.dir.file_name().unwrap_or_default().to_string_lossy();
        Ok(self.logind.set_brightness(&name, light)?)
    }

    fn signal(&self) -> Option<&File> {
        self.signal.as_ref()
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
