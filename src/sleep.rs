//! Locks the screen before the tablet sleeps, and when its cover closes.
//!
//! systemd-logind and elogind announce that the tablet is about to sleep, and wait a
//! few seconds for programs that asked for it. tapwm hides everything by itself in that
//! time, so what shows on waking does not depend on how fast a lock program is, or on
//! whether it works at all.

use std::os::fd::OwnedFd;

use smithay::reexports::calloop::channel::{self, Event, Sender};
use tracing::{debug, info, warn};
use zbus::{
    blocking::{Connection, Proxy},
    zvariant,
};

use crate::state::App;

#[derive(Debug, Default)]
pub struct Sleep {
    /// The tablet does not sleep as long as this is open.
    delay: Option<OwnedFd>,
    /// The tablet is waiting for the screen to be hidden.
    waiting: bool,
}

#[derive(Debug)]
enum Message {
    MayDelay(OwnedFd),
    Sleeping,
    Woke,
}

/// Start listening. Only for tapwm on a real screen.
pub fn watch(app: &App) {
    let (sender, messages) = channel::channel();
    let source = app
        .loop_handle
        .insert_source(messages, |event, _, app| match event {
            Event::Msg(Message::MayDelay(delay)) => app.sleep.delay = Some(delay),
            Event::Msg(Message::Sleeping) => {
                info!("the tablet is about to sleep");
                app.sleep.waiting = true;
                app.lock_before_sleep();
            }
            Event::Msg(Message::Woke) => app.woke_up(),
            Event::Closed => {}
        });
    if let Err(err) = source {
        warn!(%err, "cannot lock the screen before sleep");
        return;
    }
    // This waits for messages all the time, so it gets a thread.
    std::thread::spawn(move || {
        if let Err(err) = listen(&sender) {
            // Normal with only seatd.
            info!("neither systemd-logind nor elogind announces sleep: {err}");
        }
    });
}

fn listen(sender: &Sender<Message>) -> zbus::Result<()> {
    let bus = Connection::system()?;
    let logind = Proxy::new(
        &bus,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    let announcements = logind.receive_signal("PrepareForSleep")?;
    let ask_for_delay = || -> zbus::Result<()> {
        let reason = ("sleep", "tapwm", "Locking the screen", "delay");
        let delay: zvariant::OwnedFd = logind.call("Inhibit", &reason)?;
        // Fails only while tapwm ends.
        let _ = sender.send(Message::MayDelay(delay.into()));
        Ok(())
    };
    ask_for_delay()?;
    for announcement in announcements {
        if announcement.body().deserialize::<bool>()? {
            let _ = sender.send(Message::Sleeping);
        } else {
            let _ = sender.send(Message::Woke);
            // Each one is good for one time.
            ask_for_delay()?;
        }
    }
    Ok(())
}

impl App {
    fn lock_before_sleep(&mut self) {
        if self.config.lock_on_sleep {
            self.lock_now();
        }
    }

    pub fn lid_moved(&mut self, closed: bool) {
        self.report(if closed { "Lid closed" } else { "Lid opened" });
        if closed {
            self.lock_before_sleep();
        }
        // logind may take a while to put the tablet to sleep, or be set up not to.
        self.switch_screen(!closed);
    }

    /// Run after every batch of events. Lets the tablet sleep once nothing shows.
    pub fn update_sleep(&mut self) {
        if self.sleep.waiting && (!self.lock.is_locked() || self.is_hidden()) {
            self.sleep.waiting = false;
            self.sleep.delay = None;
            debug!("ready to sleep");
        }
    }

    fn woke_up(&mut self) {
        self.sleep.waiting = false;
        self.notify_activity();
        self.needs_redraw = true;
        self.report("Woke up");
    }
}
