//! Notifications of apps.
//!
//! Only one program can show them at a time. Another shell that was there first keeps them, and
//! this one takes over once that is gone.

use std::{
    collections::{BTreeMap, HashMap},
    error::Error,
    os::fd::{AsFd, BorrowedFd},
    sync::Arc,
    time::Duration,
};

use async_channel::{Receiver, Sender};
use enumflags2::BitFlags;
use futures_util::{pin_mut, StreamExt};
use zbus::{
    fdo::{RequestNameFlags, RequestNameReply},
    interface,
    message::Header,
    object_server::SignalEmitter,
    zvariant::OwnedValue,
    Connection,
};

use crate::{
    bus::{self, new_owner, owner_changes, Inbox, Outbox, Which, BUS, BUS_PATH},
    tray::Owner,
};
pub use board::{is_from, Board, Entry};
use note::Message;
pub use note::{Action, Note, Urgency, DEFAULT};

mod board;
mod note;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// The apps of more than this are not remembered.
const MOST: usize = 200;

/// Why a notification is gone, with the numbers that apps know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Expired = 1,
    Dismissed = 2,
    Taken = 3,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    /// It can take the place of the one with the same number.
    New(Box<Note>),
    /// The app does not need it any more.
    Close(u32),
    /// Whether apps send their notifications to this program now.
    Own(bool),
}

enum Command {
    Closed(u32, Reason),
    Act(u32, String),
}

/// It ends when this is dropped.
pub struct Notices {
    commands: Sender<Command>,
    updates: Inbox<Update>,
}

impl Notices {
    /// Others get this much time to be first.
    pub fn start(address: Option<&str>, others: Duration) -> Result<Self, Box<dyn Error>> {
        let (commands, received) = async_channel::unbounded();
        let updates = bus::start(
            "notifications",
            Which::Session(address),
            move |connection, outbox| run(connection, outbox, received, others),
        )?;
        Ok(Self { commands, updates })
    }

    pub fn updates(&self) -> Vec<Update> {
        self.updates.updates()
    }

    /// Tell the app that a notification is gone.
    pub fn closed(&self, id: u32, reason: Reason) {
        let _ = self.commands.try_send(Command::Closed(id, reason));
    }

    /// Tell the app that someone used this button.
    pub fn act(&self, id: u32, action: &str) {
        let _ = self.commands.try_send(Command::Act(id, action.into()));
    }
}

/// Readable when there are updates.
impl AsFd for Notices {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.updates.as_fd()
    }
}

async fn run(
    connection: Connection,
    outbox: Outbox<Update>,
    commands: Receiver<Command>,
    others: Duration,
) -> zbus::Result<()> {
    let outbox = Arc::new(outbox);
    let server = Server {
        outbox: outbox.clone(),
        last: 0,
        senders: BTreeMap::new(),
    };
    connection.object_server().at(PATH, server).await?;
    async_io::Timer::after(others).await;
    // Whoever wants to can have them, and gives them back at the end.
    let flags = BitFlags::from(RequestNameFlags::AllowReplacement);
    let mut owners = owner_changes(&connection, NAME).await?.fuse();
    let reply = connection.request_name_with_flags(NAME, flags).await?;
    let own = connection.unique_name().map(|name| name.to_string());
    outbox.send(Update::Own(reply == RequestNameReply::PrimaryOwner));
    let emitter = SignalEmitter::new(&connection, PATH)?;
    let commands = commands.fuse();
    pin_mut!(commands);
    loop {
        let command = futures_util::select! {
            command = commands.next() => command,
            change = owners.select_next_some() => {
                let owner = new_owner(&change);
                outbox.send(Update::Own(owner.is_some() && owner == own));
                continue;
            }
        };
        // The bar has ended.
        let Some(command) = command else {
            return Ok(());
        };
        let _ = match command {
            Command::Closed(id, reason) => {
                Server::notification_closed(&emitter, id, reason as u32).await
            }
            Command::Act(id, action) => Server::action_invoked(&emitter, id, &action).await,
        };
    }
}

struct Server {
    outbox: Arc<Outbox<Update>>,
    /// The last number that was given out.
    last: u32,
    /// Who each notification is from: the connection, and what the app calls itself.
    senders: BTreeMap<u32, (String, String)>,
}

impl Server {
    /// The number for a notification that is to take the place of another, or 0.
    fn number(&mut self, replaced: u32, sender: &str, app: &str) -> u32 {
        // Only its own. Scripts have a new connection each time.
        let is_own = |own: &(String, String)| own.0 == sender || own.1 == app;
        if self.senders.get(&replaced).is_some_and(is_own) {
            return replaced;
        }
        self.last = self.last.checked_add(1).unwrap_or(1);
        self.senders.insert(self.last, (sender.into(), app.into()));
        if self.senders.len() > MOST {
            self.senders.pop_first();
        }
        self.last
    }
}

async fn process_of(connection: &Connection, sender: &str) -> Option<u32> {
    let method = "GetConnectionUnixProcessID";
    let call = connection.call_method(Some(BUS), BUS_PATH, Some(BUS), method, &sender);
    call.await.ok()?.body().deserialize().ok()
}

#[interface(name = "org.freedesktop.Notifications")]
impl Server {
    fn get_capabilities(&self) -> [&str; 4] {
        ["actions", "body", "icon-static", "persistence"]
    }

    fn get_server_information(&self) -> (&str, &str, &str, &str) {
        ("tap-shell", "tapwm", env!("CARGO_PKG_VERSION"), "1.2")
    }

    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &mut self,
        app: String,
        replaces: u32,
        icon: String,
        title: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        time: i32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> u32 {
        let sender = header.sender().map(|name| name.to_string());
        let sender = sender.unwrap_or_default();
        let id = self.number(replaces, &sender, &app);
        let owner = process_of(connection, &sender).await.map(Owner::of);
        let message = Message {
            icon,
            title,
            body,
            actions,
            hints,
            time,
        };
        let note = Note::new(id, &app, &message, owner.unwrap_or_default());
        self.outbox.send(Update::New(Box::new(note)));
        id
    }

    async fn close_notification(
        &mut self,
        id: u32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        let sender = header.sender().map(|name| name.as_str());
        if self.senders.get(&id).map(|own| own.0.as_str()) == sender {
            self.outbox.send(Update::Close(id));
            let _ = Self::notification_closed(&emitter, id, Reason::Taken as u32).await;
        }
    }

    #[zbus(signal)]
    async fn notification_closed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, action: &str)
        -> zbus::Result<()>;
}
