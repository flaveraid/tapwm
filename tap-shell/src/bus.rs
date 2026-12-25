//! Talks to apps over D-Bus on a thread of its own, because they can take long to answer.

use std::{
    error::Error,
    future::Future,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    sync::mpsc,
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
    news: OwnedFd,
}

/// Where the thread puts it.
pub struct Outbox<T> {
    updates: mpsc::Sender<T>,
    news: OwnedFd,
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
        if self.updates.send(update).is_ok() {
            // This only fails when there is a lot of unread news.
            let _ = rustix::io::write(&self.news, &1_u64.to_ne_bytes());
        }
    }
}

/// Use the D-Bus of the session, or the one at `address`, until `work` is done. `what` is
/// missing without it.
pub fn start<T, F>(
    what: &'static str,
    address: Option<&str>,
    work: impl FnOnce(Connection, Outbox<T>) -> F + Send + 'static,
) -> Result<Inbox<T>, Box<dyn Error>>
where
    T: Send + 'static,
    F: Future<Output = zbus::Result<()>>,
{
    let news = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
    let (sender, updates) = mpsc::channel();
    let outbox = Outbox {
        updates: sender,
        news: news.try_clone()?,
    };
    let address = address.map(str::to_string);
    let run = move || async move {
        let builder = match address.as_deref() {
            Some(address) => Builder::address(address)?,
            None => Builder::session()?,
        };
        // Everything runs in this thread, so there is no need for another.
        let connection = builder
            .internal_executor(false)
            .method_timeout(PATIENCE)
            .build();
        let connection = connection.await?;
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
    Ok(Inbox { updates, news })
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
