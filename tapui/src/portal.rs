//! Folder picker using the XDG Desktop Portal (`org.freedesktop.portal.FileChooser`).

use std::{
    collections::HashMap,
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use futures_util::StreamExt;
use zbus::{
    block_on,
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
    Connection, MatchRule, MessageStream,
};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const FILE_CHOOSER: &str = "org.freedesktop.portal.FileChooser";
const REQUEST: &str = "org.freedesktop.portal.Request";

static NEXT: AtomicU64 = AtomicU64::new(1);

/// Ask the desktop portal to pick a directory. Returns `Ok(None)` if the user cancelled.
pub fn pick_folder(title: &str, current: Option<&Path>) -> Result<Option<PathBuf>, String> {
    block_on(open_folder(title, current))
        .map_err(|err| format!("Could not open folder picker: {err}"))
}

async fn open_folder(title: &str, current: Option<&Path>) -> zbus::Result<Option<PathBuf>> {
    let connection = Connection::session().await?;
    let sender = connection
        .unique_name()
        .map(|name| name.as_str().trim_start_matches(':').replace('.', "_"))
        .unwrap_or_default();
    let token = format!(
        "tap_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let expected = format!("{PORTAL_PATH}/request/{sender}/{token}");

    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(PORTAL)?
        .interface(REQUEST)?
        .member("Response")?
        .path(expected.as_str())?
        .build();
    let mut responses = MessageStream::for_match_rule(rule, &connection, None).await?;

    let mut options: HashMap<&str, Value<'_>> = HashMap::new();
    options.insert("handle_token", Value::from(token.as_str()));
    options.insert("directory", Value::from(true));
    options.insert("modal", Value::from(true));
    let folder_bytes = current.filter(|dir| dir.is_dir()).map(|dir| {
        let mut bytes = dir.as_os_str().as_encoded_bytes().to_vec();
        bytes.push(0);
        bytes
    });
    if let Some(bytes) = &folder_bytes {
        options.insert("current_folder", Value::from(bytes.as_slice()));
    }

    let reply = connection
        .call_method(
            Some(PORTAL),
            PORTAL_PATH,
            Some(FILE_CHOOSER),
            "OpenFile",
            &("", title, options),
        )
        .await?;
    let request_path: OwnedObjectPath = reply.body().deserialize()?;
    if request_path.as_str() != expected {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(PORTAL)?
            .interface(REQUEST)?
            .member("Response")?
            .path(request_path.as_str())?
            .build();
        responses = MessageStream::for_match_rule(rule, &connection, None).await?;
    }

    let Some(message) = responses.next().await else {
        return Ok(None);
    };
    let message = message?;
    let (code, results): (u32, HashMap<String, OwnedValue>) = message.body().deserialize()?;
    if code != 0 {
        return Ok(None);
    }
    let Some(uris) = results.get("uris") else {
        return Ok(None);
    };
    let uris = Vec::<String>::try_from(uris.clone())?;
    Ok(uris.first().and_then(|uri| path_from_uri(uri)))
}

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

/// Decode a `file://` URI into a local path.
pub fn path_from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // Allow `file:///path` and `file://localhost/path`.
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path.starts_with('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut iter = path.bytes();
    while let Some(byte) = iter.next() {
        if byte == b'%' {
            let hi = iter.next()?;
            let lo = iter.next()?;
            let hex = [hi, lo];
            let hex = std::str::from_utf8(&hex).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    Some(PathBuf::from(OsString::from_vec(bytes)))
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

    #[test]
    fn decodes_file_uris() {
        assert_eq!(
            path_from_uri("file:///home/me/My%20Pictures/Wallpapers"),
            Some(PathBuf::from("/home/me/My Pictures/Wallpapers"))
        );
        assert_eq!(
            path_from_uri("file://localhost/data/walls"),
            Some(PathBuf::from("/data/walls"))
        );
        assert_eq!(
            path_from_uri("file:///home/me/Bilder%20%C3%BC"),
            Some(PathBuf::from("/home/me/Bilder ü"))
        );
        assert_eq!(path_from_uri("https://example.com/a"), None);
        assert_eq!(path_from_uri("file://remote/share"), None);
        assert_eq!(path_from_uri("file:///bad%2"), None);
    }
}
