//! Power profiles. power-profiles-daemon and TuneD offer them in the same way.

use std::{collections::HashMap, time::Duration};

use futures_util::StreamExt;
use zbus::{
    block_on,
    connection::Builder,
    message::Type,
    zvariant::{OwnedValue, Value},
    Connection, MatchRule, MessageStream,
};

/// The name of the service and its interface, and its path. Older versions only know the second.
const SERVICES: [(&str, &str); 2] = [
    (
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
    ),
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles"),
];
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// It may have to start first, and TuneD takes its time to change everything.
const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    PowerSaver,
    Balanced,
    Performance,
}

impl Profile {
    pub const ALL: [Self; 3] = [Self::PowerSaver, Self::Balanced, Self::Performance];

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
    /// `None` until that is known.
    pub active: Option<Profile>,
}

impl Profiles {
    /// Before the service has answered.
    pub fn unknown() -> Self {
        Self {
            all: Profile::ALL.into(),
            active: None,
        }
    }

    /// The one after the active one.
    pub fn next(&self) -> Option<Profile> {
        let now = self.all.iter().position(|it| Some(*it) == self.active);
        let next = now.map_or(0, |now| (now + 1) % self.all.len());
        self.all.get(next).copied()
    }
}

/// The service that switches them.
pub struct Service {
    connection: Connection,
    name: &'static str,
    path: &'static str,
}

impl Service {
    /// `None` if there is none.
    pub async fn find(connection: &Connection) -> Option<Self> {
        for (name, path) in SERVICES {
            let service = Self {
                connection: connection.clone(),
                name,
                path,
            };
            if service.read().await.is_ok() {
                return Some(service);
            }
        }
        None
    }

    async fn call<B>(&self, method: &str, body: &B) -> zbus::Result<zbus::Message>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let (name, path) = (Some(self.name), self.path);
        let call = self
            .connection
            .call_method(name, path, Some(PROPERTIES), method, body);
        call.await
    }

    pub async fn read(&self) -> zbus::Result<Profiles> {
        let reply = self.call("GetAll", &(self.name,)).await?;
        let mut all: HashMap<String, OwnedValue> = reply.body().deserialize()?;
        let mut take = |name| all.remove(name).ok_or(zbus::Error::InvalidReply);
        let active = String::try_from(take("ActiveProfile")?)?;
        let offered = Vec::<HashMap<String, OwnedValue>>::try_from(take("Profiles")?)?;
        let is_offered = |profile: &Profile| {
            offered.iter().any(|about| {
                let name = about.get("Profile").map(|name| &**name);
                matches!(name, Some(Value::Str(name)) if name.as_str() == profile.name())
            })
        };
        Ok(Profiles {
            all: Profile::ALL.into_iter().filter(is_offered).collect(),
            active: Profile::named(&active),
        })
    }

    pub async fn set(&self, profile: Profile) -> zbus::Result<()> {
        let value = Value::from(profile.name());
        self.call("Set", &(self.name, "ActiveProfile", value))
            .await
            .map(drop)
    }
}

async fn connect(address: Option<&str>) -> zbus::Result<Connection> {
    let builder = match address {
        Some(address) => Builder::address(address)?,
        None => Builder::system()?,
    };
    builder.method_timeout(PATIENCE).build().await
}

/// Tell what they are now and whenever that changes, or `None` if there is no such service. Only
/// returns when there is nothing more to tell. An address of a D-Bus takes the place of the one of
/// the system.
pub fn watch(address: Option<&str>, tell: impl Fn(Option<Profiles>)) {
    let result = block_on(async {
        let connection = connect(address).await?;
        let Some(service) = Service::find(&connection).await else {
            tell(None);
            return Ok(());
        };
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(service.name)?
            .path(service.path)?
            .interface(PROPERTIES)?
            .build();
        let mut changes = MessageStream::for_match_rule(rule, &connection, None).await?;
        loop {
            tell(service.read().await.ok());
            if changes.next().await.is_none() {
                return Ok(());
            }
        }
    });
    if let Err::<(), zbus::Error>(err) = result {
        eprintln!("power profiles are not available: {err}");
        tell(None);
    }
}

/// Change it, and wait until that is done.
pub fn set(address: Option<&str>, profile: Profile) -> zbus::Result<()> {
    block_on(async {
        let connection = connect(address).await?;
        let service = Service::find(&connection).await;
        let service = service.ok_or(zbus::Error::InterfaceNotFound)?;
        service.set(profile).await
    })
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
