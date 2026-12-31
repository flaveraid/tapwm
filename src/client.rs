//! Programs that are connected to tapwm, and what it knows about them.

use std::{
    os::unix::net::UnixStream,
    sync::{Arc, OnceLock},
};

use smithay::{
    reexports::wayland_server::{
        backend::{ClientData, ClientId, DisconnectReason},
        protocol::wl_surface::WlSurface,
        Client, Resource,
    },
    wayland::compositor::CompositorClientState,
};
use tracing::{debug, warn};

use crate::state::App;

impl App {
    /// A program has connected.
    pub fn add_client(&mut self, stream: UnixStream, state: Arc<ClientState>) {
        match self.display.insert_client(stream, state.clone()) {
            Ok(client) => {
                if let Ok(credentials) = client.get_credentials(&self.display) {
                    let _ = state.program.set(program_name(credentials.pid));
                    let _ = state.process.set(credentials.pid);
                }
            }
            Err(err) => warn!(%err, "could not accept client"),
        }
    }

    /// All objects of one kind that a program has, for those that Smithay keeps to itself.
    pub fn objects_of<I: Resource>(&self, client: &ClientId) -> Vec<I> {
        let mut ids = Vec::new();
        let _ = self
            .display
            .backend_handle()
            .with_all_objects_for(client.clone(), |id| {
                if id.interface().name == I::interface().name {
                    ids.push(id);
                }
            });
        ids.into_iter()
            .filter_map(|id| I::from_id(&self.display, id).ok())
            .collect()
    }

    /// The name and process id of the program that a surface comes from, for the log.
    pub fn program_of(&self, surface: &WlSurface) -> String {
        let client = self.display.get_client(surface.id());
        let client = client.ok();
        let state = client.as_ref().and_then(|c| c.get_data::<ClientState>());
        let program = state.and_then(|state| state.program.get());
        program.cloned().unwrap_or_default()
    }
}

#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
    /// For the log.
    program: OnceLock<String>,
    /// Asking the system each time is slow.
    process: OnceLock<i32>,
    /// Whether the client connected through a security-context sandbox socket.
    pub sandboxed: bool,
}

impl ClientState {
    pub fn new(sandboxed: bool) -> Self {
        Self {
            sandboxed,
            ..Self::default()
        }
    }

    /// Say which program this is, for one that tapwm made the connection for. The system would
    /// answer that tapwm is at the other end.
    pub fn started(&self, command: &str, process: u32) {
        let name = command.split_whitespace().next().unwrap_or(command);
        let _ = self.program.set(name.into());
        let _ = self.process.set(process as i32);
    }

    /// The process id of a program.
    pub fn process_of(client: &Client) -> Option<i32> {
        client.get_data::<Self>()?.process.get().copied()
    }
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, reason: DisconnectReason) {
        let program = self.program.get().map_or("unknown", String::as_str);
        match reason {
            DisconnectReason::ConnectionClosed => debug!(program, "Program disconnected"),
            DisconnectReason::ProtocolError(err) => warn!(
                program,
                object = err.object_interface,
                code = err.code,
                "Disconnected a program that broke the rules: {}",
                err.message
            ),
        }
    }
}

/// The name and process id of a program, for the log.
fn program_name(pid: i32) -> String {
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
    format!("{} ({pid})", name.trim_end())
}
