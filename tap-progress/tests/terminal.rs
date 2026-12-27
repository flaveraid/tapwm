//! Runs programs in a pretend terminal, on a D-Bus of its own, and has tap-shell listen.

use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use rustix::{
    pty::{grantpt, ioctl_tiocgptpeer, openpt, unlockpt, OpenptFlags},
    termios::{tcgetattr, tcsetwinsize, LocalModes, Winsize},
};
use tap_shell::{
    map::Window,
    progress::{Progress, Reports, Tasks},
};

const PROGRAM: &str = env!("CARGO_BIN_EXE_tap-progress");

fn until(what: &str, mut is_done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_done() {
        assert!(start.elapsed() < Duration::from_secs(10), "no {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// tap-progress in a terminal, which this process has a window for.
struct Rig {
    bus: Child,
    address: String,
    reports: Reports,
    tasks: Tasks,
    master: File,
    inside: File,
    output: Arc<Mutex<Vec<u8>>>,
}

impl Rig {
    fn new() -> Self {
        let mut bus = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("the tests need dbus-daemon");
        let mut address = String::new();
        let printed = bus.stdout.take().unwrap();
        BufReader::new(printed).read_line(&mut address).unwrap();
        let address = address.trim().to_string();
        let reports = Reports::start(Some(&address)).unwrap();

        let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
        let master = openpt(flags).unwrap();
        grantpt(&master).unwrap();
        unlockpt(&master).unwrap();
        let inside = File::from(ioctl_tiocgptpeer(&master, flags).unwrap());
        let size = Winsize {
            ws_row: 30,
            ws_col: 77,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        tcsetwinsize(&inside, size).unwrap();
        let master = File::from(master);
        let output = Arc::new(Mutex::new(Vec::new()));
        let (mut from, to) = (master.try_clone().unwrap(), output.clone());
        std::thread::spawn(move || {
            let mut bytes = [0; 4096];
            while let Ok(length) = from.read(&mut bytes) {
                to.lock().unwrap().extend_from_slice(&bytes[..length]);
            }
        });
        // It has to listen before anyone says something.
        std::thread::sleep(Duration::from_millis(300));
        Self {
            bus,
            address,
            reports,
            tasks: Tasks::default(),
            master,
            inside,
            output,
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(PROGRAM);
        command
            .args(args)
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("SHELL", "/bin/sh")
            .env_remove("TERM_FEATURES");
        command
    }

    fn start(&self, args: &[&str]) -> Child {
        let end = || Stdio::from(self.inside.try_clone().unwrap());
        let mut command = self.command(args);
        let command = command.stdin(end()).stdout(end()).stderr(end());
        command.spawn().unwrap()
    }

    fn type_in(&mut self, text: &str) {
        self.master.write_all(text.as_bytes()).unwrap();
    }

    fn output(&self) -> String {
        String::from_utf8_lossy(&self.output.lock().unwrap()).into_owned()
    }

    fn until_shown(&mut self, wanted: Option<Progress>) {
        let window = Window {
            id: 1,
            process: Some(std::process::id()),
            ..Window::default()
        };
        until(&format!("{wanted:?}"), || {
            for update in self.reports.updates() {
                self.tasks.take(update, &[(&window, true)]);
            }
            self.tasks.of(1) == wanted
        });
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.bus.kill();
        let _ = self.bus.wait();
    }
}

#[test]
fn a_command_is_busy_until_it_says_more() {
    let mut rig = Rig::new();
    let script = r#"
        test -t 0 && test -t 1 && test -t 2 && stty size && echo "features $TERM_FEATURES"
        read a; printf '\033]9;4;1;40\033\\'
        read b; printf '\033]9;4;0\007'
        read c; exit 3
    "#;
    let mut child = rig.start(&["sh", "-c", script]);
    rig.until_shown(Some(Progress::Busy));
    until("size", || rig.output().contains("30 77"));
    until("features", || rig.output().contains("features P"));
    rig.type_in("\r");
    rig.until_shown(Some(Progress::Percent(40)));
    rig.type_in("\r");
    rig.until_shown(Some(Progress::Busy));
    rig.type_in("\r");
    assert_eq!(child.wait().unwrap().code(), Some(3));
    rig.until_shown(None);
    // The terminal gets everything, and is as it was.
    assert!(rig.output().contains("\x1b]9;4;1;40\x1b\\"));
    let modes = tcgetattr(&rig.inside).unwrap().local_modes;
    assert!(modes.contains(LocalModes::ICANON | LocalModes::ECHO));
}

#[test]
fn a_shell_only_shows_what_programs_say() {
    let mut rig = Rig::new();
    let mut child = rig.start(&[]);
    rig.type_in("echo o''k; sh -c 'printf \"\\033]9;4;1;70\\007\"; exec sleep 100'\r");
    rig.until_shown(Some(Progress::Percent(70)));
    assert!(rig.output().contains("ok"));
    // It is stopped, and cannot say that it is over.
    rig.type_in("\x03");
    rig.until_shown(None);
    rig.type_in("exit 4\r");
    assert_eq!(child.wait().unwrap().code(), Some(4));
}

#[test]
fn a_lot_gets_through_whole() {
    let rig = Rig::new();
    // Pasted while the program does not read, and printed while the terminal is slow.
    let mut child = rig.start(&[
        "sh",
        "-c",
        "stty raw -echo; echo go; sleep 0.3; head -c 300000",
    ]);
    until("the program", || rig.output().contains("go"));
    let mut master = rig.master.try_clone().unwrap();
    std::thread::spawn(move || master.write_all(&vec![b'x'; 300_000]).unwrap());
    assert_eq!(child.wait().unwrap().code(), Some(0));
    let count = || rig.output().matches('x').count();
    until("all of it", || count() == 300_000);
}

#[test]
fn it_works_without_a_terminal_and_without_dbus() {
    let mut rig = Rig::new();
    let mut command = rig.command(&["sh", "-c", "cat; echo error >&2; exit 5"]);
    let command = command.stdin(Stdio::piped());
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    rig.until_shown(Some(Progress::Busy));
    child.stdin.take().unwrap().write_all(b"text").unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(5));
    assert_eq!(
        (output.stdout, output.stderr),
        (b"text".into(), b"error\n".into())
    );
    rig.until_shown(None);

    let mut command = rig.command(&["echo", "text"]);
    let nowhere = command.env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nowhere");
    assert_eq!(nowhere.output().unwrap().stdout, b"text\n");
    let missing = rig.command(&["/nowhere/program"]).output().unwrap();
    assert_eq!(missing.status.code(), Some(127));
}
