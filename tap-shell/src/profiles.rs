//! Power profiles. power-profiles-daemon and TuneD offer them in the same way, and tell about
//! every change by themselves.

use std::{
    error::Error,
    os::fd::{AsFd, BorrowedFd},
};

use async_channel::{Receiver, Sender};
use futures_util::{pin_mut, stream::SelectAll, StreamExt};
use zbus::{
    message::Type,
    proxy::{Builder, CacheProperties, MethodFlags, Proxy},
    zvariant::Value,
    Connection, MatchRule, MessageStream,
};

use crate::bus::{self, property, Inbox, Outbox, Properties, PROPERTIES};

/// The name of the service and its interface, and its path. Older versions only know the second.
const SERVICES: [(&str, &str); 2] = [
    (
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
    ),
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles"),
];
const ACTIVE: &str = "ActiveProfile";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    PowerSaver,
    Balanced,
    Performance,
}

impl Profile {
    const ALL: [Self; 3] = [Self::PowerSaver, Self::Balanced, Self::Performance];

    pub fn title(self) -> &'static str {
        match self {
            Self::PowerSaver => "Power saver",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
        }
    }

    /// What the service calls it.
    fn name(self) -> &'static str {
        match self {
            Self::PowerSaver => "power-saver",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|profile| profile.name() == name)
    }
}

/// What there is to choose from. Not every computer has all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profiles {
    pub all: Vec<Profile>,
    /// `None` if it is one that some program added.
    pub active: Option<Profile>,
}

impl Profiles {
    /// The one after the active one.
    fn next(&self) -> Option<Profile> {
        let now = self.all.iter().position(|it| Some(*it) == self.active);
        let next = now.map_or(0, |now| (now + 1) % self.all.len());
        self.all.get(next).copied()
    }
}

/// It ends when this is dropped.
pub struct Service {
    choose: Sender<Profile>,
    inbox: Inbox<Option<Profiles>>,
    state: Option<Profiles>,
}

impl Service {
    /// `address` is for the D-Bus of the system, if it is not the usual one.
    pub fn start(address: Option<&str>) -> Result<Self, Box<dyn Error>> {
        let (choose, chosen) = async_channel::unbounded();
        let inbox = bus::start("power profiles", bus::system(address)?, |bus, outbox| {
            run(bus, outbox, chosen)
        })?;
        Ok(Self {
            choose,
            inbox,
            state: None,
        })
    }

    /// `None` without a service that switches them.
    pub fn state(&mut self) -> Option<&Profiles> {
        if let Some(state) = self.inbox.updates().pop() {
            self.state = state;
        }
        self.state.as_ref()
    }

    /// Shows the next one right away. The service tells what came of it.
    pub fn advance(&mut self) {
        let Some(next) = self.state().and_then(Profiles::next) else {
            return;
        };
        if let Some(state) = &mut self.state {
            state.active = Some(next);
        }
        let _ = self.choose.try_send(next);
    }
}

/// Readable when something changed.
impl AsFd for Service {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.inbox.as_fd()
    }
}

async fn run(
    connection: Connection,
    outbox: Outbox<Option<Profiles>>,
    chosen: Receiver<Profile>,
) -> zbus::Result<()> {
    let mut news = SelectAll::new();
    for (name, path) in SERVICES {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(name)?
            .path(path)?
            .interface(PROPERTIES)?
            .build();
        news.push(MessageStream::for_match_rule(rule, &connection, None).await?);
        // It can start later, or again.
        news.push(bus::owner_changes(&connection, name).await?);
    }
    pin_mut!(chosen);
    // D-Bus may have to start it first. Whoever stops it later wants it to stay that way.
    let mut found = find(&connection, true).await;
    loop {
        // Whoever chose another one meanwhile waits for that, and not for what was before.
        if chosen.is_empty() {
            outbox.send(found.as_ref().map(|(_, profiles)| profiles.clone()));
        }
        futures_util::select! {
            _ = news.select_next_some() => {}
            profile = chosen.next() => {
                let Some(mut profile) = profile else { return Ok(()) };
                // Only the last one counts.
                while let Ok(later) = chosen.try_recv() {
                    profile = later;
                }
                if let Some((service, _)) = found {
                    if let Err(err) = set(&connection, service, profile).await {
                        eprintln!("tap-shell: could not change the power profile: {err}");
                    }
                }
            }
            complete => return Ok(()),
        }
        found = find(&connection, false).await;
    }
}

/// A service that answers, and what it says.
async fn find(connection: &Connection, may_start: bool) -> Option<((&str, &str), Profiles)> {
    for service in SERVICES {
        if let Ok(profiles) = read(connection, service, may_start).await {
            return Some((service, profiles));
        }
    }
    None
}

async fn read(
    connection: &Connection,
    (name, path): (&str, &str),
    may_start: bool,
) -> zbus::Result<Profiles> {
    let service: Proxy = Builder::new(connection)
        .destination(name)?
        .path(path)?
        .interface(PROPERTIES)?
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let all: Properties = if may_start {
        service.call("GetAll", &(name,)).await?
    } else {
        let flags = MethodFlags::NoAutoStart.into();
        let reply = service.call_with_flags("GetAll", flags, &(name,)).await?;
        reply.ok_or(zbus::Error::InvalidReply)?
    };
    profiles(&all).ok_or(zbus::Error::InvalidReply)
}

fn profiles(all: &Properties) -> Option<Profiles> {
    let active: String = property(all, ACTIVE)?;
    let offered: Vec<Properties> = property(all, "Profiles")?;
    let offered: Vec<String> = offered
        .iter()
        .filter_map(|about| property(about, "Profile"))
        .collect();
    let is_offered = |profile: &Profile| offered.iter().any(|name| name == profile.name());
    Some(Profiles {
        all: Profile::ALL.into_iter().filter(is_offered).collect(),
        active: Profile::named(&active),
    })
}

async fn set(
    connection: &Connection,
    (name, path): (&str, &str),
    profile: Profile,
) -> zbus::Result<()> {
    let value = Value::from(profile.name());
    bus::set_property(connection, (name, path, name), ACTIVE, value).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_one_is_one_that_is_there() {
        let mut profiles = Profiles {
            all: vec![Profile::PowerSaver, Profile::Balanced],
            active: Some(Profile::PowerSaver),
        };
        assert_eq!(profiles.next(), Some(Profile::Balanced));
        profiles.active = Some(Profile::Balanced);
        assert_eq!(profiles.next(), Some(Profile::PowerSaver));
        // Some programs add their own.
        profiles.active = None;
        assert_eq!(profiles.next(), Some(Profile::PowerSaver));
        profiles.all.clear();
        assert_eq!(profiles.next(), None);
    }
}
