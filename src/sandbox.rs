//! Keeps apps in a sandbox away from what could get them out of it (the security-context
//! protocol).
//!
//! Panels, lock screens, clipboard managers and on-screen keyboards need to see and do
//! more than an app should. Flatpak has its apps connect through a socket of their own,
//! which is how tapwm tells them apart, and it does not offer them any of that. They can
//! still ask for a screenshot and the like through portals.
//!
//! Programs outside a sandbox get everything, unless there is a list of those that may, see
//! `limits.rs`. They could read and change the user's files anyway, tapwm's settings included.

use std::{io, sync::Arc};

use smithay::{
    delegate_security_context,
    reexports::{
        calloop::{self, EventSource, Poll, PostAction, Readiness, Token, TokenFactory},
        wayland_server::Client,
    },
    wayland::security_context::{
        SecurityContext, SecurityContextHandler, SecurityContextListenerSource,
    },
};
use tracing::{info, warn};

use crate::{
    limits::Access,
    state::{App, ClientState},
};

/// Whether a program is outside a sandbox, and so may make one.
pub fn is_trusted(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|state| state.access != Access::Sandboxed)
}

impl SecurityContextHandler for App {
    fn context_created(&mut self, source: SecurityContextListenerSource, context: SecurityContext) {
        let app_id = context.app_id.unwrap_or_default();
        let engine = context.sandbox_engine.unwrap_or_default();
        info!(app_id, engine, "an app starts in a sandbox");
        let source = self
            .loop_handle
            .insert_source(Listener(source), |stream, (), app| {
                app.add_client(stream, Arc::new(ClientState::new(Access::Sandboxed)));
            });
        if let Err(err) = source {
            warn!(%err, "an app in a sandbox cannot connect");
        }
    }
}

delegate_security_context!(App);

/// Stops listening after an error. The socket comes from another program, and passing the
/// error on would end tapwm.
struct Listener(SecurityContextListenerSource);

impl EventSource for Listener {
    type Event = <SecurityContextListenerSource as EventSource>::Event;
    type Metadata = ();
    type Ret = ();
    type Error = io::Error;

    fn process_events<F>(
        &mut self,
        readiness: Readiness,
        token: Token,
        callback: F,
    ) -> io::Result<PostAction>
    where
        F: FnMut(Self::Event, &mut ()),
    {
        let result = self.0.process_events(readiness, token, callback);
        Ok(result.unwrap_or_else(|err| {
            warn!(%err, "no longer listening to an app in a sandbox");
            PostAction::Remove
        }))
    }

    fn register(&mut self, poll: &mut Poll, tokens: &mut TokenFactory) -> calloop::Result<()> {
        self.0.register(poll, tokens)
    }

    fn reregister(&mut self, poll: &mut Poll, tokens: &mut TokenFactory) -> calloop::Result<()> {
        self.0.reregister(poll, tokens)
    }

    fn unregister(&mut self, poll: &mut Poll) -> calloop::Result<()> {
        self.0.unregister(poll)
    }
}
