//! Runs the program that shows the picture behind the windows.

use std::{
    path::{Path, PathBuf},
    process::Child,
    thread,
    time::Duration,
};

use tracing::warn;

use crate::{config::Config, state::App};

/// The name of a file comes as a word of its own, so that any will do.
const COMMAND: &str = "exec swaybg -m fill -i \"$1\"";
const PROGRAM: &str = "swaybg";
/// The old picture stays this long, until the new one shows.
const OVERLAP: Duration = Duration::from_secs(3);

#[derive(Debug, Default)]
pub struct Wallpaper {
    /// There is a screen to show it on.
    is_ready: bool,
    /// What the setting was when the program started.
    path: String,
    child: Option<Child>,
}

impl Drop for Wallpaper {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// `~` is the home folder.
fn expand(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => path.into(),
    }
}

fn problem(config: &Config, has_program: impl FnOnce() -> bool) -> Option<String> {
    let path = &config.wallpaper;
    if path.is_empty() {
        None
    } else if !expand(path).is_file() {
        Some(format!("wallpaper: there is no file {path}"))
    } else if !has_program() {
        Some(format!("wallpaper needs {PROGRAM}, which is not installed"))
    } else {
        None
    }
}

impl App {
    /// Why there will be no wallpaper, although the settings ask for one.
    pub fn wallpaper_problem(&self, config: &Config) -> Option<String> {
        problem(config, || self.is_installed(PROGRAM))
    }

    /// Show the wallpaper from now on.
    pub fn start_wallpaper(&mut self) {
        self.wallpaper.is_ready = true;
        self.update_wallpaper();
    }

    /// Start or stop the program if the setting has changed.
    pub fn update_wallpaper(&mut self) {
        let path = &self.config.wallpaper;
        if !self.wallpaper.is_ready || self.wallpaper.path == *path {
            return;
        }
        let new = if path.is_empty() || self.wallpaper_problem(&self.config).is_some() {
            None
        } else {
            let mut command = self.shell(COMMAND);
            let child = command.arg("sh").arg(expand(path)).spawn();
            child
                .inspect_err(|err| warn!(%err, "could not start {PROGRAM}"))
                .ok()
        };
        let delay = if new.is_some() {
            OVERLAP
        } else {
            Duration::ZERO
        };
        self.wallpaper.path.clone_from(path);
        if let Some(mut old) = std::mem::replace(&mut self.wallpaper.child, new) {
            thread::spawn(move || {
                thread::sleep(delay);
                let _ = old.kill();
                old.wait()
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wallpaper_that_is_not_there_is_reported() {
        let (config, problems) = Config::parse("wallpaper = '/nowhere/a.jpg'");
        assert_eq!(problems, Vec::<String>::new());
        let message = problem(&config, || true).unwrap();
        assert!(message.contains("/nowhere/a.jpg"), "{message}");
        assert_eq!(problem(&Config::default(), || true), None);
    }
}
