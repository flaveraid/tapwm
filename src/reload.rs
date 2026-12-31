//! Using the settings files, now and whenever they change.

use std::{
    error::Error,
    path::{Path, PathBuf},
    time::Duration,
};

use smithay::{
    desktop::layer_map_for_output,
    reexports::calloop::{
        generic::Generic,
        timer::{TimeoutAction, Timer},
        Interest, Mode as PollMode, PostAction,
    },
};
use tapdraw::Watch;
use tracing::{info, warn};

use crate::{backend::Backend, colors, config::Config, state::App};

/// How long to wait for the rest when a settings file changes.
const SETTLING_TIME: Duration = Duration::from_millis(50);

impl App {
    /// Use this settings file and the color file next to it, now and whenever they change.
    pub fn watch_config(&mut self, path: PathBuf) {
        let color_path = colors::path(&path);
        if let Err(err) = self.watch_files(vec![path.clone(), color_path.clone()]) {
            warn!(%err, "changes to the settings are not noticed until the next start");
        }
        self.settings.use_files(path, color_path);
        self.reload_config();
    }

    fn watch_files(&self, paths: Vec<PathBuf>) -> Result<(), Box<dyn Error>> {
        let source = Generic::new(Watch::new(paths)?, Interest::READ, PollMode::Level);
        self.loop_handle
            .insert_source(source, |_, watch, app| {
                app.plan_reload();
                Ok(match watch.read() {
                    Ok(()) => PostAction::Continue,
                    Err(err) => {
                        warn!(%err, "changes to the settings are no longer noticed");
                        PostAction::Remove
                    }
                })
            })
            .map_err(|err| err.error)?;
        Ok(())
    }

    fn plan_reload(&mut self) {
        if self.settings.reload_planned {
            return;
        }
        let timer = Timer::from_duration(SETTLING_TIME);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.settings.reload_planned = false;
            app.reload_config();
            TimeoutAction::Drop
        });
        self.settings.reload_planned = timer.is_ok();
    }

    /// Change something in the settings file, and use it.
    pub fn change_setting(&mut self, name: &str, value: &str) {
        if self.settings.write(name, value) {
            self.reload_config();
        }
    }

    fn reload_config(&mut self) {
        let changes = self.settings.read_changes();
        if let Some(text) = &changes.config {
            self.use_settings(text);
        }
        if changes.config.is_some() || changes.colors {
            self.use_colors();
        }
    }

    pub fn desktop_theme_changed(&mut self, light: bool) {
        if self.settings.prefer_light(light) {
            self.use_colors();
        }
    }

    fn use_colors(&mut self) {
        self.settings.mix_colors();
        self.monitors.redraw_all();
    }

    fn use_settings(&mut self, text: &str) {
        let path = self.settings.path().map(Path::to_owned);
        let (config, mut problems) = Config::parse(text);
        problems.extend(self.wallpaper_problem(&config));
        for problem in &problems {
            warn!(?path, "problem in settings: {problem}");
        }
        if let Some(path) = &path {
            self.show_problems(path, problems);
        }
        info!(?path, "settings loaded");
        self.input.set_gestures(&config.gestures);
        let before = std::mem::replace(&mut self.settings.config, config);
        if self.settings.config.when_unused != before.when_unused {
            self.plan_steps_anew();
        }
        if self.settings.config.on_screen_keyboard_auto != before.on_screen_keyboard_auto {
            self.show_keys_as_newly_set(before.on_screen_keyboard_auto);
        }
        if !self.settings.config.show_touches {
            self.input.touches.clear();
        }
        for monitor in self.monitors.iter_mut() {
            monitor.strip.set_gap(self.settings.config.separator_width);
            monitor.set_timings(&self.settings.config.animations);
            if let Some(output) = &monitor.output {
                layer_map_for_output(output).arrange();
            }
        }
        for id in self.monitors.ids() {
            self.resize_windows(id);
        }
        self.use_monitor_settings(&before);
        self.update_wallpaper();
        if let Some(Backend::Tty(tty)) = &mut self.backend {
            tty.configure_touchpads(&self.settings.config.touchpad);
        }
        self.follow_tablet();
    }
}
