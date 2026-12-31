//! Runs apps that only know X11, with the help of xwayland-satellite.
//!
//! tapwm claims an X11 display and listens there, but starts the program only once an app
//! connects. Its windows are normal Wayland windows to tapwm. Once it ends, tapwm listens again.

use std::{
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{self, ErrorKind, Read, Write},
    os::{
        fd::OwnedFd,
        unix::{
            fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
            net::UnixListener,
        },
    },
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    thread,
};

use smithay::reexports::{
    calloop::{
        channel::{self, Event, Sender},
        generic::Generic,
        Interest, Mode, PostAction, RegistrationToken,
    },
    rustix::{
        fs::OFlags,
        io::Errno,
        process::{geteuid, getpid, test_kill_process, Pid},
    },
};
use tracing::{debug, info, warn};

use crate::state::App;

const DISPLAYS: std::ops::Range<u32> = 0..33;

#[derive(Debug, Default)]
pub struct X11 {
    display: Option<Display>,
}

impl X11 {
    /// What apps find in `DISPLAY`.
    pub fn display(&self) -> Option<String> {
        let display = self.display.as_ref()?;
        Some(format!(":{}", display.number))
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
    /// Drop the apps that still wait. The program could not serve them, and they would start it
    /// again at once.
    fn turn_away(&self) -> io::Result<()> {
        // The program shares this setting, so put it back.
        self.listener.set_nonblocking(true)?;
        while self.listener.accept().is_ok() {}
        self.listener.set_nonblocking(false)
    }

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
            let listener = match bind_private(&sockets, &socket, number) {
                Ok(listener) => listener,
                Err(err) => {
                    debug!(?socket, %err, "skipping an X11 display");
                    continue;
                }
            };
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

/// Bind in a private staging directory and rename atomically so the socket is never
/// accessible to other users, without touching the process-global umask.
fn bind_private(sockets: &Path, socket: &Path, number: u32) -> io::Result<UnixListener> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let stage = sockets.join(format!(
        ".tapwm-X{number}-{}-{seq}",
        getpid().as_raw_nonzero()
    ));
    DirBuilder::new().mode(0o700).create(&stage)?;
    struct CleanDir(PathBuf);
    impl Drop for CleanDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir(&self.0);
        }
    }
    let _dir = CleanDir(stage.clone());
    fs::set_permissions(&stage, Permissions::from_mode(0o700))?;
    let staged = stage.join("sock");
    struct CleanSock(PathBuf);
    impl Drop for CleanSock {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let _sock = CleanSock(staged.clone());
    let listener = UnixListener::bind(&staged)?;
    fs::set_permissions(&staged, Permissions::from_mode(0o700))?;
    fs::rename(&staged, socket)?;
    Ok(listener)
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
struct LockFile {
    path: PathBuf,
    dev: u64,
    ino: u64,
    // Keep the inode alive until drop checks `(dev, ino)` so it cannot be reused.
    _file: File,
}

impl LockFile {
    /// Returns `None` if another program has it.
    fn create(path: PathBuf) -> io::Result<Option<Self>> {
        for _ in 0..2 {
            let mut options = OpenOptions::new();
            match options.write(true).create_new(true).mode(0o444).open(&path) {
                Ok(mut file) => {
                    let meta = file.metadata()?;
                    let (dev, ino) = (meta.dev(), meta.ino());
                    // Ten characters and a line break, as X servers expect.
                    let written = writeln!(file, "{:>10}", getpid().as_raw_nonzero());
                    let lock = Self {
                        path,
                        dev,
                        ino,
                        _file: file,
                    };
                    written?;
                    return Ok(Some(lock));
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
            let Some((dev, ino)) = stale_lock(&path) else {
                break;
            };
            if !remove_if_same(&path, dev, ino) {
                break;
            }
        }
        Ok(None)
    }
}

impl Drop for LockFile {
    fn drop(&mut self) {
        let _ = remove_if_same(&self.path, self.dev, self.ino);
    }
}

fn remove_if_same(path: &Path, dev: u64, ino: u64) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.dev() != dev || meta.ino() != ino {
        return false;
    }
    fs::remove_file(path).is_ok()
}

/// Returns the lockfile's `(dev, ino)` if its owner process is gone and it is safe to clear.
fn stale_lock(lock: &Path) -> Option<(u64, u64)> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(OFlags::NOFOLLOW.bits() as i32)
        .open(lock)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(64).read_to_string(&mut text).ok()?;
    let owner: i32 = text.trim().parse().ok()?;
    let owner = Pid::from_raw(owner).filter(|_| owner > 0)?;
    if owner == getpid() {
        return None;
    }
    // Only treat the lock as stale when the kernel reports no such process.
    // On PID reuse (Ok or EPERM), keep the display skipped rather than removing a live lock.
    (test_kill_process(owner) == Err(Errno::SRCH)).then_some((meta.dev(), meta.ino()))
}

/// Get ready for X11 apps. Has to run before the first program starts, so that it learns
/// about the display.
pub fn listen(app: &mut App, root: &Path) {
    let command = &app.settings.config.x11_command;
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
    let listener = display.listener.try_clone()?;
    let source = Generic::new(listener, Interest::READ, Mode::Level);
    let (ended, endings) = channel::channel();
    let waiting = app
        .loop_handle
        .insert_source(source, move |_, _, app| {
            app.start_x11(ended.clone());
            // From here on, the program takes the connections.
            Ok(PostAction::Disable)
        })
        .map_err(|err| err.error)?;
    app.loop_handle
        .insert_source(endings, move |event, _, app| {
            if let Event::Msg(()) = event {
                app.wait_for_x11(&waiting);
            }
        })
        .map_err(|err| err.error)?;
    app.x11.display = Some(display);
    let name = app.x11.display().unwrap_or_default();
    info!("X11 apps can use display {name}");
    Ok(())
}

impl App {
    fn start_x11(&self, ended: Sender<()>) {
        let failed = ended.clone();
        let started = self.x11_program().and_then(|program| {
            thread::Builder::new()
                .name("x11".into())
                .spawn(move || run(program, &ended))
        });
        if let Err(err) = started {
            warn!(
                "could not start {}: {err}",
                self.settings.config.x11_command
            );
            let _ = failed.send(());
        }
    }

    fn x11_program(&self) -> io::Result<Command> {
        let Some(display) = &self.x11.display else {
            return Err(ErrorKind::NotFound.into());
        };
        // It gets the socket as its standard input, number 0.
        let command = format!(
            "exec {} :{} -listenfd 0",
            self.settings.config.x11_command, display.number
        );
        let listener = OwnedFd::from(display.listener.try_clone()?);
        let mut program = self.shell(&command);
        program.env_remove("DISPLAY").stdin(listener);
        Ok(program)
    }

    fn wait_for_x11(&self, waiting: &RegistrationToken) {
        let Some(display) = &self.x11.display else {
            return;
        };
        if let Err(err) = display.turn_away() {
            warn!("X11 apps do not work any more: {err}");
            return;
        }
        if let Err(err) = self.loop_handle.enable(waiting) {
            warn!("X11 apps do not work any more: {err}");
        }
    }
}

/// Run the program until it ends, and then say so. It ends by itself when tapwm does.
fn run(mut program: Command, ended: &Sender<()>) {
    info!("starting xwayland-satellite for an X11 app");
    match program.status() {
        Ok(status) if status.success() => info!("xwayland-satellite ended"),
        Ok(status) => warn!(
            "xwayland-satellite failed ({status}). It has to be version 0.7 or newer, and needs \
             Xwayland"
        ),
        Err(err) => warn!("could not start xwayland-satellite: {err}"),
    }
    let _ = ended.send(());
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixStream;

    use smithay::reexports::rustix::fs::fcntl_getfl;

    use super::*;

    #[test]
    fn displays_are_taken_once_and_freed() {
        let root = tempfile::tempdir().unwrap();
        let first = Display::claim(root.path()).unwrap();
        let second = Display::claim(root.path()).unwrap();
        assert_eq!((first.number, second.number), (0, 1));
        assert_eq!(
            fs::symlink_metadata(&first.socket).unwrap().mode() & 0o777,
            0o700
        );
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

    #[test]
    fn lock_drop_keeps_a_replaced_lockfile() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(".X0-lock");
        let lock = LockFile::create(path.clone()).unwrap().unwrap();
        fs::remove_file(&path).unwrap();
        fs::write(&path, "other").unwrap();
        drop(lock);
        assert_eq!(fs::read_to_string(&path).unwrap(), "other");
    }

    #[test]
    fn apps_that_still_wait_are_turned_away() {
        let root = tempfile::tempdir().unwrap();
        let display = Display::claim(root.path()).unwrap();
        let mut app = UnixStream::connect(&display.socket).unwrap();
        display.turn_away().unwrap();
        assert_eq!(app.read(&mut [0]).unwrap(), 0);
        assert!(!fcntl_getfl(&display.listener)
            .unwrap()
            .contains(OFlags::NONBLOCK));
        assert!(UnixStream::connect(&display.socket).is_ok());
    }
}
