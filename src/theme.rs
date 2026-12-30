//! Follows the desktop color scheme from `org.freedesktop.portal.Settings`.

use smithay::reexports::calloop::channel::{self, Event, Sender};
use tracing::{info, warn};
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{OwnedValue, Value},
};

use crate::App;

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.Settings";
const GROUP: &str = "org.freedesktop.appearance";
const KEY: &str = "color-scheme";

/// Start watching the desktop color scheme on a background thread.
pub fn watch(app: &App) {
    let (sender, changes) = channel::channel::<bool>();
    let source = app
        .loop_handle
        .insert_source(changes, |event, _, app| match event {
            Event::Msg(light) => app.desktop_theme_changed(light),
            Event::Closed => {}
        });
    if let Err(err) = source {
        warn!(%err, "cannot follow the desktop color scheme");
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("theme".into())
        .spawn(move || {
            if let Err(err) = listen(&sender) {
                info!("desktop color scheme unavailable: {err}");
            }
        });
    if let Err(err) = spawned {
        warn!(%err, "cannot start desktop color scheme watcher");
    }
}

fn listen(sender: &Sender<bool>) -> zbus::Result<()> {
    let bus = Connection::session()?;
    let settings = Proxy::new(&bus, SERVICE, PATH, INTERFACE)?;
    // Listen first so no change is missed before the initial Read returns.
    let changes = settings.receive_signal("SettingChanged")?;
    let now: zbus::Result<OwnedValue> = settings.call("Read", &(GROUP, KEY));
    if let Some(light) = now.ok().and_then(|value| is_light(&value)) {
        if sender.send(light).is_err() {
            return Ok(());
        }
    }
    for change in changes {
        let body = change.body();
        let Ok((group, key, value)) = body.deserialize::<(&str, &str, Value<'_>)>() else {
            continue;
        };
        if (group, key) != (GROUP, KEY) {
            continue;
        }
        if let Some(light) = is_light(&value) {
            if sender.send(light).is_err() {
                break;
            }
        }
    }
    Ok(())
}

/// `1` is dark, `2` is light, and `0` (no preference) is treated as light to match GTK/GNOME.
fn is_light(value: &Value<'_>) -> Option<bool> {
    match value {
        // `Read` wraps its answer in an extra variant.
        Value::Value(inner) => is_light(inner),
        Value::U32(scheme) => Some(*scheme != 1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_color_scheme_values() {
        let read = |scheme: u32| is_light(&Value::Value(Box::new(Value::U32(scheme))));
        assert_eq!([0, 1, 2].map(read), [Some(true), Some(false), Some(true)]);
        assert_eq!(is_light(&Value::U32(1)), Some(false));
        assert_eq!(is_light(&Value::Bool(true)), None);
    }
}
