//! Ends the login if the compositor dies while the screen is locked.
//!
//! On a text console, the shell that started tapwm is waiting right behind it. So
//! `tapwm` runs the compositor as a second process and watches it. No crash or kill
//! of the compositor can get past that, which a handler inside it could not promise.

use std::{
    error::Error,
    fs::File,
    io,
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    process::{Command, ExitCode, ExitStatus},
    sync::OnceLock,
};

use smithay::reexports::rustix::{
    io::Errno,
    process::{getpid, getsid, kill_process, set_parent_process_death_signal, Pid, Signal},
};
use tracing::{error, warn};

use crate::session;

/// Tells the second process that it is the compositor, and where to leave the
/// note that the screen is locked.
const VARIABLE: &str = "TAPWM_LOCKED_FILE";

static NOTE: OnceLock<PathBuf> = OnceLock::new();

/// Whether this process has to be the compositor, because a watcher started it.
pub fn is_watched() -> bool {
    std::env::var_os(VARIABLE).is_some()
}

/// Call this in the watched process.
pub fn start_watched() -> Result<(), Box<dyn Error>> {
    let note = std::env::var_os(VARIABLE).ok_or("nothing is watching")?;
    let _ = NOTE.set(note.into());
    // Without the watcher there is no protection, so do not outlive it.
    set_parent_process_death_signal(Some(Signal::TERM))?;
    Ok(())
}

/// Leave word for the watcher. Does nothing without one.
pub fn set_locked(locked: bool) {
    let Some(note) = NOTE.get() else { return };
    let result = if locked {
        File::create(note).map(drop)
    } else {
        std::fs::remove_file(note)
    };
    if let Err(err) = result {
        warn!(?note, %err, "could not note whether the screen is locked");
    }
}

/// Variables that programs started by the compositor should not see.
pub fn hide_from(command: &mut Command) {
    command.env_remove(VARIABLE);
}

/// Run the compositor in a process of its own, with the same arguments, and wait
/// for it to end.
pub fn watch() -> Result<ExitCode, Box<dyn Error>> {
    // The compositor explains what to do if this is not set.
    let directory = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
    let name = format!("tapwm-{}.locked", getpid().as_raw_nonzero());
    let note = Path::new(&directory).join(name);
    remove(&note)?;
    let status = Command::new(std::env::current_exe()?)
        .args(std::env::args_os().skip(1))
        .env(VARIABLE, &note)
        .status()?;
    // If in doubt, it was locked.
    let locked = note.try_exists().unwrap_or(true);
    if locked {
        error!(%status, "tapwm ended while the screen was locked, so this login ends too");
        end_login();
    }
    session::end();
    remove(&note)?;
    if let Some(signal) = status.signal() {
        error!(signal, "tapwm crashed or was killed");
    }
    Ok(exit_code(status))
}

fn remove(note: &Path) -> io::Result<()> {
    match std::fs::remove_file(note) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

fn exit_code(status: ExitStatus) -> ExitCode {
    match status.code().map(u8::try_from) {
        Some(Ok(code)) => ExitCode::from(code),
        _ => ExitCode::FAILURE,
    }
}

/// Kill the login shell. That frees the console, which then asks for a login.
fn end_login() {
    let killed = getsid(None).and_then(|leader: Pid| {
        if leader == getpid() {
            // There is no shell to go back to.
            return Err(Errno::SRCH);
        }
        kill_process(leader, Signal::KILL)
    });
    if let Err(err) = killed {
        warn!(%err, "there was no login shell to end");
    }
}
