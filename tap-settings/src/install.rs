//! Installs programs that settings are for.

use std::{
    env,
    process::{Command, Stdio},
    thread,
};

use crate::{pages::Part, theme::is_installed};

/// What installs it.
pub fn command(part: Part) -> String {
    format!("sudo dnf install {}", part.program())
}

/// Whether the package manager has the other programs. It does if this program came from there.
pub fn is_possible() -> bool {
    let is_package = env::current_exe().is_ok_and(|path| path.starts_with("/usr/bin"));
    is_package && is_installed("dnf")
}

/// Run the command in a terminal, where it can ask for the password. `terminal` is what comes
/// before a command.
pub fn in_terminal(terminal: &str, part: Part) -> Result<(), String> {
    let mut words = terminal.split_whitespace();
    let program = words.next().ok_or("No terminal is chosen.")?;
    // If something goes wrong, the message stays until Enter is pressed.
    let script = format!("{} || read -r _", command(part));
    let mut child = Command::new(program)
        .args(words)
        .args(["sh", "-c", &script])
        .stdin(Stdio::null())
        .spawn()
        .map_err(|err| format!("Could not open {program}: {err}"))?;
    thread::spawn(move || child.wait());
    Ok(())
}
