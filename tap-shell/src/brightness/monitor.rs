//! The light of a monitor, over the DDC/CI protocol on its cable.
//!
//! Monitors do not tell about changes, so the level is read once.

use std::{
    error::Error,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, Instant},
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

/// Talks to a monitor no faster than it can listen. Only who has more to say waits for it.
struct Line<D> {
    device: D,
    ready_at: Instant,
}

impl<D: I2CDevice> Line<D> {
    fn new(device: D) -> Self {
        Self {
            device,
            ready_at: Instant::now(),
        }
    }

    fn write(&mut self, message: &[u8]) -> Result<(), D::Error> {
        self.rest();
        let result = self.device.write(message);
        self.ready_at = Instant::now() + PAUSE;
        result
    }

    fn read(&mut self, answer: &mut [u8]) -> Result<(), D::Error> {
        self.rest();
        self.device.read(answer)
    }
}

impl<D> Line<D> {
    fn rest(&self) {
        sleep(self.ready_at.saturating_duration_since(Instant::now()));
    }
}

/// Whoever gets the bus next does not know about the last message.
impl<D> Drop for Line<D> {
    fn drop(&mut self) {
        self.rest();
    }
}

pub(super) struct Monitor<D = LinuxI2CDevice> {
    /// This comes before the lock, which has to stay until the monitor is ready again.
    line: Line<D>,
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
        let mut line = Line::new(LinuxI2CDevice::new(&path, ADDRESS)?);
        Ok(read(&mut line).map(|(now, most)| Self {
            line,
            _lock: lock,
            most,
            level: Some(level(now, most)),
        }))
    }
}

impl<D: I2CDevice> Light for Monitor<D>
where
    D::Error: 'static,
{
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
            result = self.line.write(&message);
            if result.is_ok() {
                self.level = Some(level(light, self.most));
                return Ok(());
            }
        }
        // It is gone. Asking it for its level would fail in the same way.
        self.level = None;
        Ok(result?)
    }

    fn rest(&self) {
        self.line.rest();
    }
}

fn level(now: u16, most: u16) -> f64 {
    (f64::from(now) / f64::from(most)).min(1.0)
}

/// The brightness and the most that it can be.
fn read(line: &mut Line<impl I2CDevice>) -> Option<(u16, u16)> {
    let question = message([0x51, 0x82, 0x01, BRIGHTNESS, 0]);
    (0..TRIES).find_map(|_| {
        let is_asked = line.write(&question).is_ok();
        let mut answer = [0; 11];
        let is_read = is_asked && line.read(&mut answer).is_ok();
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

    /// Counts messages, and misses the first few.
    struct Fake {
        misses: usize,
        writes: usize,
    }

    impl I2CDevice for Fake {
        type Error = io::Error;

        fn write(&mut self, _: &[u8]) -> io::Result<()> {
            self.writes += 1;
            if self.writes > self.misses {
                Ok(())
            } else {
                Err(io::ErrorKind::NotConnected.into())
            }
        }

        fn read(&mut self, _: &mut [u8]) -> io::Result<()> {
            unreachable!()
        }
        fn smbus_write_quick(&mut self, _: bool) -> io::Result<()> {
            unreachable!()
        }
        fn smbus_read_block_data(&mut self, _: u8) -> io::Result<Vec<u8>> {
            unreachable!()
        }
        fn smbus_read_i2c_block_data(&mut self, _: u8, _: u8) -> io::Result<Vec<u8>> {
            unreachable!()
        }
        fn smbus_write_block_data(&mut self, _: u8, _: &[u8]) -> io::Result<()> {
            unreachable!()
        }
        fn smbus_write_i2c_block_data(&mut self, _: u8, _: &[u8]) -> io::Result<()> {
            unreachable!()
        }
        fn smbus_process_block(&mut self, _: u8, _: &[u8]) -> io::Result<Vec<u8>> {
            unreachable!()
        }
    }

    fn monitor(misses: usize) -> Monitor<Fake> {
        Monitor {
            line: Line::new(Fake { misses, writes: 0 }),
            _lock: tempfile::tempfile().unwrap(),
            most: 100,
            level: Some(1.0),
        }
    }

    #[test]
    fn only_the_next_message_waits() {
        let mut monitor = monitor(0);
        monitor.set(0.5).unwrap();
        assert!(Instant::now() < monitor.line.ready_at);
        let ready_at = monitor.line.ready_at;
        monitor.set(0.6).unwrap();
        assert!(Instant::now() >= ready_at);
        assert_eq!(monitor.level(), Some(0.6));
        // The bus is not free before the monitor is.
        let ready_at = monitor.line.ready_at;
        drop(monitor);
        assert!(Instant::now() >= ready_at);
    }

    #[test]
    fn a_monitor_that_misses_every_message_is_gone() {
        let mut slow = monitor(TRIES - 1);
        slow.set(0.5).unwrap();
        assert_eq!(slow.level(), Some(0.5));
        let mut gone = monitor(usize::MAX);
        assert!(gone.set(0.5).is_err());
        assert_eq!(gone.level(), None);
        assert_eq!(gone.line.device.writes, TRIES);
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
