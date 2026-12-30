//! The list of tray icons that apps sign up on. There is one for all programs, which any
//! shell can provide. This one is used when no other shell has it.

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, PoisonError},
};

use futures_util::StreamExt;
use zbus::{
    fdo, interface, message::Header, names::BusName, object_server::SignalEmitter, zvariant,
    Connection,
};

use super::{owner_changes, split};

pub const NAME: &str = "org.kde.StatusNotifierWatcher";
pub const PATH: &str = "/StatusNotifierWatcher";
/// Where an icon is if its app only gives a name.
const USUAL_PATH: &str = "/StatusNotifierItem";
/// More icons than this are not from apps that mean well.
pub const MOST: usize = 100;

/// The addresses of all icons.
type Icons = Arc<Mutex<BTreeSet<String>>>;

#[derive(Default)]
pub struct Watcher {
    icons: Icons,
}

impl Watcher {
    /// Add an icon. Returns whether it is new.
    pub fn add(&self, key: &str) -> bool {
        let mut icons = self.icons.lock().unwrap_or_else(PoisonError::into_inner);
        icons.len() < MOST && icons.insert(key.into())
    }

    /// Wait until the app of an icon is gone, and tell everyone.
    pub async fn follow(icons: Icons, connection: Connection, key: String) {
        if let Some((app, _)) = split(&key) {
            let changes = owner_changes(&connection, app).await;
            // It may have gone before that was set up.
            let is_there = crate::bus::has_owner(&connection, app).await;
            if let (Ok(mut changes), true) = (changes, is_there) {
                while let Some(change) = changes.next().await {
                    if super::is_gone(&change) {
                        break;
                    }
                }
            }
        }
        icons
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
        if let Ok(emitter) = SignalEmitter::new(&connection, PATH) {
            let _ = Self::status_notifier_item_unregistered(&emitter, &key).await;
        }
    }

    pub fn icons(&self) -> Icons {
        self.icons.clone()
    }
}

/// Where an icon is, from what its app says and who it is. Some give the name of the app and
/// others the path of the icon.
fn address(service: &str, sender: &str) -> Option<String> {
    let (app, path) = if service.starts_with('/') {
        (sender, service)
    } else {
        (service, USUAL_PATH)
    };
    BusName::try_from(app).ok()?;
    zvariant::ObjectPath::try_from(path).ok()?;
    Some(format!("{app}{path}"))
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let sender = header.sender().map(|name| name.as_str());
        let key = address(service, sender.unwrap_or_default())
            .ok_or_else(|| fdo::Error::InvalidArgs("not the address of an icon".into()))?;
        if self.add(&key) {
            Self::status_notifier_item_registered(&emitter, &key).await?;
            let follow = Self::follow(self.icons(), connection.clone(), key);
            connection.executor().spawn(follow, "tray icon").detach();
        }
        Ok(())
    }

    /// Whoever asks can show icons. There always is one, as this program does.
    async fn register_status_notifier_host(
        &self,
        _service: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        Ok(Self::status_notifier_host_registered(&emitter).await?)
    }

    #[zbus(property)]
    async fn registered_status_notifier_items(&self) -> Vec<String> {
        let icons = self.icons.lock().unwrap_or_else(PoisonError::into_inner);
        icons.iter().cloned().collect()
    }

    #[zbus(property)]
    async fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_give_their_address_in_two_ways() {
        let from = |service| address(service, ":1.5");
        let path = "/org/ayatana/NotificationItem/x";
        assert_eq!(from(path), Some(format!(":1.5{path}")));
        let name = "org.kde.StatusNotifierItem-4077-1";
        assert_eq!(from(name), Some(format!("{name}/StatusNotifierItem")));
        assert_eq!(from(""), None);
        assert_eq!(from("/not a path"), None);
        assert_eq!(from("not a name"), None);
    }
}
