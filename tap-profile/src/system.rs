//! What the kernel knows about programs and the graphics chip.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
};

use tap_profile::Time;

/// What a program has used so far.
#[derive(Debug, Clone, Default)]
pub struct Usage {
    pub name: String,
    /// When this was read.
    at: Time,
    processor: Time,
    wakeups: u64,
    /// By connection to the graphics chip, or `None` if that is secret.
    graphics: Option<HashMap<String, Connection>>,
}

/// One connection to a graphics chip.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Connection {
    time: Time,
    bytes: u64,
}

/// What a program used during the recording.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Used {
    pub name: String,
    /// Shares of one core and of the graphics chip.
    pub processor: f64,
    pub graphics: Option<f64>,
    /// Per second.
    pub wakeups: f64,
    /// Bytes at the end.
    pub memory: Option<u64>,
    pub graphics_memory: Option<u64>,
}

fn number(path: impl AsRef<Path>) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// All programs of this user, by process ID.
pub fn programs() -> BTreeMap<u32, Usage> {
    let user = rustix::process::getuid().as_raw();
    let own = std::process::id();
    let mut programs = BTreeMap::new();
    for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let pid = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok());
        let Some(pid) = pid.filter(|pid| *pid != own) else {
            continue;
        };
        let dir = entry.path();
        // A program that protects its memory belongs to root here, but its threads can be seen.
        let status = fs::read_to_string(dir.join("status")).unwrap_or_default();
        if user_of(&status) == Some(user) {
            programs.insert(pid, usage(&dir));
        }
    }
    programs
}

/// Who runs a program, by its `status`.
fn user_of(status: &str) -> Option<u32> {
    let line = status.lines().find_map(|line| line.strip_prefix("Uid:"))?;
    line.split_whitespace().next()?.parse().ok()
}

fn usage(dir: &Path) -> Usage {
    let name = fs::read_to_string(dir.join("comm")).unwrap_or_default();
    let mut usage = Usage {
        name: name.trim_end().into(),
        at: tap_profile::now(),
        ..Usage::default()
    };
    for thread in fs::read_dir(dir.join("task"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let thread = thread.path();
        // Nanoseconds that it ran, that it waited to run, and how often it ran.
        let ran = fs::read_to_string(thread.join("schedstat")).unwrap_or_default();
        let ran = ran.split(' ').next().and_then(|time| time.parse().ok());
        usage.processor += ran.unwrap_or(0);
        let status = fs::read_to_string(thread.join("status")).unwrap_or_default();
        let mut lines = status.lines();
        let slept = lines.find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"));
        usage.wakeups += slept.and_then(|n| n.trim().parse().ok()).unwrap_or(0);
    }
    usage.graphics = connections(&dir.join("fdinfo"));
    usage
}

fn connections(dir: &Path) -> Option<HashMap<String, Connection>> {
    let mut connections = HashMap::new();
    for file in fs::read_dir(dir).ok()?.flatten() {
        let text = fs::read_to_string(file.path()).unwrap_or_default();
        // The same connection can be open more than once.
        connections.extend(connection(&text));
    }
    Some(connections)
}

/// Read what the kernel says about an open file, if that is a graphics chip. The format is in
/// drm-usage-stats.rst of the kernel.
fn connection(text: &str) -> Option<(String, Connection)> {
    let fields = || text.lines().filter_map(|line| line.split_once(':'));
    let field = |name| {
        let mut all = fields().filter(move |(key, _)| *key == name);
        all.next().map(|(_, value)| value.trim())
    };
    let id = field("drm-client-id")?;
    let id = format!("{} {id}", field("drm-pdev").unwrap_or_default());
    let mut connection = Connection::default();
    for (key, value) in fields() {
        let mut parts = value.split_whitespace();
        let Some(amount) = parts.next().and_then(|n| n.parse::<u64>().ok()) else {
            continue;
        };
        let unit = match parts.next() {
            Some("KiB") => 1 << 10,
            Some("MiB") => 1 << 20,
            _ => 1,
        };
        if key.starts_with("drm-engine-") && !key.starts_with("drm-engine-capacity-") {
            connection.time += amount;
        } else if key.starts_with("drm-total-") && !key.starts_with("drm-total-cycles-") {
            connection.bytes += amount * unit;
        }
    }
    Some((id, connection))
}

/// What programs used between two looks at them, the busiest first.
pub fn used(before: &BTreeMap<u32, Usage>, after: &BTreeMap<u32, Usage>, start: Time) -> Vec<Used> {
    let mut all = Vec::new();
    for (pid, now) in after {
        // One that is new did all of it in this time.
        let new = Usage {
            at: start,
            ..Usage::default()
        };
        // An ID can be used again, but then the numbers go down.
        let known = before.get(pid).filter(|then| then.name == now.name);
        let then = known.unwrap_or(&new);
        let time = now.at.saturating_sub(then.at).max(1) as f64;
        let graphics = now.graphics.as_ref().map(|connections| {
            let known = |id| then.graphics.as_ref().and_then(|then| then.get(id));
            let spent = connections.iter().map(|(id, now)| {
                let before = known(id).map_or(0, |then| then.time);
                now.time.saturating_sub(before)
            });
            spent.sum::<Time>() as f64 / time
        });
        let bytes = |connections: &HashMap<_, Connection>| {
            connections.values().map(|own| own.bytes).sum::<u64>()
        };
        all.push(Used {
            name: now.name.clone(),
            processor: now.processor.saturating_sub(then.processor) as f64 / time,
            graphics,
            wakeups: now.wakeups.saturating_sub(then.wakeups) as f64 / time * 1e9,
            memory: memory(*pid),
            graphics_memory: now.graphics.as_ref().map(bytes),
        });
    }
    let busy = |used: &Used| used.processor + used.graphics.unwrap_or(0.0);
    all.sort_by(|a, b| busy(b).total_cmp(&busy(a)));
    all
}

/// Its share of the main memory.
fn memory(pid: u32) -> Option<u64> {
    let text = fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
    let line = text.lines().find_map(|line| line.strip_prefix("Pss:"))?;
    let amount: u64 = line.trim().strip_suffix(" kB")?.parse().ok()?;
    Some(amount * 1024)
}

/// Looks at the speed and the sleep of an Intel graphics chip. Others do not show these here.
pub struct Chip {
    speed: PathBuf,
    asleep: PathBuf,
    speeds: Vec<u64>,
    slept: Option<u64>,
}

impl Chip {
    pub fn find() -> Option<Self> {
        let cards = fs::read_dir("/sys/class/drm").ok()?.flatten();
        let mut dirs = cards.map(|card| card.path());
        let dir = dirs.find(|dir| dir.join("gt_act_freq_mhz").exists())?;
        let asleep = dir.join("gt/gt0/rc6_residency_ms");
        Some(Self {
            speed: dir.join("gt_act_freq_mhz"),
            slept: number(&asleep),
            asleep,
            speeds: Vec::new(),
        })
    }

    pub fn look(&mut self) {
        // It is 0 during sleep.
        self.speeds
            .extend(number(&self.speed).filter(|speed| *speed > 0));
    }

    /// Its average speed in MHz while it was awake, and the share of the time that it slept.
    pub fn result(&self, time: Time) -> (Option<f64>, Option<f64>) {
        let count = self.speeds.len();
        let speed = self.speeds.iter().sum::<u64>() as f64 / count as f64;
        let slept = number(&self.asleep).zip(self.slept);
        let slept = slept.map(|(now, then)| now.saturating_sub(then) as f64 * 1e6 / time as f64);
        ((count > 0).then_some(speed), slept)
    }
}

/// Kernel and computer, for the head of a report.
pub fn about() -> String {
    let read = |path| fs::read_to_string(path).unwrap_or_default();
    let model = read("/sys/class/dmi/id/product_name");
    let kernel = read("/proc/sys/kernel/osrelease");
    let model = Some(model.trim()).filter(|name| !name.is_empty());
    let model = model.unwrap_or("Unknown computer");
    format!("{model}, Linux {}", kernel.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphics_use_is_read() {
        let text = "pos:\t0\ndrm-driver:\ti915\ndrm-client-id:\t7\ndrm-pdev:\t0000:00:02.0\n\
                    drm-total-system0:\t2 MiB\ndrm-shared-system0:\t1 MiB\n\
                    drm-engine-render:\t900 ns\ndrm-engine-copy:\t100 ns\n\
                    drm-engine-capacity-video:\t2\n";
        let expected = Connection {
            time: 1000,
            bytes: 2 << 20,
        };
        assert_eq!(connection(text), Some(("0000:00:02.0 7".into(), expected)));
        assert_eq!(connection("pos:\t0\nflags:\t02\n"), None);
    }

    #[test]
    fn use_is_counted_from_the_first_look() {
        let usage = |at, processor, wakeups| Usage {
            name: "a".into(),
            at,
            processor,
            wakeups,
            graphics: None,
        };
        let id = u32::MAX;
        let before = BTreeMap::from([(id, usage(1_000_000_000, 500, 10))]);
        let after = BTreeMap::from([(id, usage(3_000_000_000, 1_000_000_500, 30))]);
        let used = used(&before, &after, 0);
        assert_eq!((used[0].processor, used[0].wakeups), (0.5, 10.0));
        assert_eq!(used[0].graphics, None);
    }

    #[test]
    fn this_user_has_programs() {
        assert_eq!(user_of("Name:\ta\nUid:\t1000\t0\t0\t0\n"), Some(1000));
        assert!(!programs().contains_key(&std::process::id()));
    }
}
