//! The light of a monitor, over the DDC/CI protocol on its cable.
//!
//! Monitors do not tell about changes, so the level is read once.

use std::{
    error::Error,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    thread::sleep,
    time::Duration,
};

use i2cdev::{core::I2CDevice, linux::LinuxI2CDevice};
use rustix::fs::{flock, FlockOperation};
use tapdraw::edid;

use super::{Light, DARKEST};

/// Where monitors listen on the bus.
const ADDRESS: u16 = 0x37;
/// The same as the first byte of what is written to them, which counts in the checksum.
const TO_MONITOR: u8 = 0x6e;
/// The first byte of an answer counts as this in the checksum.
const TO_COMPUTER: u8 = 0x50;
/// The number of the brightness among everything that can be set.
const BRIGHTNESS: u8 = 0x10;
/// Monitors need this long after each message.
const PAUSE: Duration = Duration::from_millis(50);
/// They miss some messages.
const TRIES: usize = 4;

/// Where a monitor is plugged in.
pub(super) struct Socket {
    dir: PathBuf,
    /// The number of its I2C bus.
    pub bus: u32,
    /// Such as `DP-1`.
    pub name: String,
}

impl Socket {
    /// All that have a monitor, one for each bus. This asks the kernel only, which is quick.
    pub(super) fn all(dir: &Path) -> Vec<Self> {
        let entries = fs::read_dir(dir).into_iter().flatten().flatten();
        let mut all: Vec<Self> = entries
            .filter_map(|entry| Self::at(&entry.path()))
            .collect();
        all.sort_by(|a, b| (a.bus, &a.name).cmp(&(b.bus, &b.name)));
        all.dedup_by_key(|socket| socket.bus);
        all
    }

    fn at(dir: &Path) -> Option<Self> {
        // Such as `card1-DP-1`.
        let (_, name) = dir.file_name()?.to_str()?.split_once('-')?;
        let is_built_in = ["eDP", "LVDS", "DSI"].iter().any(|it| name.starts_with(it));
        let status = fs::read_to_string(dir.join("status")).ok()?;
        if is_built_in || status.trim() != "connected" {
            return None;
        }
        Some(Self {
            dir: dir.into(),
            bus: bus(dir)?,
            name: name.into(),
        })
    }

    /// What the monitor calls itself.
    pub(super) fn model(&self) -> Option<String> {
        edid::model(&fs::read(self.dir.join("edid")).ok()?)
    }
}

/// DisplayPort has a bus of its own, and `ddc` can be another one that does not work for it.
fn bus(dir: &Path) -> Option<u32> {
    let number = |path: &Path| {
        path.file_name()?
            .to_str()?
            .strip_prefix("i2c-")?
            .parse()
            .ok()
    };
    let entries = fs::read_dir(dir).ok()?.flatten();
    entries
        .filter_map(|entry| number(&entry.path()))
        .min()
        .or_else(|| number(&fs::read_link(dir.join("ddc")).ok()?))
}

/// Wait until nobody else uses the bus, and keep it until the file is closed. The panel can open
/// again while the thread from the last time still talks to the monitor. ddcutil does this too.
fn lock(path: &Path) -> io::Result<File> {
    let file = File::open(path)?;
    flock(&file, FlockOperation::LockExclusive)?;
    Ok(file)
}

pub(super) struct Monitor {
    device: LinuxI2CDevice,
    _lock: File,
    most: u16,
    /// As it was read or set last.
    level: Option<f64>,
}

impl Monitor {
    /// `devices` is `/dev`. `None` if the monitor does not answer.
    pub(super) fn open(devices: &Path, bus: u32) -> io::Result<Option<Self>> {
        let path = devices.join(format!("i2c-{bus}"));
        let lock = lock(&path)?;
        let mut device = LinuxI2CDevice::new(&path, ADDRESS)?;
        Ok(read(&mut device).map(|(now, most)| Self {
            device,
            _lock: lock,
            most,
            level: Some(level(now, most)),
        }))
    }
}

impl Light for Monitor {
    fn level(&mut self) -> Option<f64> {
        self.level
    }

    fn set(&mut self, wanted: f64) -> Result<(), Box<dyn Error>> {
        let light = wanted.clamp(0.0, 1.0).max(DARKEST);
        let light = (light * f64::from(self.most)).round().max(1.0) as u16;
        let [high, low] = light.to_be_bytes();
        let message = message([0x51, 0x84, 0x03, BRIGHTNESS, high, low, 0]);
        let mut result = Ok(());
        for _ in 0..TRIES {
            result = self.device.write(&message);
            sleep(PAUSE);
            if result.is_ok() {
                self.level = Some(level(light, self.most));
                return Ok(());
            }
        }
        // It may be gone.
        self.level = read(&mut self.device).map(|(now, most)| level(now, most));
        Ok(result?)
    }
}

fn level(now: u16, most: u16) -> f64 {
    (f64::from(now) / f64::from(most)).min(1.0)
}

/// The brightness and the most that it can be.
fn read(device: &mut impl I2CDevice) -> Option<(u16, u16)> {
    let question = message([0x51, 0x82, 0x01, BRIGHTNESS, 0]);
    (0..TRIES).find_map(|_| {
        let is_asked = device.write(&question).is_ok();
        sleep(PAUSE);
        let mut answer = [0; 11];
        let is_read = is_asked && device.read(&mut answer).is_ok();
        is_read.then(|| parse(&answer)).flatten()
    })
}

/// Put the checksum in the last byte. The second one is 0x80 and the number of bytes between them.
fn message<const LENGTH: usize>(mut message: [u8; LENGTH]) -> [u8; LENGTH] {
    if let [content @ .., last] = &mut message[..] {
        *last = checksum(TO_MONITOR, content);
    }
    message
}

fn parse(answer: &[u8; 11]) -> Option<(u16, u16)> {
    let [_, 0x88, 0x02, 0, BRIGHTNESS, _, most @ .., _] = answer else {
        return None;
    };
    let [most_high, most_low, now_high, now_low] = *most;
    let most = u16::from_be_bytes([most_high, most_low]);
    let now = u16::from_be_bytes([now_high, now_low]);
    let is_whole = checksum(TO_COMPUTER, &answer[..10]) == answer[10];
    (is_whole && most > 0).then_some((now, most))
}

fn checksum(start: u8, bytes: &[u8]) -> u8 {
    bytes.iter().fold(start, |sum, byte| sum ^ byte)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn messages_are_as_in_the_standard() {
        let question = message([0x51, 0x82, 0x01, 0x10, 0]);
        assert_eq!(question, [0x51, 0x82, 0x01, 0x10, 0xac]);
        let half = message([0x51, 0x84, 0x03, 0x10, 0, 50, 0]);
        assert_eq!(half, [0x51, 0x84, 0x03, 0x10, 0, 50, 0x9a]);
    }

    #[test]
    fn only_whole_answers_count() {
        let good = [0x6e, 0x88, 0x02, 0, 0x10, 0, 0, 100, 0, 50, 0xf2];
        assert_eq!(parse(&good), Some((50, 100)));
        // Damaged, about something else, not supported, and busy.
        for (at, byte) in [(9, 51), (4, 0x12), (3, 1), (1, 0x80)] {
            let mut bad = good;
            bad[at] = byte;
            if at != 9 {
                bad[10] = checksum(TO_COMPUTER, &bad[..10]);
            }
            assert_eq!(parse(&bad), None, "{at}");
        }
    }

    #[test]
    fn only_one_uses_a_bus() {
        let bus = tempfile::NamedTempFile::new().unwrap();
        let other = File::open(bus.path()).unwrap();
        let can_lock = || flock(&other, FlockOperation::NonBlockingLockExclusive).is_ok();
        let first = lock(bus.path()).unwrap();
        assert!(!can_lock());
        drop(first);
        assert!(can_lock());
    }

    #[test]
    fn finds_the_bus_of_each_monitor() {
        let dir = tempfile::tempdir().unwrap();
        let add = |name: &str, status: &str, ddc: Option<&str>| {
            let dir = dir.path().join(name);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("status"), format!("{status}\n")).unwrap();
            if let Some(ddc) = ddc {
                symlink(format!("../../{ddc}"), dir.join("ddc")).unwrap();
            }
            dir
        };
        add("card1-eDP-1", "connected", Some("i2c-1"));
        add("card1-HDMI-A-1", "connected", Some("i2c-2"));
        let port = add("card1-DP-1", "connected", Some("i2c-3"));
        for bus in ["i2c-15", "i2c-14"] {
            fs::create_dir(port.join(bus)).unwrap();
        }
        add("card1-DP-2", "disconnected", Some("i2c-4"));
        add("card1-DP-3", "connected", None);
        // On the same bus as another one.
        add("card1-HDMI-A-2", "connected", Some("i2c-2"));
        let mut edid = [0; 128];
        edid[72..90].copy_from_slice(b"\0\0\0\xfc\0DELL U2720Q\n ");
        fs::write(port.join("edid"), edid).unwrap();

        let all = Socket::all(dir.path());
        let names: Vec<_> = all.iter().map(|it| (it.bus, it.name.as_str())).collect();
        assert_eq!(names, [(2, "HDMI-A-1"), (14, "DP-1")]);
        assert_eq!(all[0].model(), None);
        assert_eq!(all[1].model().as_deref(), Some("DELL U2720Q"));
    }
}
