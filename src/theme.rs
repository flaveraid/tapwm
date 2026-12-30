//! Follows the desktop color scheme from the settings portal.

use smithay::reexports::calloop::channel::{self, Event};
use tapdraw::portal::watch_color_scheme;
use tracing::{info, warn};

use crate::App;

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
            if let Err(err) = watch_color_scheme(|light| sender.send(light).is_ok()) {
                info!("desktop color scheme unavailable: {err}");
            }
        });
    if let Err(err) = spawned {
        warn!(%err, "cannot start desktop color scheme watcher");
    }
}
