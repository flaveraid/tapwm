//! Talks to apps over D-Bus on a thread of its own, because they can take long to answer.

use std::{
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
use zbus::{connection::Builder, message::Message, Connection, MatchRule, MessageStream};

pub const BUS: &str = "org.freedesktop.DBus";
pub const BUS_PATH: &str = "/org/freedesktop/DBus";
/// An app that does not answer for this long is stuck.
const PATIENCE: Duration = Duration::from_secs(5);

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

/// Which D-Bus to use. An address takes the place of the usual one.
#[derive(Debug, Clone, Copy)]
pub enum Which<'a> {
    Session(Option<&'a str>),
    /// Calls on this one have no limit of their own for how long they take.
    System(Option<&'a str>),
}

/// Use D-Bus until `work` is done. `what` is missing without it.
pub fn start<T, F>(
    what: &'static str,
    which: Which,
    work: impl FnOnce(Connection, Outbox<T>) -> F + Send + 'static,
) -> Result<Inbox<T>, Box<dyn Error>>
where
    T: Send + 'static,
    F: Future<Output = zbus::Result<()>>,
{
    let (outbox, inbox) = channel()?;
    let (is_system, address) = match which {
        Which::Session(address) => (false, address),
        Which::System(address) => (true, address),
    };
    let address = address.map(str::to_string);
    let run = move || async move {
        let builder = match address.as_deref() {
            Some(address) => Builder::address(address)?,
            None if is_system => Builder::system()?,
            None => Builder::session()?,
        };
        // Everything runs in this thread, so there is no need for another.
        let mut builder = builder.internal_executor(false);
        if !is_system {
            builder = builder.method_timeout(PATIENCE);
        }
        let connection = builder.build().await?;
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

pub fn is_gone(change: &zbus::Result<Message>) -> bool {
    new_owner(change).is_none()
}

/// `None` if `task` takes longer than `time`.
pub async fn within<T>(time: Duration, task: impl Future<Output = T>) -> Option<T> {
    pin_mut!(task);
    match future::select(task, async_io::Timer::after(time)).await {
        Either::Left((result, _)) => Some(result),
        Either::Right(_) => None,
    }
}

/// Run a D-Bus call with a timeout, returning `TimedOut` if it takes too long.
pub async fn within_zbus<T>(
    patience: Duration,
    call: impl Future<Output = zbus::Result<T>>,
) -> zbus::Result<T> {
    within(patience, call).await.unwrap_or_else(|| {
        Err(zbus::Error::InputOutput(
            std::io::Error::from(std::io::ErrorKind::TimedOut).into(),
        ))
    })
}

/// Whether `name` currently has an owner on D-Bus (without activating it).
pub async fn has_owner(connection: &Connection, name: &str) -> bool {
    let call = connection.call_method(Some(BUS), BUS_PATH, Some(BUS), "NameHasOwner", &name);
    call.await
        .is_ok_and(|reply| reply.body().deserialize().unwrap_or(false))
}
