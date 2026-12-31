//! Starting programs. The on-screen keyboard gets a connection that tapwm makes for it, so that
//! tapwm knows who is at the other end without asking.

use std::{
    io,
    os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Child, Command},
    sync::Arc,
};

use smithay::reexports::{
    rustix::io::{fcntl_setfd, FdFlags},
    wayland_server::backend::ClientId,
};
use tracing::warn;

use crate::{client::ClientState, state::App};

/// What the program is for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Purpose {
    /// The on-screen keyboard. Its connection is what lets it work on the lock screen.
    Keyboard,
    /// Anything else.
    Other,
}

impl App {
    /// Start a program in a process group of its own, so that stopping it also reaches what a
    /// shell started. Returns its connection too, if tapwm made one for the on-screen keyboard.
    pub fn start(&self, command: &str, purpose: Purpose) -> io::Result<(Child, Option<ClientId>)> {
        if purpose != Purpose::Keyboard {
            return Ok((self.shell(command).process_group(0).spawn()?, None));
        }
        let mut process = self.shell(command);
        let (ours, theirs) = UnixStream::pair()?;
        // Let the program inherit its end. Only this thread starts programs, so no other one
        // gets it.
        fcntl_setfd(&theirs, FdFlags::empty())?;
        process.env("WAYLAND_SOCKET", theirs.as_raw_fd().to_string());
        let child = process.process_group(0).spawn()?;
        drop(theirs);
        let state = ClientState::new(false);
        state.started(command, child.id());
        let client = self.display.clone().insert_client(ours, Arc::new(state))?;
        Ok((child, Some(client.id())))
    }

    /// Start a program as a client of this compositor.
    pub fn spawn(&self, command: &str) {
        match self.start(command, Purpose::Other) {
            Ok((child, _)) => wait_for(child),
            Err(err) => warn!(command, %err, "could not start program"),
        }
    }

    pub fn run_in_background(&self, command: &mut Command) {
        match command.spawn() {
            Ok(child) => wait_for(child),
            Err(err) => warn!(?command, %err, "could not start program"),
        }
    }
}

/// Wait on a thread so finished programs do not linger as zombies.
fn wait_for(mut child: Child) {
    std::thread::spawn(move || child.wait());
}
