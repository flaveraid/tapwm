//! Tells D-Bus and systemd that a desktop is running, and which one.
//!
//! They start programs such as xdg-desktop-portal on demand. Those do not come from
//! tapwm, so without this they would not find the screen. Recent portals also refuse to
//! start until systemd's `graphical-session.target` is reached. Without systemd, only
//! D-Bus is told.

use std::{
    ffi::{OsStr, OsString},
    path::Path,
    process::{Command, Stdio},
};

use tracing::{debug, warn};

/// Lets programs know where they run. Portals choose by it, and the ones for "wlroots"
/// are those that use the same protocols for screenshots as tapwm.
pub const DESKTOP: &str = "tapwm:wlroots";

const TARGET: &str = "graphical-session.target";
/// Brings up the target, which cannot be started by itself.
const UNIT: &str = "tapwm-session.service";

/// Only for tapwm on a real screen. In a window, the desktop around it has done this for
/// itself, and must not be told otherwise.
pub fn announce(socket_name: &OsStr, x11_display: Option<&str>) {
    let mut update = Command::new("dbus-update-activation-environment");
    if has_systemd() {
        update.arg("--systemd");
    }
    let mut display = OsString::from("WAYLAND_DISPLAY=");
    display.push(socket_name);
    update.arg(display);
    if let Some(display) = x11_display {
        update.arg(format!("DISPLAY={display}"));
    }
    update.arg(format!("XDG_CURRENT_DESKTOP={DESKTOP}"));
    update.arg("XDG_SESSION_TYPE=wayland");
    if let Err(err) = run(&mut update) {
        warn!("D-Bus does not know about tapwm, so file pickers may not work: {err}");
    }
    if has_systemd() && !session_is_running() {
        let mut start = Command::new("systemd-run");
        start.args(["--user", "--collect", "--remain-after-exit"]);
        start.arg(format!("--unit={UNIT}"));
        start.arg("--description=tapwm session");
        start.arg(format!("--property=BindsTo={TARGET}"));
        start.arg("true");
        if let Err(err) = run(&mut start) {
            warn!("systemd does not know about tapwm, so file pickers may not work: {err}");
        }
    }
}

/// Undo that, once tapwm has ended.
pub fn end() {
    if !has_systemd() {
        return;
    }
    let mut stop = Command::new("systemctl");
    stop.args(["--user", "stop", UNIT]);
    if let Err(err) = run(&mut stop) {
        // Then the session belongs to another desktop.
        debug!("could not end the systemd session: {err}");
        return;
    }
    // This would happen by itself, but portals that insist on the target also hold on to
    // it. It ends the portals and everything else that belongs to the session.
    let mut stop = Command::new("systemctl");
    stop.args(["--user", "stop", TARGET]);
    if let Err(err) = run(&mut stop) {
        debug!("could not stop {TARGET}: {err}");
    }
    let mut forget = Command::new("systemctl");
    forget.args(["--user", "unset-environment"]);
    forget.args([
        "WAYLAND_DISPLAY",
        "DISPLAY",
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_TYPE",
    ]);
    if let Err(err) = run(&mut forget) {
        debug!("could not clear the systemd environment: {err}");
    }
}

/// Whether another desktop is running, or a session manager started tapwm.
fn session_is_running() -> bool {
    let mut check = Command::new("systemctl");
    check.args(["--user", "--quiet", "is-active", TARGET]);
    run(&mut check).is_ok()
}

fn has_systemd() -> bool {
    Path::new("/run/systemd/system").exists()
}

fn run(command: &mut Command) -> Result<(), String> {
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("{}: {err}", command.get_program().to_string_lossy()))?;
    if output.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
}
