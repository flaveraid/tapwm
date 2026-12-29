//! Has the picture behind the windows shown, by the program that the settings name.

use std::{
    path::{Path, PathBuf},
    process::Child,
    thread,
    time::Duration,
};

use tracing::warn;

use crate::{bar::ON_BAR, config::Config, state::App};

/// The old picture stays this long, until the new one shows.
const OVERLAP: Duration = Duration::from_secs(3);

#[derive(Debug, Default)]
pub struct Wallpaper {
    /// There is a screen to show it on.
    is_ready: bool,
    /// The file and the program that the settings named last.
    shown: (String, String),
    child: Option<Child>,
    /// The file for a connected bar client to show, or empty.
    for_bar: String,
}

impl Wallpaper {
    /// The file that the bar has to show, or empty for none.
    pub fn for_bar(&self) -> &str {
        &self.for_bar
    }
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
            .filter(|program| *program != ON_BAR && !has_program(program))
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

    /// Start or stop the program if the settings have changed.
    pub fn update_wallpaper(&mut self) {
        let (path, program) = (&self.config.wallpaper, &self.config.wallpaper_program);
        let (old_path, old_program) = &self.wallpaper.shown;
        if !self.wallpaper.is_ready || (old_path, old_program) == (path, program) {
            return;
        }
        let file = Some(expand(path)).filter(|file| file.is_file());
        let mut new = None;
        let mut for_bar = String::new();
        match file {
            Some(file) if program == ON_BAR => for_bar = file.to_string_lossy().into_owned(),
            Some(file) if !program.is_empty() => {
                // The name of the file comes as a word of its own, so that any will do.
                let mut command = self.shell(&format!("exec {program} \"$1\""));
                new = command
                    .arg("sh")
                    .arg(file)
                    .spawn()
                    .inspect_err(|err| warn!(%err, "could not start {program}"))
                    .ok();
            }
            _ => {}
        }
        let delay = if new.is_some() {
            OVERLAP
        } else {
            Duration::ZERO
        };
        self.wallpaper.shown = (path.clone(), program.clone());
        self.wallpaper.for_bar = for_bar;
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
        assert_eq!(Config::default().wallpaper_program, ON_BAR);
        let bar_text = format!("wallpaper = '{file}'\nwallpaper-program = '{ON_BAR}'");
        let (bar_config, _) = Config::parse(&bar_text);
        assert_eq!(problem(&bar_config, |_| false), None);
    }
}
