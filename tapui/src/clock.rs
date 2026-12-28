//! The time and the battery. Between minutes, nothing has to run for this.

use std::{
    fs,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::{Path, PathBuf},
};

use jiff::{Timestamp, ZonedDateTime};
use rustix::{
    net::{
        bind,
        netlink::{self, SocketAddrNetlink},
        recv, socket_with, AddressFamily, RecvFlags, SocketFlags, SocketType,
    },
    time::{
        timerfd_create, timerfd_settime, Itimerspec, TimerfdClockId, TimerfdFlags,
        TimerfdTimerFlags, Timespec,
    },
};

use crate::config::Hours;

/// Regions where a day has two halves of twelve hours in everyday use.
const TWELVE: [&str; 6] = ["US", "CA", "AU", "NZ", "IN", "PH"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub percent: u32,
    pub charging: bool,
}

impl Battery {
    /// All batteries of the tablet together, but not those of a mouse or pen.
    fn read(dir: &Path) -> Option<Self> {
        let mut found = Vec::new();
        for supply in fs::read_dir(dir).ok()?.flatten() {
            let read = |name: &str| fs::read_to_string(supply.path().join(name)).ok();
            let is = |name, value| read(name).is_some_and(|text| text.trim() == value);
            if !is("type", "Battery") || is("scope", "Device") {
                continue;
            }
            let percent = read("capacity").and_then(|text| text.trim().parse::<u32>().ok());
            let charging = is("status", "Charging");
            found.extend(percent.map(|percent| (percent.min(100), charging)));
        }
        let count = found.len() as u32;
        (count > 0).then(|| Self {
            percent: found.iter().map(|(percent, _)| percent).sum::<u32>() / count,
            charging: found.iter().any(|(_, charging)| *charging),
        })
    }
}

/// What there is to show.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Now {
    pub time: String,
    pub date: String,
    pub battery: Option<Battery>,
}

impl Now {
    fn read(hours: Hours, supplies: &Path) -> Self {
        let now = ZonedDateTime::now();
        let is_twelve = match hours {
            Hours::Auto => locale().is_some_and(|locale| is_twelve(&locale)),
            hours => hours == Hours::Twelve,
        };
        let form = if is_twelve { "%-I:%M %p" } else { "%-H:%M" };
        Self {
            time: now.strftime(form).to_string(),
            date: now.strftime("%a, %b %-d").to_string(),
            battery: Battery::read(supplies),
        }
    }
}

/// Since 1970.
pub fn seconds() -> i64 {
    ZonedDateTime::now().timestamp().as_second()
}

/// How long ago something was, in a few letters. `then` is in seconds since 1970.
pub fn ago(then: i64) -> String {
    ago_from(&ZonedDateTime::now(), then)
}

fn ago_from(now: &ZonedDateTime, then: i64) -> String {
    let Ok(at) = Timestamp::from_second(then) else {
        return String::new();
    };
    let passed = now.timestamp().as_second() - then;
    let at = at.to_zoned_datetime(now.time_zone().clone());
    let days = now
        .date()
        .since(at.date())
        .map_or(i32::MAX, |span| span.get_days());
    match (passed, days) {
        (..60, _) => "Now".into(),
        (..3600, _) => format!("{} min", passed / 60),
        (_, 0) => format!("{} h", passed / 3600),
        (_, 1) => "Yesterday".into(),
        (_, 2..=6) => at.strftime("%A").to_string(),
        _ => at.strftime("%b %-d").to_string(),
    }
}

fn locale() -> Option<String> {
    let set = |name| std::env::var(name).ok().filter(|value| !value.is_empty());
    ["LC_ALL", "LC_TIME", "LANG"].into_iter().find_map(set)
}

/// `en_US.UTF-8` is one of them.
fn is_twelve(locale: &str) -> bool {
    let region = locale.split(['.', '@']).next().unwrap_or_default();
    let region = region.split_once('_').map(|(_, region)| region);
    region.is_some_and(|region| TWELVE.contains(&region))
}

/// Tells when any of that changes.
pub struct Clock {
    pub now: Now,
    hours: Hours,
    /// Where the batteries are.
    supplies: PathBuf,
    timer: OwnedFd,
    /// Messages of the kernel about devices, such as the charger.
    devices: Option<OwnedFd>,
}

impl Clock {
    pub fn start(hours: Hours, supplies: &Path) -> std::io::Result<Self> {
        let flags = TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC;
        let mut clock = Self {
            now: Now::default(),
            hours,
            supplies: supplies.into(),
            // This one goes on while the tablet sleeps.
            timer: timerfd_create(TimerfdClockId::Realtime, flags)?,
            devices: device_messages().ok(),
        };
        clock.read()?;
        Ok(clock)
    }

    fn read(&mut self) -> std::io::Result<()> {
        self.now = Now::read(self.hours, &self.supplies);
        let now = ZonedDateTime::now().timestamp().as_second();
        let next = Itimerspec {
            it_interval: Timespec::default(),
            it_value: Timespec {
                tv_sec: now - now.rem_euclid(60) + 60,
                tv_nsec: 0,
            },
        };
        // It also ends when someone sets the clock.
        let flags = TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET;
        timerfd_settime(&self.timer, flags, &next)?;
        Ok(())
    }

    /// Readable when something may have changed.
    pub fn fds(&self) -> impl Iterator<Item = BorrowedFd<'_>> {
        let devices = self.devices.as_ref().map(AsFd::as_fd);
        [self.timer.as_fd()].into_iter().chain(devices)
    }

    /// Whether there is something new to show.
    pub fn update(&mut self) -> bool {
        let is_due = !matches!(
            rustix::io::read(&self.timer, &mut [0; 8]),
            Err(rustix::io::Errno::AGAIN)
        );
        let is_powered = self.devices.as_ref().is_some_and(has_power_news);
        if !is_due && !is_powered {
            return false;
        }
        let before = self.now.clone();
        if let Err(err) = self.read() {
            eprintln!("tap-shell: the clock has stopped: {err}");
        }
        before != self.now
    }
}

fn device_messages() -> rustix::io::Result<OwnedFd> {
    let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
    let kind = Some(netlink::KOBJECT_UEVENT);
    let socket = socket_with(AddressFamily::NETLINK, SocketType::DGRAM, flags, kind)?;
    // Group 1 has what the kernel says itself.
    bind(&socket, &SocketAddrNetlink::new(0, 1))?;
    Ok(socket)
}

fn has_power_news(socket: &OwnedFd) -> bool {
    let mut any = false;
    let mut bytes = [0; 4096];
    while let Ok((length, _)) = recv(socket, &mut bytes[..], RecvFlags::empty()) {
        let mut lines = bytes[..length].split(|byte| *byte == 0);
        any |= lines.any(|line| line == b"SUBSYSTEM=power_supply");
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batteries_of_other_devices_do_not_count() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Battery::read(dir.path()), None);
        let supply = |name: &str, files: &[(&str, &str)]| {
            let dir = dir.path().join(name);
            fs::create_dir(&dir).unwrap();
            for (name, text) in files {
                fs::write(dir.join(name), format!("{text}\n")).unwrap();
            }
        };
        supply("ADP1", &[("type", "Mains"), ("online", "1")]);
        let pen = [("type", "Battery"), ("scope", "Device"), ("capacity", "5")];
        supply("pen", &pen);
        assert_eq!(Battery::read(dir.path()), None);
        let own = [
            ("type", "Battery"),
            ("capacity", "72"),
            ("status", "Charging"),
        ];
        supply("BAT1", &own);
        let battery = Battery {
            percent: 72,
            charging: true,
        };
        assert_eq!(Battery::read(dir.path()), Some(battery));
    }

    #[test]
    fn the_region_says_how_to_write_the_time() {
        assert!(is_twelve("en_US.UTF-8"));
        assert!(!is_twelve("en_GB.UTF-8"));
        assert!(!is_twelve("C.UTF-8"));
    }

    #[test]
    fn times_get_shorter_words_than_a_clock() {
        // A Wednesday.
        let now: Timestamp = "2026-12-23T10:30:00Z".parse().unwrap();
        let now = now.to_zoned_datetime(jiff::tz::TimeZone::UTC);
        let before = |seconds: i64| ago_from(&now, now.timestamp().as_second() - seconds);
        const HOUR: i64 = 3600;
        for (seconds, wanted) in [
            (-5, "Now"),
            (59, "Now"),
            (4 * 60, "4 min"),
            (10 * HOUR, "10 h"),
            (11 * HOUR, "Yesterday"),
            (48 * HOUR, "Monday"),
            (7 * 24 * HOUR, "Dec 16"),
        ] {
            assert_eq!(before(seconds), wanted);
        }
    }

    #[test]
    fn it_says_when_the_time_has_changed() {
        let mut clock = Clock::start(Hours::TwentyFour, Path::new("/nowhere")).unwrap();
        assert!(clock.now.time.contains(':'));
        assert!(!clock.update());
    }
}
