//! Whether the desktop is light or dark, from the XDG desktop portal.

use futures_util::StreamExt;
use zbus::{
    block_on,
    zvariant::{OwnedValue, Value},
    Connection,
};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
const COLOR_SCHEME: &str = "color-scheme";

/// Report whether the desktop prefers a light color scheme, now and on each change.
/// Blocks until the portal disconnects or `changed` returns `false`.
pub fn watch_color_scheme(mut changed: impl FnMut(bool) -> bool) -> zbus::Result<()> {
    block_on(async move {
        let connection = Connection::session().await?;
        let settings = zbus::Proxy::new(&connection, PORTAL, PORTAL_PATH, SETTINGS).await?;
        // Listen first so no change is missed before the initial Read returns.
        let mut changes = settings.receive_signal("SettingChanged").await?;
        let now: zbus::Result<OwnedValue> =
            settings.call("Read", &(APPEARANCE, COLOR_SCHEME)).await;
        if let Some(light) = now.ok().and_then(|value| color_scheme_is_light(&value)) {
            if !changed(light) {
                return Ok(());
            }
        }
        while let Some(change) = changes.next().await {
            let body = change.body();
            let Ok((group, key, value)) = body.deserialize::<(&str, &str, Value<'_>)>() else {
                continue;
            };
            if (group, key) != (APPEARANCE, COLOR_SCHEME) {
                continue;
            }
            if let Some(light) = color_scheme_is_light(&value) {
                if !changed(light) {
                    break;
                }
            }
        }
        Ok(())
    })
}

/// Decode `org.freedesktop.appearance.color-scheme`: `1` is dark, `2` is light, and `0` (no
/// preference) is treated as light to match GTK/GNOME and `tapboard`.
pub fn color_scheme_is_light(value: &Value<'_>) -> Option<bool> {
    match value {
        // `Read` wraps its answer in an extra variant.
        Value::Value(inner) => color_scheme_is_light(inner),
        Value::U32(scheme) => Some(*scheme != 1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_color_scheme_values() {
        let read = |scheme: u32| color_scheme_is_light(&Value::Value(Box::new(Value::U32(scheme))));
        assert_eq!([0, 1, 2].map(read), [Some(true), Some(false), Some(true)]);
        assert_eq!(color_scheme_is_light(&Value::U32(1)), Some(false));
        assert_eq!(color_scheme_is_light(&Value::Bool(true)), None);
    }
}
