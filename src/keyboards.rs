//! Notices when the physical keyboard comes and goes, and runs the on-screen
//! keyboard in its place.
//!
//! The on-screen keyboard is a separate program. tapwm starts it to show it and
//! stops it to hide it, which works the same way for all of them.

use std::{
    collections::HashSet,
    ffi::OsString,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command},
    time::Duration,
};

use smithay::reexports::{
    calloop::{
        timer::{TimeoutAction, Timer},
        RegistrationToken,
    },
    rustix::process::{kill_process_group, Pid, Signal},
};
use tracing::{debug, info, warn};

use crate::state::App;

/// Wait this long after a change. A keyboard that is being clipped on can
/// connect several times, and appears as several devices.
const SETTLE_TIME: Duration = Duration::from_millis(500);

#[derive(Debug, Default)]
pub struct Keyboards {
    /// Connected devices that have letter keys.
    devices: HashSet<String>,
    /// The keyboard is folded behind the tablet, which turns its keys off.
    folded: bool,
    /// What was last acted on. `None` until the first check.
    attached: Option<bool>,
    timer: Option<RegistrationToken>,
    on_screen: Option<Child>,
}

/// Where to look for programs. This adds tapwm's own directory, so that it finds
/// tapboard without either of them being installed.
fn search_path() -> OsString {
    let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    let own = std::env::current_exe().ok();
    let own = own.as_deref().and_then(Path::parent).map(PathBuf::from);
    std::env::join_paths(std::env::split_paths(&path).chain(own)).unwrap_or(path)
}

impl App {
    /// A device with letter keys was connected. `id` tells it apart from others.
    pub fn keyboard_added(&mut self, id: String) {
        self.keyboards.devices.insert(id);
        self.check_keyboards_soon();
    }

    pub fn keyboard_removed(&mut self, id: &str) {
        if self.keyboards.devices.remove(id) {
            self.check_keyboards_soon();
        }
    }

    /// The tablet mode switch in the keyboard cover changed.
    pub fn keyboard_folded(&mut self, folded: bool) {
        self.keyboards.folded = folded;
        self.check_keyboards_soon();
    }

    pub fn check_keyboards_soon(&mut self) {
        if self.keyboards.attached.is_none() {
            // Still starting up. The backend checks once it knows all devices.
            return;
        }
        if let Some(timer) = self.keyboards.timer.take() {
            self.loop_handle.remove(timer);
        }
        let timer = Timer::from_duration(SETTLE_TIME);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.keyboards.timer = None;
            app.check_keyboards();
            TimeoutAction::Drop
        });
        self.keyboards.timer = timer.ok();
    }

    /// Act on the physical keyboard having been attached or detached.
    pub fn check_keyboards(&mut self) {
        if self.backend.as_ref().is_some_and(|b| b.is_paused()) {
            // Devices go away while another virtual terminal is showing.
            return;
        }
        let attached = !self.keyboards.devices.is_empty() && !self.keyboards.folded;
        if self.keyboards.attached.replace(attached) == Some(attached) {
            return;
        }
        info!(attached, "physical keyboard");
        if attached {
            self.hide_on_screen_keyboard();
            self.spawn_unless_empty(&self.config.keyboard_attached);
        } else {
            if self.config.on_screen_keyboard_auto {
                self.show_on_screen_keyboard();
            }
            self.spawn_unless_empty(&self.config.keyboard_detached);
        }
    }

    fn spawn_unless_empty(&self, command: &str) {
        if !command.is_empty() {
            self.spawn(command);
        }
    }

    pub fn toggle_on_screen_keyboard(&mut self) {
        if self.on_screen_keyboard_running() {
            self.hide_on_screen_keyboard();
        } else {
            self.show_on_screen_keyboard();
        }
    }

    fn on_screen_keyboard_running(&mut self) -> bool {
        let running = self
            .keyboards
            .on_screen
            .as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)));
        if !running {
            self.keyboards.on_screen = None;
        }
        running
    }

    fn show_on_screen_keyboard(&mut self) {
        let command = self.config.on_screen_keyboard.clone();
        if command.is_empty() || self.on_screen_keyboard_running() {
            return;
        }
        // A group of its own, so that stopping it also reaches programs that
        // the shell started.
        match self.shell(&command).process_group(0).spawn() {
            Ok(child) => self.keyboards.on_screen = Some(child),
            Err(err) => warn!(command, %err, "could not start the on-screen keyboard"),
        }
    }

    fn hide_on_screen_keyboard(&mut self) {
        if !self.on_screen_keyboard_running() {
            return;
        }
        let Some(mut child) = self.keyboards.on_screen.take() else {
            return;
        };
        if let Err(err) = kill_process_group(Pid::from_child(&child), Signal::TERM) {
            debug!(%err, "could not stop the on-screen keyboard");
        }
        std::thread::spawn(move || child.wait());
    }

    /// A shell command set up to run as a client of this compositor.
    pub fn shell(&self, command: &str) -> Command {
        let mut shell = Command::new("/bin/sh");
        shell
            .args(["-c", command])
            .env("PATH", search_path())
            .env("WAYLAND_DISPLAY", &self.socket_name)
            .env("XDG_SESSION_TYPE", "wayland")
            .env("XDG_CURRENT_DESKTOP", "tapwm")
            .env_remove("DISPLAY");
        shell
    }
}
