//! Has the picture behind the windows shown, by the program that the settings name, and runs
//! another command when the picture changes.

use std::{
    path::{Path, PathBuf},
    process::{Child, Command},
    thread,
    time::Duration,
};

use tracing::warn;

use crate::{config::Config, state::App};

/// The old picture stays this long, until the new one shows.
const OVERLAP: Duration = Duration::from_secs(3);

#[derive(Debug, Default)]
pub struct Wallpaper {
    /// There is a screen to show it on.
    is_ready: bool,
    /// The file and the program that the settings named last.
    shown: (String, String),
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

fn problem(config: &Config, has_program: impl FnOnce(&str) -> bool) -> Option<String> {
    let path = &config.wallpaper;
    let program = config.wallpaper_program.split_whitespace().next();
    if path.is_empty() {
        None
    } else if !expand(path).is_file() {
        Some(format!("wallpaper: there is no file {path}"))
    } else {
        program
            .filter(|program| !has_program(program))
            .map(|program| format!("wallpaper needs {program}, which is not installed"))
    }
}

impl App {
    /// Why there will be no wallpaper, although the settings ask for one.
    pub fn wallpaper_problem(&self, config: &Config) -> Option<String> {
        problem(config, |program| self.is_installed(program))
    }

    /// Show the wallpaper from now on.
    pub fn start_wallpaper(&mut self) {
        self.wallpaper.is_ready = true;
        self.update_wallpaper();
    }

    /// A command with the name of the file at its end, as a word of its own so that any will do.
    fn command_for(&self, command: &str, file: &Path) -> Command {
        let mut command = self.shell(&format!("{command} \"$1\""));
        command.arg("sh").arg(file);
        command
    }

    /// Start or stop the program if the settings have changed.
    pub fn update_wallpaper(&mut self) {
        let (path, program) = (
            &self.settings.config.wallpaper,
            &self.settings.config.wallpaper_program,
        );
        let (old_path, old_program) = &self.wallpaper.shown;
        if !self.wallpaper.is_ready || (old_path, old_program) == (path, program) {
            return;
        }
        let file = Some(expand(path)).filter(|file| file.is_file());
        let mut new = None;
        if let Some(file) = file {
            let after = &self.settings.config.wallpaper_after;
            if old_path != path && !after.is_empty() {
                self.run_in_background(&mut self.command_for(after, &file));
            }
            if !program.is_empty() {
                new = self
                    .command_for(&format!("exec {program}"), &file)
                    .spawn()
                    .inspect_err(|err| warn!(%err, "could not start {program}"))
                    .ok();
            }
        }
        let delay = if new.is_some() {
            OVERLAP
        } else {
            Duration::ZERO
        };
        self.wallpaper.shown = (path.clone(), program.clone());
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
        let message = problem(&config, |_| true).unwrap();
        assert!(message.contains("/nowhere/a.jpg"), "{message}");
        assert_eq!(problem(&Config::default(), |_| true), None);
    }

    #[test]
    fn the_program_is_the_one_in_the_settings() {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/wallpaper.jpg");
        let text = format!("wallpaper = '{file}'\nwallpaper-program = 'other -i'");
        let (config, _) = Config::parse(&text);
        let message = problem(&config, |program| program != "other").unwrap();
        assert!(message.contains("other"), "{message}");
        assert_eq!(problem(&config, |program| program == "other"), None);
        assert_eq!(Config::default().wallpaper_program, "");
    }
}
