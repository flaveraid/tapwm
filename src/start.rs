//! Starting a program with a connection that tapwm makes for it, so that tapwm knows who is at
//! the other end without asking.

use std::{
    io,
    os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    path::PathBuf,
    process::{Child, Command},
    sync::Arc,
};

use smithay::reexports::{
    rustix::io::{fcntl_setfd, FdFlags},
    wayland_server::backend::ClientId,
};

use crate::{
    keyboards::search_path,
    limits::Access,
    state::{App, ClientState},
};

/// What the program is for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Purpose {
    /// The on-screen keyboard. Its connection is what lets it work on the lock screen.
    Keyboard,
    /// Anything else. It only needs a connection of its own for the limits.
    Other,
}

/// The program and arguments of a command that needs no shell.
fn words(command: &str) -> Option<(&str, Vec<&str>)> {
    if command.contains(|c| "|&;<>()$`\\\"'*?[]#~{}!\n".contains(c)) {
        return None;
    }
    let mut words = command.split_whitespace();
    // A `=` there sets a variable.
    let program = words.next().filter(|program| !program.contains('='))?;
    Some((program, words.collect()))
}

fn find(program: &str) -> Option<PathBuf> {
    // This also works for a program given with its whole path.
    let dirs = search_path();
    let mut paths = std::env::split_paths(&dirs).map(|dir| dir.join(program));
    paths.find(|path| path.is_file())
}

impl App {
    /// The program to run without a shell, and what it gets, if the limits are on and it is one
    /// that gets its features this way.
    fn known(&self, command: &str, purpose: Purpose) -> Option<(Command, Access)> {
        let (program, arguments) = words(command)?;
        let path = find(program)?;
        let access = self.limits.handed(&path, purpose == Purpose::Keyboard)?;
        let mut process = Command::new(path);
        process.args(arguments);
        self.set_up(&mut process);
        Some((process, access))
    }

    /// Start a program in a process group of its own, so that stopping it also reaches what a
    /// shell started. Returns its connection too, if tapwm made one.
    ///
    /// With limits, only a command that is one program in the list gets a connection. A shell
    /// could hand it to any other program.
    pub fn start(&self, command: &str, purpose: Purpose) -> io::Result<(Child, Option<ClientId>)> {
        let (mut process, access) = match self.known(command, purpose) {
            Some(known) => known,
            None if purpose == Purpose::Keyboard && !self.limits.are_on() => {
                (self.shell(command), Access::Everything)
            }
            None => return Ok((self.shell(command).process_group(0).spawn()?, None)),
        };
        let (ours, theirs) = UnixStream::pair()?;
        // Let the program inherit its end. Only this thread starts programs, so no other one
        // gets it.
        fcntl_setfd(&theirs, FdFlags::empty())?;
        process.env("WAYLAND_SOCKET", theirs.as_raw_fd().to_string());
        let child = process.process_group(0).spawn()?;
        drop(theirs);
        let state = ClientState::new(access);
        state.started(command, child.id());
        let client = self.display.clone().insert_client(ours, Arc::new(state))?;
        Ok((child, Some(client.id())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_single_program_needs_no_shell() {
        assert_eq!(words("tap-shell"), Some(("tap-shell", Vec::new())));
        let with = Some(("/usr/bin/tapboard", vec!["--height=300"]));
        assert_eq!(words("/usr/bin/tapboard --height=300"), with);
        for command in ["", "a || b", "a; b", "A=1 b", "a $HOME", "a 'b c'"] {
            assert_eq!(words(command), None, "{command}");
        }
    }
}
