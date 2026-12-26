//! The brightness of monitors on a cable, through `ddcutil`. It takes about a tenth of a second
//! for each call, and more to find them.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use super::Output;

/// What monitors call the brightness.
const BRIGHTNESS: &str = "10";
/// Outputs with a screen that is part of the tablet.
const OWN: [&str; 3] = ["eDP", "LVDS", "DSI"];

struct Monitor {
    output: Output,
    /// How the monitor counts.
    most: f64,
}

#[derive(Default)]
pub struct Monitors {
    ddcutil: PathBuf,
    all: Vec<Monitor>,
}

/// Whether any are connected. Without them, nothing has to start.
pub fn are_there(connectors: &Path) -> bool {
    let entries = fs::read_dir(connectors).into_iter().flatten().flatten();
    entries.into_iter().any(|entry| {
        // Such as card1-DP-2.
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((_, output)) = name.split_once('-') else {
            return false;
        };
        let is_own = OWN.iter().any(|own| output.starts_with(own));
        let status = || fs::read_to_string(entry.path().join("status")).unwrap_or_default();
        !is_own && status().trim() == "connected"
    })
}

fn call(ddcutil: &Path, args: &[&str]) -> Option<String> {
    let mut command = Command::new(ddcutil);
    command.args(args).env("LC_ALL", "C");
    command.stdin(Stdio::null()).stderr(Stdio::null());
    let output = command.output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    output.status.success().then_some(text)
}

impl Monitors {
    pub fn find(ddcutil: &Path) -> Self {
        let found = call(ddcutil, &["detect", "--terse"]).unwrap_or_default();
        let all = parse_monitors(&found)
            .into_iter()
            .filter_map(|(bus, name)| {
                let number = bus.to_string();
                let args = ["getvcp", BRIGHTNESS, "--terse", "--bus", &number];
                let (now, most) = parse_value(&call(ddcutil, &args)?)?;
                let level = (now / most).clamp(0.0, 1.0);
                let output = Output {
                    id: bus,
                    name,
                    level,
                };
                Some(Monitor { output, most })
            });
        Self {
            ddcutil: ddcutil.into(),
            all: all.collect(),
        }
    }

    pub fn outputs(&self) -> Vec<Output> {
        self.all
            .iter()
            .map(|monitor| monitor.output.clone())
            .collect()
    }

    pub fn set(&self, id: u32, level: f64) {
        let Some(monitor) = self.all.iter().find(|monitor| monitor.output.id == id) else {
            return;
        };
        let value = (level.clamp(0.0, 1.0) * monitor.most).round().to_string();
        let bus = id.to_string();
        let args = [
            "setvcp",
            BRIGHTNESS,
            &value,
            "--noverify",
            "--bus",
            bus.as_str(),
        ];
        if call(&self.ddcutil, &args).is_none() {
            eprintln!("tap-shell: could not change the brightness of a monitor");
        }
    }
}

/// The number of the bus of each monitor, and its name.
fn parse_monitors(text: &str) -> Vec<(u32, String)> {
    let mut all = Vec::new();
    // Those that do not work are not called "Display".
    let mut is_valid = false;
    let mut bus = None;
    for line in text.lines() {
        if !line.starts_with(' ') {
            is_valid = line.starts_with("Display ");
            bus = None;
            continue;
        }
        let Some((what, value)) = line.trim().split_once(':').filter(|_| is_valid) else {
            continue;
        };
        let value = value.trim();
        match what {
            "I2C bus" => bus = value.rsplit('-').next().and_then(|bus| bus.parse().ok()),
            // Who made it, what it is, and its serial number.
            "Monitor" => {
                let Some(bus) = bus.take() else { continue };
                let mut parts = value.split(':');
                let maker = parts.next().unwrap_or_default();
                let model = parts.next().map(str::trim).unwrap_or_default();
                let name = if model.is_empty() { maker } else { model };
                all.push((bus, tapdraw::tidy(name)));
            }
            _ => {}
        }
    }
    all
}

/// Such as `VCP 10 C 50 100`: what it is now, and the most.
fn parse_value(text: &str) -> Option<(f64, f64)> {
    let mut words = text.trim().strip_prefix("VCP 10 C ")?.split_whitespace();
    let now = words.next()?.parse().ok()?;
    let most = words.next()?.parse().ok().filter(|most| *most > 0.0)?;
    Some((now, most))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitors_are_read() {
        let text = "Display 1
   I2C bus:          /dev/i2c-5
   DRM connector:    card1-DP-1
   Monitor:          DEL:DELL U2720Q:ABC123

Invalid display
   I2C bus:          /dev/i2c-6
   Monitor:          AUO::

Display 2
   I2C bus:          /dev/i2c-14
   Monitor:          GSM::
";
        let all = [(5, "DELL U2720Q".to_string()), (14, "GSM".to_string())];
        assert_eq!(parse_monitors(text), all);
        assert_eq!(parse_value("VCP 10 C 50 100\n"), Some((50.0, 100.0)));
        assert_eq!(parse_value("VCP 10 ERR\n"), None);
    }

    #[test]
    fn a_monitor_takes_a_new_brightness() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (program, log) = (dir.path().join("ddcutil"), dir.path().join("log"));
        let script = format!(
            "#!/bin/sh\ncase $1 in\n\
             detect) printf 'Display 1\\n   I2C bus:  /dev/i2c-5\\n   Monitor:  A:B:C\\n';;\n\
             getvcp) echo VCP 10 C 20 80;;\n*) echo \"$@\" >> {};;\nesac\n",
            log.display()
        );
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let monitors = Monitors::find(&program);
        let wanted = Output {
            id: 5,
            name: "B".into(),
            level: 0.25,
        };
        assert_eq!(monitors.outputs(), [wanted]);
        monitors.set(5, 0.5);
        monitors.set(6, 0.5);
        let calls = fs::read_to_string(log).unwrap();
        assert_eq!(calls, "setvcp 10 40 --noverify --bus 5\n");
    }

    #[test]
    fn only_monitors_on_a_cable_count() {
        let dir = tempfile::tempdir().unwrap();
        let add = |name: &str, status: &str| {
            fs::create_dir(dir.path().join(name)).unwrap();
            fs::write(dir.path().join(name).join("status"), status).unwrap();
        };
        add("card1-eDP-1", "connected\n");
        add("card1-DP-1", "disconnected\n");
        assert!(!are_there(dir.path()));
        add("card1-HDMI-A-1", "connected\n");
        assert!(are_there(dir.path()));
    }
}
