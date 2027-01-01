//! Locks the screen before the tablet sleeps, and when its cover closes.
//!
//! systemd-logind and elogind announce that the tablet is about to sleep, and wait a
//! few seconds for programs that asked for it. tapwm hides everything by itself in that
//! time, so what shows on waking does not depend on how fast a lock program is, or on
//! whether it works at all.

use std::{
    os::fd::OwnedFd,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use smithay::reexports::calloop::channel::{self, Event, Sender};
use tracing::{debug, info, warn};
use zbus::{
    blocking::{connection, proxy, Connection, Proxy},
    proxy::CacheProperties,
    zvariant,
};

use crate::{
    backend::tty,
    power_button::{Bus, Logind},
    state::App,
};

/// Keyboard covers and touchscreens can take this long to connect again after waking.
const RECONNECT_TIME: Duration = Duration::from_secs(10);

/// Backoff delays when re-acquiring the sleep delay inhibitor after wake fails.
const DELAY_BACKOFFS: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
];

#[derive(Debug, Default)]
pub struct Sleep {
    /// The tablet does not sleep as long as this is open.
    delay: Option<OwnedFd>,
    /// The tablet is waiting for the screen to be hidden.
    waiting: bool,
    /// The tablet is asleep, or its cover is closed.
    asleep: bool,
    woke: Option<Instant>,
}

impl Sleep {
    pub fn is_asleep(&self) -> bool {
        self.asleep
    }

    /// A device that connects now was probably there all along.
    pub fn is_reconnecting(&self) -> bool {
        self.asleep || self.woke.is_some_and(|at| at.elapsed() < RECONNECT_TIME)
    }

    fn set_asleep(&mut self, asleep: bool) {
        self.asleep = asleep;
        self.woke = (!asleep).then(Instant::now);
    }
}

#[derive(Debug)]
enum Message {
    Bus(Bus),
    Logind(Proxy<'static>),
    MayDelay(OwnedFd),
    PowerButton(Logind),
    Sleeping,
    Woke { lid_closed: bool },
}

/// Start listening, and take over the power button. Only for tapwm on a real screen. An address of
/// a D-Bus takes the place of the one of the system.
pub fn watch(app: &App, bus: Option<String>) {
    let (sender, messages) = channel::channel();
    let bus_target = match &bus {
        Some(address) => Bus::Address(address.clone()),
        None => Bus::System,
    };
    let _ = sender.send(Message::Bus(bus_target));
    let source = app
        .loop_handle
        .insert_source(messages, |event, _, app| match event {
            Event::Msg(Message::Bus(bus)) => app.power.set_bus(bus),
            Event::Msg(Message::Logind(manager)) => app.power.set_manager(manager),
            Event::Msg(Message::MayDelay(delay)) => app.sleep.delay = Some(delay),
            Event::Msg(Message::PowerButton(logind)) => app.power.set_logind(logind),
            Event::Msg(Message::Sleeping) => {
                info!("the tablet is about to sleep");
                app.sleep.waiting = true;
                app.sleep.set_asleep(true);
                app.power.set_asleep(true);
                app.lock_before_sleep();
            }
            Event::Msg(Message::Woke { lid_closed }) => app.woke_up(lid_closed),
            Event::Closed => {}
        });
    if let Err(err) = source {
        warn!(%err, "cannot lock the screen before sleep");
        return;
    }
    // This waits for messages all the time, so it gets a thread.
    std::thread::spawn(move || {
        if let Err(err) = listen(&sender, bus.as_deref()) {
            // Normal with only seatd.
            info!("neither systemd-logind nor elogind announces sleep: {err}");
        }
    });
}

fn inhibit_delay(logind: &Proxy<'static>, sender: &Sender<Message>) -> zbus::Result<bool> {
    let reason = ("sleep", "tapwm", "Locking the screen", "delay");
    let delay: zvariant::OwnedFd = logind.call("Inhibit", &reason)?;
    // Returns false only once tapwm is shutting down.
    Ok(sender.send(Message::MayDelay(delay.into())).is_ok())
}

struct ClearFlag(Arc<AtomicBool>);

impl Drop for ClearFlag {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn retry_delay(
    logind: Proxy<'static>,
    sender: Sender<Message>,
    delay_needed: Arc<AtomicBool>,
    retrying: Arc<AtomicBool>,
) {
    delay_needed.store(true, Ordering::Release);
    if retrying.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(move || {
        let _clear = ClearFlag(retrying);
        for wait in DELAY_BACKOFFS {
            std::thread::sleep(wait);
            if !delay_needed.load(Ordering::Acquire) {
                return;
            }
            match inhibit_delay(&logind, &sender) {
                Ok(_) => {
                    delay_needed.store(false, Ordering::Release);
                    return;
                }
                Err(err) => warn!(%err, ?wait, "retry for logind sleep delay inhibitor failed"),
            }
        }
    });
}

fn listen(sender: &Sender<Message>, bus: Option<&str>) -> zbus::Result<()> {
    let bus = match bus {
        Some(address) => connection::Builder::address(address)?.build()?,
        None => Connection::system()?,
    };
    let logind: Proxy<'static> = proxy::Builder::new(&bus)
        .destination("org.freedesktop.login1")?
        .path("/org/freedesktop/login1")?
        .interface("org.freedesktop.login1.Manager")?
        // It does not announce when the lid moves.
        .cache_properties(CacheProperties::No)
        .build()?;
    let _ = sender.send(Message::Logind(logind.clone()));
    let announcements = logind.receive_signal("PrepareForSleep")?;
    if let Err(err) = inhibit_delay(&logind, sender) {
        warn!(%err, "could not delay sleep");
        return Err(err);
    }
    match Logind::take_button(&logind) {
        // Fails only while tapwm ends.
        Ok(logind) => drop(sender.send(Message::PowerButton(logind))),
        Err(err) => warn!(%err, "logind does not leave the power button to tapwm"),
    }
    let delay_needed = Arc::new(AtomicBool::new(false));
    let retrying = Arc::new(AtomicBool::new(false));
    for announcement in announcements {
        let sleeping = match announcement.body().deserialize::<bool>() {
            Ok(sleeping) => sleeping,
            Err(err) => {
                warn!(%err, "could not read sleep announcement");
                continue;
            }
        };
        if sleeping {
            let _ = sender.send(Message::Sleeping);
        } else {
            let lid_closed = logind.get_property("LidClosed").unwrap_or(false);
            let _ = sender.send(Message::Woke { lid_closed });
            // Each inhibitor is good for one sleep cycle.
            match inhibit_delay(&logind, sender) {
                Ok(true) => delay_needed.store(false, Ordering::Release),
                Ok(false) => break,
                Err(err) => {
                    warn!(%err, "could not delay the next sleep; retrying");
                    retry_delay(
                        logind.clone(),
                        sender.clone(),
                        Arc::clone(&delay_needed),
                        Arc::clone(&retrying),
                    );
                }
            }
        }
    }
    Ok(())
}

impl App {
    fn lock_before_sleep(&mut self) {
        if self.settings.config.lock_on_sleep {
            self.lock_now();
        }
    }

    pub fn lid_moved(&mut self, closed: bool) {
        self.report(if closed { "Lid closed" } else { "Lid opened" });
        if closed && self.monitors.has_external_enabled() {
            // Stay awake and lit while an external monitor is enabled (clamshell mode).
            return;
        }
        self.sleep.set_asleep(closed);
        if closed {
            self.lock_before_sleep();
        }
        // logind may take a while to put the tablet to sleep, or be set up not to.
        self.switch_screen(!closed);
        if !closed {
            self.check_keyboards_after_sleep();
        }
    }

    /// Run after every batch of events. Lets the tablet sleep once nothing shows.
    pub fn update_sleep(&mut self) {
        if self.sleep.waiting && (!self.lock.is_locked() || self.is_hidden()) {
            self.sleep.waiting = false;
            self.sleep.delay = None;
            debug!("ready to sleep");
        }
    }

    fn woke_up(&mut self, lid_closed: bool) {
        self.sleep.waiting = false;
        self.sleep.set_asleep(lid_closed);
        self.power.set_asleep(false);
        if !lid_closed {
            // The lid may have been opened while nothing was there to notice it.
            self.switch_screen(true);
            self.check_keyboards_after_sleep();
        }
        // Monitors come and go meanwhile.
        tty::check_monitors(self);
        self.notify_activity();
        self.monitors.redraw_all();
        self.report("Woke up");
    }
}
