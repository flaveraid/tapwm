//! Talks to apps over D-Bus on a thread of its own, because they can take long to answer.

use std::{
    collections::HashMap,
    error::Error,
    future::Future,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    sync::{mpsc, Arc},
    time::Duration,
};

use futures_util::{
    future::{self, Either},
    pin_mut,
};
use rustix::event::{eventfd, EventfdFlags};
use zbus::{
    connection::Builder,
    message::Message,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
    Connection, MatchRule, MessageStream,
};

const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
pub const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const OBJECTS: &str = "org.freedesktop.DBus.ObjectManager";
/// An app that does not answer for this long is stuck.
const PATIENCE: Duration = Duration::from_secs(5);

pub type Properties = HashMap<String, OwnedValue>;
/// What a service has, by path and interface.
pub type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

/// What is new from the thread. Readable when there is something.
pub struct Inbox<T> {
    updates: mpsc::Receiver<T>,
    news: Arc<OwnedFd>,
}

/// Where the thread puts it.
pub struct Outbox<T> {
    updates: mpsc::Sender<T>,
    news: Arc<OwnedFd>,
}

impl<T> Clone for Outbox<T> {
    fn clone(&self) -> Self {
        Self {
            updates: self.updates.clone(),
            news: Arc::clone(&self.news),
        }
    }
}

impl<T> Inbox<T> {
    /// What happened since the last call.
    pub fn updates(&self) -> Vec<T> {
        let _ = rustix::io::read(&self.news, &mut [0; 8]);
        self.updates.try_iter().collect()
    }
}

impl<T> AsFd for Inbox<T> {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.news.as_fd()
    }
}

impl<T> Outbox<T> {
    pub fn send(&self, update: T) {
        let _ = self.try_send(update);
    }

    /// Send an update, returning `false` once the receiver has been dropped.
    pub fn try_send(&self, update: T) -> bool {
        if self.updates.send(update).is_ok() {
            // This only fails when there is a lot of unread news.
            let _ = rustix::io::write(&self.news, &1_u64.to_ne_bytes());
            true
        } else {
            false
        }
    }
}

/// A way from one thread to another.
pub fn channel<T>() -> std::io::Result<(Outbox<T>, Inbox<T>)> {
    let news = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
    let (sender, updates) = mpsc::channel();
    let outbox = Outbox {
        updates: sender,
        news: Arc::clone(&news),
    };
    Ok((outbox, Inbox { updates, news }))
}

/// The D-Bus of the session, or the one at this address.
pub fn session(address: Option<&str>) -> zbus::Result<Builder<'static>> {
    address.map_or_else(Builder::session, Builder::address)
}

/// The same for the one of the system.
pub fn system(address: Option<&str>) -> zbus::Result<Builder<'static>> {
    address.map_or_else(Builder::system, Builder::address)
}

/// Use a D-Bus until `work` is done. `what` is missing without it.
pub fn start<T, F>(
    what: &'static str,
    bus: Builder<'static>,
    work: impl FnOnce(Connection, Outbox<T>) -> F + Send + 'static,
) -> Result<Inbox<T>, Box<dyn Error>>
where
    T: Send + 'static,
    F: Future<Output = zbus::Result<()>>,
{
    let (outbox, inbox) = channel()?;
    let run = move || async move {
        // Everything runs in this thread, so there is no need for another.
        let connection = bus
            .internal_executor(false)
            .method_timeout(PATIENCE)
            .build()
            .await?;
        let executor = connection.clone();
        let tick = async {
            loop {
                executor.executor().tick().await;
            }
        };
        let work = work(connection, outbox);
        pin_mut!(tick, work);
        match future::select(tick, work).await {
            Either::Left((never, _)) => never,
            Either::Right((result, _)) => result,
        }
    };
    std::thread::Builder::new()
        .name(what.into())
        .spawn(move || {
            if let Err(err) = async_io::block_on(run()) {
                eprintln!("tap-shell: there are no {what}: {err}");
            }
        })?;
    Ok(inbox)
}

/// The process behind a connection, while that is there.
pub async fn process_of(connection: &Connection, sender: &str) -> Option<u32> {
    let method = "GetConnectionUnixProcessID";
    let call = connection.call_method(Some(BUS), BUS_PATH, Some(BUS), method, &sender);
    call.await.ok()?.body().deserialize().ok()
}

/// Whether a service is there. Asking the service itself could start it.
pub async fn is_running(connection: &Connection, name: &str) -> bool {
    let call = connection.call_method(Some(BUS), BUS_PATH, Some(BUS), "NameHasOwner", &name);
    let reply = call.await.ok();
    reply.is_some_and(|reply| reply.body().deserialize().unwrap_or(false))
}

/// Everything that a service has below a path.
pub async fn objects(connection: &Connection, name: &str, root: &str) -> zbus::Result<Objects> {
    let call = connection.call_method(Some(name), root, Some(OBJECTS), "GetManagedObjects", &());
    call.await?.body().deserialize()
}

pub fn property<T: TryFrom<OwnedValue>>(properties: &Properties, name: &str) -> Option<T> {
    T::try_from(properties.get(name)?.try_clone().ok()?).ok()
}

/// `(name, path, interface)` is what has the property.
pub async fn set_property(
    connection: &Connection,
    (name, path, interface): (&str, &str, &str),
    property: &str,
    value: Value<'_>,
) -> zbus::Result<()> {
    let body = (interface, property, value);
    let call = connection.call_method(Some(name), path, Some(PROPERTIES), "Set", &body);
    call.await.map(drop)
}

/// Tells when another program gets a name on D-Bus, or nobody has it any more.
pub async fn owner_changes(connection: &Connection, name: &str) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(BUS)?
        .path(BUS_PATH)?
        .interface(BUS)?
        .member("NameOwnerChanged")?
        .arg(0, name)?;
    MessageStream::for_match_rule(rule.build(), connection, None).await
}

/// The new owner, if there is one.
pub fn new_owner(change: &zbus::Result<Message>) -> Option<String> {
    let (_, _, new): (String, String, String) = change.as_ref().ok()?.body().deserialize().ok()?;
    Some(new).filter(|new| !new.is_empty())
}
