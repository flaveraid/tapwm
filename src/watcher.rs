//! Ends the login if the compositor dies while the screen is locked.
//!
//! On a text console, the shell that started tapwm is waiting right behind it. So
//! `tapwm` runs the compositor as a second process and watches it. No crash or kill
//! of the compositor can get past that, which a handler inside it could not promise.
//!
//! The two share a pre-created 1-byte note file (`"0"` unlocked, `"1"` locked) and
//! overwrite it in place so lock/unlock updates avoid allocating on a full tmpfs.
//! Unreadable or unexpected contents count as locked when the compositor exits abnormally.

use std::{
    error::Error,
    fs::{File, OpenOptions},
    io::{self, Read},
    os::unix::{fs::FileExt, process::ExitStatusExt},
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

/// Tells the second process that it is the compositor, and where to record
/// whether the screen is locked.
const VARIABLE: &str = "TAPWM_UNLOCKED_FILE";

const UNLOCKED: &[u8] = b"0";
const LOCKED: &[u8] = b"1";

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
    if let Err(err) = write_note(note, locked) {
        warn!(?note, %err, "could not note whether the screen is locked");
    }
}

fn write_note(note: &Path, locked: bool) -> io::Result<()> {
    let byte = if locked { LOCKED } else { UNLOCKED };
    // Overwrite byte 0 in place so updates do not unlink or allocate new space on tmpfs.
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(note)?;
    file.write_all_at(byte, 0)
}

fn says_locked(note: &Path) -> bool {
    // Read the note; if missing, unreadable, or anything other than `"0"`, treat as locked.
    let mut file = match File::open(note) {
        Ok(file) => file,
        Err(_) => return true,
    };
    let mut buf = [0u8; 2];
    match file.read(&mut buf) {
        Ok(1) => buf[0] != UNLOCKED[0],
        _ => true,
    }
}

/// Never kill the login shell after a clean compositor exit (e.g. if an unlock note write failed).
fn should_end_login(note: &Path, status: ExitStatus) -> bool {
    !status.success() && says_locked(note)
}

/// Variables that programs started by the compositor should not see.
pub fn hide_from(command: &mut Command) {
    command.env_remove(VARIABLE);
}

/// Run the compositor in a process of its own, with the same arguments, and wait
/// for it to end.
pub fn watch() -> Result<ExitCode, Box<dyn Error>> {
    let directory = tapdraw::runtime_dir().ok_or(
        "XDG_RUNTIME_DIR is not set. systemd-logind and elogind set it at login. Without them, \
         see docs/without-systemd.md.",
    )?;
    let name = format!("tapwm-{}.unlocked", getpid().as_raw_nonzero());
    let note = directory.join(name);
    write_note(&note, false).map_err(|err| format!("{}: {err}", note.display()))?;
    let status = Command::new(std::env::current_exe()?)
        .args(std::env::args_os().skip(1))
        .env(VARIABLE, &note)
        .status()?;
    if should_end_login(&note, status) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_counts_as_locked_unless_the_note_says_otherwise() {
        let dir = tempfile::tempdir().unwrap();
        let note = dir.path().join("note");
        assert!(says_locked(&note));
        write_note(&note, false).unwrap();
        assert!(!says_locked(&note));
        for _ in 0..2 {
            write_note(&note, true).unwrap();
            assert!(says_locked(&note));
        }
        write_note(&note, false).unwrap();
        assert!(!says_locked(&note));
        // Corrupted or extra bytes count as locked.
        std::fs::write(&note, b"00").unwrap();
        assert!(says_locked(&note));
        // It cannot be written.
        assert!(write_note(&dir.path().join("gone/note"), false).is_err());
        assert!(says_locked(&dir.path().join("gone/note")));
    }

    #[test]
    fn clean_exit_does_not_end_login_when_note_is_locked_or_missing() {
        let dir = tempfile::tempdir().unwrap();
        let note = dir.path().join("note");
        let ok = Command::new("true").status().unwrap();
        let fail = Command::new("false").status().unwrap();

        assert!(!should_end_login(&note, ok));
        assert!(should_end_login(&note, fail));

        write_note(&note, true).unwrap();
        assert!(!should_end_login(&note, ok));
        assert!(should_end_login(&note, fail));

        write_note(&note, false).unwrap();
        assert!(!should_end_login(&note, ok));
        assert!(!should_end_login(&note, fail));
    }
}
