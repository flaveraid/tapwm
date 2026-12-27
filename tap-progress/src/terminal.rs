//! A terminal between the real one and what runs in it, to see what programs write.

use std::{
    env,
    error::Error,
    ffi::{OsStr, OsString},
    fs::File,
    io::{ErrorKind, IsTerminal, Read, Write},
    os::{
        fd::AsFd,
        unix::process::{CommandExt, ExitStatusExt},
    },
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
};

use nix::{
    sys::{
        signal::{kill, SigSet, Signal},
        signalfd::{SfdFlags, SignalFd},
    },
    unistd::Pid,
};
use rustix::{
    event::{poll, PollFd, PollFlags},
    fs::{fcntl_getfl, fcntl_setfl, OFlags},
    io::Errno,
    process::{ioctl_tiocsctty, setsid},
    pty::{grantpt, ioctl_tiocgptpeer, openpt, unlockpt, OpenptFlags},
    stdio::{stdin, stdout},
    termios::{
        tcgetattr, tcgetpgrp, tcgetwinsize, tcsetattr, tcsetwinsize, OptionalActions, Termios,
    },
};

use crate::{
    report::Reporter,
    scan::{Progress, Scanner},
};

/// Has this program start another one in the terminal that is its standard input.
pub const INSIDE: &str = "--in-this-terminal";
/// iTerm began to describe terminals with this. A "P" is for progress.
const FEATURES: &str = "TERM_FEATURES";
/// This much may wait for a program that does not read what is typed or pasted.
const MOST_WAITING: usize = 64 * 1024;

/// Puts the real terminal back as it was.
struct Raw(Termios);

impl Raw {
    fn start() -> rustix::io::Result<Self> {
        let before = tcgetattr(stdin())?;
        let mut raw = before.clone();
        raw.make_raw();
        tcsetattr(stdin(), OptionalActions::Now, &raw)?;
        Ok(Self(before))
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        let _ = tcsetattr(stdin(), OptionalActions::Now, &self.0);
    }
}

pub fn is_there() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

fn signals(all: &[Signal], flags: SfdFlags) -> nix::Result<SignalFd> {
    let set: SigSet = all.iter().copied().collect();
    set.thread_block()?;
    SignalFd::with_flags(&set, SfdFlags::SFD_CLOEXEC | flags)
}

/// The number that a shell has for how a program ended.
fn code(status: ExitStatus) -> u8 {
    let signal = || status.signal().map_or(1, |signal| 128 + signal);
    status.code().unwrap_or_else(signal) as u8
}

/// Run a program without a look at what it writes, because there is no terminal.
pub fn run_as_is(command: &[OsString]) -> Result<u8, Box<dyn Error>> {
    // The program gets the first two from the terminal as well.
    let signals = signals(
        &[
            Signal::SIGINT,
            Signal::SIGQUIT,
            Signal::SIGTERM,
            Signal::SIGCHLD,
        ],
        SfdFlags::empty(),
    )?;
    let mut child = match Command::new(&command[0]).args(&command[1..]).spawn() {
        Ok(child) => child,
        Err(err) => return Ok(not_started(&command[0], &err)),
    };
    let mut reporter = Reporter::start();
    reporter.tell(Some(Progress::Busy));
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(code(status));
        }
        let signal = signals.read_signal()?.map(|info| info.ssi_signo as i32);
        if signal == Some(Signal::SIGTERM as i32) {
            let _ = kill(Pid::from_raw(child.id() as i32), Signal::SIGTERM);
        }
    }
}

/// Say why, and return the number that a shell has for that.
pub fn not_started(program: &OsStr, err: &std::io::Error) -> u8 {
    eprintln!("tap-progress: cannot start {}: {err}", program.display());
    if err.kind() == ErrorKind::NotFound {
        127
    } else {
        126
    }
}

/// The other end: take the terminal, and become the program. Only returns if that fails.
pub fn become_program(command: &[OsString], is_login: bool) -> u8 {
    let _ = setsid();
    if let Err(err) = ioctl_tiocsctty(stdin()) {
        eprintln!("tap-progress: programs cannot be stopped with Ctrl+C: {err}");
    }
    let Some((program, args)) = command.split_first() else {
        return 2;
    };
    let mut new = Command::new(program);
    new.args(args);
    if is_login {
        let mut name = OsString::from("-");
        name.push(Path::new(program).file_name().unwrap_or(program));
        new.arg0(name);
    }
    let mut features = env::var_os(FEATURES).unwrap_or_default();
    features.push("P");
    new.env(FEATURES, features);
    not_started(program, &new.exec())
}

/// Something in a terminal of its own.
pub struct Inside {
    master: File,
    signals: SignalFd,
    child: Child,
    before: Raw,
}

impl Inside {
    /// If this fails, nothing has been started, and the terminal is as it was.
    pub fn start(command: &[OsString], is_login: bool) -> Result<Self, Box<dyn Error>> {
        let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
        let master = openpt(flags)?;
        grantpt(&master)?;
        unlockpt(&master)?;
        let inside = ioctl_tiocgptpeer(&master, flags)?;
        tcsetattr(&inside, OptionalActions::Now, &tcgetattr(stdin())?)?;
        tcsetwinsize(&inside, tcgetwinsize(stdin())?)?;
        fcntl_setfl(&master, fcntl_getfl(&master)? | OFlags::NONBLOCK)?;
        let wanted = [
            Signal::SIGWINCH,
            Signal::SIGCHLD,
            Signal::SIGTERM,
            Signal::SIGHUP,
        ];
        let signals = signals(&wanted, SfdFlags::SFD_NONBLOCK)?;
        let before = Raw::start()?;
        let mut child = Command::new("/proc/self/exe");
        child
            .arg0(if is_login {
                "-tap-progress"
            } else {
                "tap-progress"
            })
            .arg(INSIDE)
            .args(command)
            .stdin(Stdio::from(inside.try_clone()?))
            .stdout(Stdio::from(inside.try_clone()?));
        // Someone may want errors in a file.
        if std::io::stderr().is_terminal() {
            child.stderr(Stdio::from(inside));
        }
        let child = child.spawn()?;
        Ok(Self {
            master: File::from(master),
            signals,
            child,
            before,
        })
    }

    /// Pass everything on until the program ends. `idle` is for when it does not say how far it
    /// is.
    pub fn run(mut self, idle: Option<Progress>) -> Result<u8, Box<dyn Error>> {
        let mut reporter = Reporter::start();
        reporter.tell(idle);
        let mut watch = Watch {
            scanner: Scanner::default(),
            reporter,
            idle,
            from: None,
        };
        let mut typed = Vec::new();
        let mut is_open = true;
        let status = loop {
            let [from_user, from_program, signal] = self.wait(&typed, is_open)?;
            let _pass = tap_profile::pass();
            if signal {
                while let Some(info) = self.signals.read_signal()? {
                    match Signal::try_from(info.ssi_signo as i32) {
                        Ok(Signal::SIGWINCH) => {
                            // This tells the program as well.
                            let _ = tcgetwinsize(stdin())
                                .and_then(|size| tcsetwinsize(&self.master, size));
                        }
                        Ok(end @ (Signal::SIGTERM | Signal::SIGHUP)) => {
                            // The program hears that its terminal is gone.
                            return Ok(128 + end as u8);
                        }
                        _ => {}
                    }
                }
                if let Some(status) = self.child.try_wait()? {
                    break status;
                }
            }
            if from_user {
                let mut bytes = [0; 4096];
                match rustix::io::read(stdin(), &mut bytes) {
                    // The real terminal is gone.
                    Ok(0) | Err(Errno::IO) => return Ok(129),
                    Ok(length) => typed.extend_from_slice(&bytes[..length]),
                    Err(Errno::INTR | Errno::AGAIN) => {}
                    Err(err) => return Err(err.into()),
                }
            }
            if !typed.is_empty() {
                match self.master.write(&typed) {
                    Ok(length) => drop(typed.drain(..length)),
                    Err(err) if err.kind() == ErrorKind::WouldBlock => {}
                    // Nobody reads it any more.
                    Err(_) => typed.clear(),
                }
            }
            if from_program {
                is_open = self.pass_on(&mut watch)?.is_some();
            }
        };
        // There can be something left, but others may still write, so do not wait for an end.
        while self.pass_on(&mut watch)?.is_some_and(|length| length > 0) {}
        drop(self.before);
        Ok(code(status))
    }

    /// Wait for the user, the program or a signal.
    fn wait(&self, typed: &[u8], is_open: bool) -> rustix::io::Result<[bool; 3]> {
        let flag = |is_wanted, flag| if is_wanted { flag } else { PollFlags::empty() };
        let (stdin, signals) = (stdin(), self.signals.as_fd());
        let mut all = vec![
            PollFd::from_borrowed_fd(signals, PollFlags::IN),
            PollFd::from_borrowed_fd(stdin, flag(typed.len() < MOST_WAITING, PollFlags::IN)),
        ];
        // It would always be ready once it is closed.
        if is_open {
            let writes = flag(!typed.is_empty(), PollFlags::OUT);
            all.push(PollFd::new(&self.master, PollFlags::IN | writes));
        }
        match poll(&mut all, None) {
            Ok(_) | Err(Errno::INTR) => {}
            Err(err) => return Err(err),
        }
        let is_ready = |index: usize| {
            let news = all.get(index).map(PollFd::revents);
            news.is_some_and(|news| !(news - PollFlags::OUT).is_empty())
        };
        Ok([is_ready(1), is_ready(2), is_ready(0)])
    }

    /// Pass on what the program wrote. Returns how much that was, or `None` at the end.
    fn pass_on(&mut self, watch: &mut Watch) -> Result<Option<usize>, Box<dyn Error>> {
        let mut bytes = [0; 16 * 1024];
        let length = match self.master.read(&mut bytes) {
            Ok(0) => return Ok(None),
            Ok(length) => length,
            Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                return Ok(Some(0));
            }
            // This is how a terminal ends that nobody has open.
            Err(_) => return Ok(None),
        };
        let mut left = &bytes[..length];
        while !left.is_empty() {
            match rustix::io::write(stdout(), left) {
                Ok(written) => left = &left[written..],
                Err(Errno::INTR) => {}
                // Someone else made it one that does not wait.
                Err(Errno::AGAIN) => {
                    poll(&mut [PollFd::new(&stdout(), PollFlags::OUT)], None)?;
                }
                Err(err) => return Err(err.into()),
            }
        }
        let _span = tap_profile::span("look for progress");
        watch.look(&bytes[..length], self.master.as_fd());
        Ok(Some(length))
    }
}

/// Keeps up with what programs report.
struct Watch {
    scanner: Scanner,
    reporter: Reporter,
    idle: Option<Progress>,
    /// The programs that had the terminal at the last report.
    from: Option<rustix::process::Pid>,
}

impl Watch {
    fn look(&mut self, bytes: &[u8], terminal: impl AsFd) {
        let report = self.scanner.read(bytes);
        // Most of the time, there is nothing to find out.
        if report.is_none() && self.reporter.last() == self.idle {
            return;
        }
        let now = tcgetpgrp(terminal).ok();
        if let Some(progress) = report {
            self.from = now;
            self.reporter.tell(progress.or(self.idle));
        } else if now != self.from {
            // They were stopped before they could say that it is over.
            self.scanner.clear();
            self.reporter.tell(self.idle);
        }
    }
}
