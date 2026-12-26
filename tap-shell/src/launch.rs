//! Starts apps, and remembers which were started last.

use std::{
    io::ErrorKind,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use rustix::process::{getpid, Pid};
use tapdraw::App;

/// So many are remembered.
const MOST: usize = 30;

/// Start an app so that it does not end along with this program. `terminal` is the command
/// for those that need one.
pub fn start(app: &App, terminal: &str) -> std::io::Result<()> {
    let mut command = Command::new("/bin/sh");
    // The shell ends at once, and nobody has to wait for the app. It gets a process group of
    // its own, because whatever stops this one would stop it as well.
    if app.terminal {
        let script = format!("{terminal} \"$@\" &");
        command.args(["-c", &script, "sh"]);
    } else {
        command.args(["-c", "\"$@\" &", "sh"]);
    }
    command.args(&app.command).process_group(0);
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let dir = app.dir.clone().or_else(home);
    if let Some(dir) = dir.filter(|dir| dir.is_dir()) {
        command.current_dir(dir);
    }
    let nothing = Stdio::null;
    command.stdin(nothing()).stdout(nothing()).stderr(nothing());
    command.status().map(drop)
}

/// Whether there is such a program.
pub fn is_there(program: &Path) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    // A path that begins with a slash takes the place of the directory.
    std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
}

/// The apps that were started last, the newest first.
#[derive(Debug, Default)]
pub struct Recent {
    path: Option<PathBuf>,
    pub ids: Vec<String>,
}

impl Recent {
    pub fn load(path: Option<PathBuf>) -> Self {
        let text = path.as_ref().map(std::fs::read_to_string);
        let text = text.and_then(Result::ok).unwrap_or_default();
        let lines = text.lines().filter(|line| !line.is_empty());
        Self {
            ids: lines.take(MOST).map(Into::into).collect(),
            path,
        }
    }

    pub fn add(&mut self, id: &str) {
        if self.ids.first().is_some_and(|first| first == id) {
            return;
        }
        self.ids.retain(|known| known != id);
        self.ids.insert(0, id.into());
        self.ids.truncate(MOST);
        if let Err(err) = self.save() {
            eprintln!("tap-shell: cannot remember which apps were started: {err}");
        }
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let dir = path.parent().ok_or(ErrorKind::InvalidInput)?;
        std::fs::create_dir_all(dir)?;
        // Never leave half of it behind.
        let new = path.with_extension(Pid::as_raw(Some(getpid())).to_string());
        std::fs::write(&new, self.ids.join("\n") + "\n")?;
        std::fs::rename(new, path)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn the_newest_comes_first_and_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new/recent");
        let mut recent = Recent::load(Some(path.clone()));
        assert!(recent.ids.is_empty());
        for id in ["a", "b", "a", "c"] {
            recent.add(id);
        }
        assert_eq!(recent.ids, ["c", "a", "b"]);
        assert_eq!(Recent::load(Some(path)).ids, recent.ids);
        (0..50).for_each(|id| recent.add(&id.to_string()));
        assert_eq!(recent.ids.len(), MOST);
        Recent::load(None).add("x");
    }

    #[test]
    fn apps_start_on_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let script = "cd \"$1\"; printf '%s|' \"$PWD\" \"$2\" > new; mv new done; sleep 0.1";
        let path = dir.path().to_str().unwrap();
        let words = ["sh", "-c", script, "sh", path, "a 'b\" $c"];
        let mut app = App {
            command: words.map(Into::into).into(),
            dir: Some("/".into()),
            ..App::default()
        };
        for terminal in [false, true] {
            app.terminal = terminal;
            let started = Instant::now();
            start(&app, "env -u SOMETHING").unwrap();
            let done = dir.path().join("done");
            while !done.exists() {
                assert!(started.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(5));
            }
            let text = std::fs::read_to_string(&done).unwrap();
            assert_eq!(text, format!("{path}|a 'b\" $c|"));
            std::fs::remove_file(done).unwrap();
        }
    }
}
