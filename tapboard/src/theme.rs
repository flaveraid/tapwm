//! Finds out whether the desktop is dark or light, from the settings portal
//! (org.freedesktop.portal.Settings). Desktop shells and GNOME announce it there.

use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{OwnedValue, Value},
};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.Settings";
const GROUP: &str = "org.freedesktop.appearance";
const KEY: &str = "color-scheme";

/// Tell `changed` whether the desktop is light, now and whenever that changes. This
/// waits for changes, so it needs a thread. It ends if there is nobody to ask, or once
/// `changed` returns false.
pub fn watch(mut changed: impl FnMut(bool) -> bool) -> zbus::Result<()> {
    let bus = Connection::session()?;
    let settings = Proxy::new(&bus, SERVICE, PATH, INTERFACE)?;
    // Listen first, so that no change is missed.
    let changes = settings.receive_signal("SettingChanged")?;
    let now: zbus::Result<OwnedValue> = settings.call("Read", &(GROUP, KEY));
    if let Some(light) = now.ok().and_then(|value| is_light(&value)) {
        if !changed(light) {
            return Ok(());
        }
    }
    for change in changes {
        let body = change.body();
        let Ok((group, key, value)) = body.deserialize::<(&str, &str, Value)>() else {
            continue;
        };
        if (group, key) != (GROUP, KEY) {
            continue;
        }
        if let Some(light) = is_light(&value) {
            if !changed(light) {
                break;
            }
        }
    }
    Ok(())
}

/// 1 is dark and 2 is light. 0 is no preference, which apps show as light, and which
/// GNOME uses for its light style.
fn is_light(value: &Value) -> Option<bool> {
    match value {
        // `Read` wraps its answer twice.
        Value::Value(inner) => is_light(inner),
        Value::U32(scheme) => Some(*scheme != 1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_wish_for_dark_is_dark() {
        let read = |scheme: u32| is_light(&Value::Value(Box::new(Value::U32(scheme))));
        assert_eq!([0, 1, 2].map(read), [Some(true), Some(false), Some(true)]);
        assert_eq!(is_light(&Value::U32(1)), Some(false));
        assert_eq!(is_light(&Value::Bool(true)), None);
    }
}
