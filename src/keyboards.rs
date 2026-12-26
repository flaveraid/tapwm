//! Notices when the physical keyboard comes and goes, and runs the on-screen
//! keyboard in its place.
//!
//! The on-screen keyboard is a separate program. tapwm starts it to show it and
//! stops it to hide it, which works the same way for all of them.

use std::{
    collections::HashMap,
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
    rustix::process::{getpgid, kill_process_group, Pid, Signal},
    wayland_server::Client,
};
use tracing::{debug, warn};

use crate::{config::ShowKeys, session, state::App, watcher};

/// Wait this long after a change. A keyboard that is being clipped on can
/// connect several times, and appears as several devices.
const SETTLE_TIME: Duration = Duration::from_millis(500);

/// Windows get this long to grow behind the on-screen keyboard before it goes, so
/// that there is no hole where it was.
const HIDE_DELAY: Duration = Duration::from_millis(150);

#[derive(Debug, Default)]
pub struct Keyboards {
    /// Connected devices that have letter keys, and whether they count.
    devices: HashMap<String, bool>,
    /// Those that connected again after waking. A cover does not say then that it is
    /// folded back, so they do not count until something shows that they are in use.
    unsure: Vec<String>,
    /// The tablet woke up with a keyboard attached, and nothing shows yet whether that is
    /// still so. The first key or touch on the screen tells.
    doubtful: bool,
    /// One was detached since the last check.
    detached: bool,
    /// The keyboard is folded behind the tablet, which turns its keys off.
    folded: bool,
    /// What was last acted on. `None` until the first check.
    attached: Option<bool>,
    timer: Option<RegistrationToken>,
    on_screen: Option<Child>,
    /// It came up because of a text field, and hides along with that.
    for_text: bool,
    /// The on-screen keyboard is on its way out and no longer reserves space.
    hiding: bool,
    hide_timer: Option<RegistrationToken>,
}

impl Keyboards {
    pub fn is_attached(&self) -> bool {
        self.attached == Some(true)
    }

    /// It was detached or folded back.
    pub fn is_away(&self) -> bool {
        self.attached == Some(false)
    }

    pub fn is_hiding(&self) -> bool {
        self.hiding
    }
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
        let sure = !self.sleep.is_reconnecting();
        if !sure {
            self.keyboards.unsure.push(id.clone());
            self.doubt_keyboard();
        }
        self.keyboards.devices.insert(id, sure);
        self.check_keyboards_soon();
    }

    /// The keyboard cover is not folded back, because its touchpad is off then.
    pub fn cover_in_use(&mut self) {
        if self.keyboards.unsure.is_empty() && !self.keyboards.doubtful {
            return;
        }
        self.keyboards.doubtful = false;
        self.keyboards.folded = false;
        for id in std::mem::take(&mut self.keyboards.unsure) {
            self.keyboards.devices.insert(id, true);
        }
        self.check_keyboards_soon();
    }

    pub fn keyboard_removed(&mut self, id: &str) {
        self.keyboards.unsure.retain(|unsure| unsure != id);
        if self.keyboards.devices.remove(id).is_some() {
            self.keyboard_detached();
        }
    }

    /// A keyboard went away. Others may still be listed, but many tablets have
    /// devices that look like a keyboard and are not, so none of them count
    /// until someone types on them.
    pub fn keyboard_detached(&mut self) {
        for counts in self.keyboards.devices.values_mut() {
            *counts = false;
        }
        self.keyboards.detached = true;
        if self.sleep.is_reconnecting() {
            self.doubt_keyboard();
        }
        self.check_keyboards_soon();
    }

    /// A letter was typed, so this keyboard is really there. It cannot be folded
    /// back either, because that turns the keys off.
    pub fn keyboard_used(&mut self, id: &str) {
        let known = self.keyboards.devices.get(id) == Some(&true);
        if !known || self.keyboards.folded || self.keyboards.doubtful {
            self.keyboards.doubtful = false;
            self.keyboards.devices.insert(id.to_string(), true);
            self.keyboards.folded = false;
            self.check_keyboards_soon();
        }
    }

    /// The tablet mode switch in the keyboard cover changed.
    pub fn keyboard_folded(&mut self, folded: bool) {
        self.report(if folded {
            "Keyboard folded back"
        } else {
            "Keyboard not folded"
        });
        self.keyboards.folded = folded;
        if folded {
            self.keyboards.doubtful = false;
        } else {
            self.cover_in_use();
        }
        self.check_keyboards_soon();
    }

    /// The tablet mode switch left, along with the keyboard cover it is in.
    pub fn cover_removed(&mut self) {
        self.keyboards.folded = false;
        self.keyboard_detached();
    }

    /// The tablet woke up. The keyboard may have been folded back or taken off meanwhile.
    pub fn check_keyboards_after_sleep(&mut self) {
        self.doubt_keyboard();
        self.check_keyboards_soon();
    }

    fn doubt_keyboard(&mut self) {
        self.keyboards.doubtful = self.keyboards.is_attached();
    }

    /// Whoever touches the screen first after waking probably has no keyboard in use.
    pub fn settle_keyboard_doubt(&mut self) {
        if std::mem::take(&mut self.keyboards.doubtful) {
            self.check_keyboards();
        }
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
        if self.sleep.is_asleep() {
            // A closed cover is no reason to show the on-screen keyboard.
            return;
        }
        let present = self.keyboards.devices.values().any(|counts| *counts);
        let attached = present && !self.keyboards.folded;
        if !attached && self.keyboards.doubtful {
            return;
        }
        let detached = std::mem::take(&mut self.keyboards.detached) && !attached;
        let before = self.keyboards.attached.replace(attached);
        // Taking the keyboard off after folding it back is news as well.
        if before == Some(attached) && !detached {
            return;
        }
        self.report(if attached {
            "Keyboard attached"
        } else {
            "Keyboard detached"
        });
        if attached {
            self.keys_on_lock_screen(false);
            self.hide_on_screen_keyboard();
            self.spawn_unless_empty(&self.config.keyboard_attached);
        } else {
            self.turn_off_caps_lock();
            self.show_keys_as_set();
            self.spawn_unless_empty(&self.config.keyboard_detached);
        }
        self.follow_tablet();
    }

    /// Without a physical keyboard, show the on-screen one if the settings say so.
    pub fn show_keys_as_set(&mut self) {
        if !self.keyboards.is_away() {
            return;
        }
        let auto = self.config.on_screen_keyboard_auto;
        let has_field = self.text_fields.is_active();
        let shown = match auto {
            ShowKeys::Auto => true,
            ShowKeys::Focus => has_field,
            // Nobody tapped just now, but it may be up already.
            ShowKeys::Tap => has_field && self.is_on_screen_keyboard_wanted(),
            ShowKeys::Never => false,
        };
        if self.keys_on_lock_screen(shown) {
            if auto == ShowKeys::Auto {
                self.show_keys_by_request();
            } else {
                self.show_keys_for_text();
            }
        } else if !self.lock.is_locked() {
            self.hide_keys_for_text();
        }
    }

    /// The setting for that is a new one.
    pub fn show_keys_as_newly_set(&mut self, before: ShowKeys) {
        if before == ShowKeys::Auto {
            // It was up because of the setting, so it may go along with that.
            self.keyboards.for_text = true;
        }
        self.show_keys_as_set();
    }

    fn spawn_unless_empty(&self, command: &str) {
        if !command.is_empty() {
            self.spawn(command);
        }
    }

    pub fn toggle_on_screen_keyboard(&mut self) {
        if self.is_on_screen_keyboard_wanted() {
            self.hide_on_screen_keyboard();
        } else {
            self.show_keys_by_request();
        }
    }

    /// Show it until it is hidden in the same way, also without a text field.
    pub fn show_keys_by_request(&mut self) {
        self.keyboards.for_text = false;
        self.show_on_screen_keyboard();
    }

    /// Show it for as long as there is a text field.
    pub fn show_keys_for_text(&mut self) {
        if !self.is_on_screen_keyboard_wanted() {
            self.keyboards.for_text = true;
            self.show_on_screen_keyboard();
        }
    }

    /// The text field it was for is gone.
    pub fn hide_keys_for_text(&mut self) {
        if self.keyboards.for_text {
            self.hide_on_screen_keyboard();
        }
    }

    /// Whether it shows and is not on its way out.
    pub fn is_on_screen_keyboard_wanted(&mut self) -> bool {
        self.on_screen_keyboard_running() && !self.keyboards.hiding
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

    /// Whether this is the on-screen keyboard that tapwm started. Only that one
    /// works while the screen is locked.
    pub fn is_own_on_screen_keyboard(&self, client: &Client) -> bool {
        let Some(child) = &self.keyboards.on_screen else {
            return false;
        };
        let process = client.get_credentials(&self.display).ok();
        let process = process.and_then(|credentials| Pid::from_raw(credentials.pid));
        // The shell that started it is in the same process group.
        process.is_some_and(|pid| getpgid(Some(pid)) == Ok(Pid::from_child(child)))
    }

    pub fn show_on_screen_keyboard(&mut self) {
        self.keyboards.hiding = false;
        if let Some(timer) = self.keyboards.hide_timer.take() {
            // It was about to go, so just keep it.
            self.loop_handle.remove(timer);
        }
        let command = self.config.on_screen_keyboard.clone();
        if command.is_empty() || self.on_screen_keyboard_running() {
            return;
        }
        // A group of its own, so that stopping it also reaches programs that
        // the shell started.
        match self.shell(&command).process_group(0).spawn() {
            Ok(child) => {
                self.keyboards.on_screen = Some(child);
                self.report("On-screen keyboard started");
                self.check_on_screen_keyboard_soon();
            }
            Err(err) => warn!(command, %err, "could not start the on-screen keyboard"),
        }
    }

    /// Say so if it could not start, for example because it is not installed.
    fn check_on_screen_keyboard_soon(&self) {
        let timer = Timer::from_duration(Duration::from_secs(1));
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            let status = app.keyboards.on_screen.as_mut().map(Child::try_wait);
            if let Some(Ok(Some(status))) = status {
                if !status.success() {
                    let command = &app.config.on_screen_keyboard;
                    app.report(&format!("On-screen keyboard failed: {command} ({status})"));
                }
            }
            TimeoutAction::Drop
        });
        if let Err(err) = timer {
            debug!(%err, "could not check on the on-screen keyboard");
        }
    }

    pub fn hide_on_screen_keyboard(&mut self) {
        if self.keyboards.hiding || !self.on_screen_keyboard_running() {
            return;
        }
        self.keyboards.hiding = true;
        let timer = Timer::from_duration(HIDE_DELAY);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.keyboards.hide_timer = None;
            app.stop_on_screen_keyboard();
            TimeoutAction::Drop
        });
        self.keyboards.hide_timer = timer.ok();
    }

    fn stop_on_screen_keyboard(&mut self) {
        let Some(mut child) = self.keyboards.on_screen.take() else {
            return;
        };
        if let Err(err) = kill_process_group(Pid::from_child(&child), Signal::TERM) {
            debug!(%err, "could not stop the on-screen keyboard");
        }
        self.report("On-screen keyboard stopped");
        std::thread::spawn(move || child.wait());
    }

    /// Whether a program can be found.
    pub fn is_installed(&self, program: &str) -> bool {
        // This also works for a program given with its whole path.
        std::env::split_paths(&search_path()).any(|dir| dir.join(program).is_file())
    }

    /// A shell command set up to run as a client of this compositor.
    pub fn shell(&self, command: &str) -> Command {
        let mut shell = Command::new("/bin/sh");
        shell
            .args(["-c", command])
            .env("PATH", search_path())
            .env("WAYLAND_DISPLAY", &self.socket_name)
            .env("XDG_SESSION_TYPE", "wayland")
            .env("XDG_CURRENT_DESKTOP", session::DESKTOP)
            .env_remove("DISPLAY")
            .envs(self.x11.display().map(|display| ("DISPLAY", display)));
        watcher::hide_from(&mut shell);
        shell
    }
}
