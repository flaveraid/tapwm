//! Runs apps that only know X11, with the help of xwayland-satellite.
//!
//! tapwm claims an X11 display and listens there, but starts the program only once an app
//! connects. Its windows are normal Wayland windows to tapwm.

use std::{
    fs::{self, DirBuilder, OpenOptions, Permissions},
    io::{self, ErrorKind, Write},
    os::{
        fd::OwnedFd,
        unix::{
            fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
            net::UnixListener,
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::Child,
    time::{Duration, Instant},
};

use smithay::reexports::{
    calloop::{
        channel::{self, Event, Sender},
        generic::Generic,
        timer::{TimeoutAction, Timer},
        Interest, Mode, PostAction, RegistrationToken,
    },
    rustix::{
        fs::Mode as FileMode,
        process::{geteuid, getpid, test_kill_process, umask, Pid},
    },
};
use tracing::{debug, info, warn};

use crate::state::App;

const DISPLAYS: std::ops::Range<u32> = 0..33;

/// It did not work if it ends within this time. Then the same time passes before the next
/// attempt.
const SHORT: Duration = Duration::from_secs(5);
const ATTEMPTS: u32 = 3;

#[derive(Debug, Default)]
pub struct X11 {
    display: Option<Display>,
    waiting: Option<RegistrationToken>,
    ended: Option<Sender<()>>,
    started: Option<Instant>,
    failures: u32,
}

impl X11 {
    /// What apps find in `DISPLAY`.
    pub fn display(&self) -> Option<String> {
        let display = self.display.as_ref()?;
        Some(format!(":{}", display.number))
    }

    /// The same, but only while an app has started the X server.
    pub fn display_in_use(&self) -> Option<String> {
        self.started.and_then(|_| self.display())
    }
}

/// A display number that nobody else uses, for as long as this exists.
#[derive(Debug)]
struct Display {
    number: u32,
    listener: UnixListener,
    socket: PathBuf,
    // Dropped last, because it guards the socket.
    _lock: LockFile,
}

impl Drop for Display {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket);
    }
}

impl Display {
    /// Claim the first free one, with files under `root`, which is `/tmp` for real.
    fn claim(root: &Path) -> io::Result<Self> {
        let sockets = root.join(".X11-unix");
        match DirBuilder::new().mode(0o1777).create(&sockets) {
            Ok(()) => fs::set_permissions(&sockets, Permissions::from_mode(0o1777))?,
            Err(err) if err.kind() == ErrorKind::AlreadyExists => check_owner(&sockets)?,
            Err(err) => return Err(err),
        }
        for number in DISPLAYS {
            let Some(lock) = LockFile::create(root.join(format!(".X{number}-lock")))? else {
                continue;
            };
            let socket = sockets.join(format!("X{number}"));
            // Left over, as nobody has the lock. It can still belong to someone else.
            let _ = fs::remove_file(&socket);
            // X11 apps can watch each other type, so keep other users out from the start.
            let old = umask(FileMode::RWXG | FileMode::RWXO);
            let bound = UnixListener::bind(&socket);
            umask(old);
            let listener = match bound {
                Ok(listener) => listener,
                Err(err) => {
                    debug!(?socket, %err, "skipping an X11 display");
                    continue;
                }
            };
            fs::set_permissions(&socket, Permissions::from_mode(0o700))?;
            return Ok(Self {
                number,
                listener,
                socket,
                _lock: lock,
            });
        }
        Err(io::Error::other("all X11 displays are taken"))
    }
}

/// Whoever owns the directory, or may rename what is in it, could put a socket of their own in
/// place of ours and watch everything that X11 apps do.
fn check_owner(sockets: &Path) -> io::Result<()> {
    let about = fs::symlink_metadata(sockets)?;
    let ours = [0, geteuid().as_raw()].contains(&about.uid());
    let (shared, sticky) = (about.mode() & 0o022 != 0, about.mode() & 0o1000 != 0);
    if about.is_dir() && ours && (!shared || sticky) {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "{} is not safe to use, because other users can change what is in it",
        sockets.display()
    )))
}

#[derive(Debug)]
struct LockFile(PathBuf);

impl LockFile {
    /// Returns `None` if another program has it.
    fn create(path: PathBuf) -> io::Result<Option<Self>> {
        for _ in 0..2 {
            let mut options = OpenOptions::new();
            match options.write(true).create_new(true).mode(0o444).open(&path) {
                Ok(mut file) => {
                    let lock = Self(path);
                    // Ten characters and a line break, as X servers expect.
                    writeln!(file, "{:>10}", getpid().as_raw_nonzero())?;
                    return Ok(Some(lock));
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
            if !is_stale(&path) || fs::remove_file(&path).is_err() {
                break;
            }
        }
        Ok(None)
    }
}

impl Drop for LockFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Whether the program that left this lock is gone.
fn is_stale(lock: &Path) -> bool {
    let owner = fs::read_to_string(lock).ok();
    let owner = owner.and_then(|text| text.trim().parse().ok());
    let Some(owner) = owner.filter(|pid| *pid > 0).and_then(Pid::from_raw) else {
        return false;
    };
    // Not allowed to signal it means that it exists.
    test_kill_process(owner) == Err(smithay::reexports::rustix::io::Errno::SRCH)
}

/// Get ready for X11 apps. Has to run before the first program starts, so that it learns
/// about the display.
pub fn listen(app: &mut App, root: &Path) {
    let command = &app.config.x11_command;
    let Some(program) = command.split_whitespace().next() else {
        return;
    };
    if !app.is_installed(program) {
        info!("{program} is not installed, so X11 apps do not work");
        return;
    }
    if let Err(err) = try_listen(app, root) {
        warn!("X11 apps do not work: {err}");
    }
}

fn try_listen(app: &mut App, root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let display = Display::claim(root)?;
    let (sender, ends) = channel::channel();
    app.loop_handle
        .insert_source(ends, |event, _, app| {
            if let Event::Msg(()) = event {
                app.x11_ended();
            }
        })
        .map_err(|err| err.error)?;
    let listener = display.listener.try_clone()?;
    let source = Generic::new(listener, Interest::READ, Mode::Level);
    let waiting = app
        .loop_handle
        .insert_source(source, |_, _, app| {
            app.start_x11();
            // From here on, the program takes the connections.
            Ok(PostAction::Disable)
        })
        .map_err(|err| err.error)?;
    app.x11.display = Some(display);
    app.x11.waiting = Some(waiting);
    app.x11.ended = Some(sender);
    let name = app.x11.display().unwrap_or_default();
    info!("X11 apps can use display {name}");
    Ok(())
}

impl App {
    fn start_x11(&mut self) {
        self.x11.started = Some(Instant::now());
        match self.spawn_x11() {
            Ok(mut child) => {
                info!("started {} for an X11 app", self.config.x11_command);
                let ended = self.x11.ended.clone();
                std::thread::spawn(move || {
                    let _ = child.wait();
                    // Fails only while tapwm ends.
                    ended.map(|ended| ended.send(()))
                });
            }
            Err(err) => {
                warn!("could not start {}: {err}", self.config.x11_command);
                self.x11_ended();
            }
        }
    }

    fn spawn_x11(&self) -> io::Result<Child> {
        let Some(display) = &self.x11.display else {
            return Err(ErrorKind::NotFound.into());
        };
        // It gets the socket as its standard input, number 0.
        let command = format!(
            "exec {} :{} -listenfd 0",
            self.config.x11_command, display.number
        );
        let listener = OwnedFd::from(display.listener.try_clone()?);
        self.shell(&command)
            .env_remove("DISPLAY")
            .stdin(listener)
            .process_group(0)
            .spawn()
    }

    /// Wait for the next app, unless it keeps failing.
    fn x11_ended(&mut self) {
        let short = self
            .x11
            .started
            .take()
            .is_some_and(|at| at.elapsed() < SHORT);
        if !short {
            self.x11.failures = 0;
            self.wait_for_x11();
            return;
        }
        self.x11.failures += 1;
        if self.x11.failures >= ATTEMPTS {
            warn!(
                "{} keeps ending at once, so X11 apps do not work. It has to be version 0.7 \
                 or newer, and needs Xwayland",
                self.config.x11_command
            );
            // Apps would wait forever for an answer.
            if let Some(waiting) = std::mem::take(&mut self.x11).waiting {
                self.loop_handle.remove(waiting);
            }
            return;
        }
        let timer = Timer::from_duration(SHORT);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.wait_for_x11();
            TimeoutAction::Drop
        });
        if let Err(err) = timer {
            warn!(%err, "X11 apps do not work any more");
        }
    }

    fn wait_for_x11(&self) {
        if let Some(waiting) = &self.x11.waiting {
            if let Err(err) = self.loop_handle.enable(waiting) {
                warn!(%err, "X11 apps do not work any more");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_are_taken_once_and_freed() {
        let root = tempfile::tempdir().unwrap();
        let first = Display::claim(root.path()).unwrap();
        let second = Display::claim(root.path()).unwrap();
        assert_eq!((first.number, second.number), (0, 1));
        assert_eq!(
            fs::read_to_string(root.path().join(".X0-lock")).unwrap(),
            format!("{:>10}\n", std::process::id())
        );
        drop(first);
        assert!(!root.path().join(".X0-lock").exists());
        assert!(!root.path().join(".X11-unix/X0").exists());
        assert_eq!(Display::claim(root.path()).unwrap().number, 0);
    }

    #[test]
    fn a_directory_that_others_can_change_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let sockets = root.path().join(".X11-unix");
        fs::create_dir(&sockets).unwrap();
        let allow = |mode| fs::set_permissions(&sockets, Permissions::from_mode(mode)).unwrap();
        allow(0o777);
        assert!(Display::claim(root.path()).is_err());
        allow(0o1777);
        assert!(Display::claim(root.path()).is_ok());

        let elsewhere = tempfile::tempdir().unwrap();
        fs::remove_dir_all(&sockets).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), &sockets).unwrap();
        assert!(Display::claim(root.path()).is_err());
    }

    #[test]
    fn a_crash_leaves_the_display_usable() {
        let root = tempfile::tempdir().unwrap();
        let mut gone = std::process::Command::new("true").spawn().unwrap();
        gone.wait().unwrap();
        fs::write(root.path().join(".X0-lock"), format!("{:>10}\n", gone.id())).unwrap();
        fs::write(root.path().join(".X1-lock"), "not a number\n").unwrap();
        fs::create_dir(root.path().join(".X11-unix")).unwrap();
        fs::write(root.path().join(".X11-unix/X0"), "").unwrap();
        let first = Display::claim(root.path()).unwrap();
        let second = Display::claim(root.path()).unwrap();
        assert_eq!((first.number, second.number), (0, 2));
    }
}
