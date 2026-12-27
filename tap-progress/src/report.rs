//! Tells the bar, on a thread of its own, so that programs never wait for it.
//!
//! It is the signal that docks know from Unity. There may be nobody who listens, or no D-Bus at
//! all, which makes no difference to the programs.

use std::{collections::HashMap, sync::mpsc, time::Duration};

use zbus::{blocking::Connection, zvariant::Value};

use crate::scan::Progress;

const PATH: &str = "/com/canonical/unity/launcherentry/tapprogress";
const INTERFACE: &str = "com.canonical.Unity.LauncherEntry";
/// Reports are at least this far apart.
const PAUSE: Duration = Duration::from_millis(100);

/// Whoever listens forgets about it when this program ends.
pub struct Reporter {
    news: Option<mpsc::Sender<Option<Progress>>>,
    last: Option<Progress>,
}

impl Reporter {
    pub fn start() -> Self {
        let (news, received) = mpsc::channel();
        let thread = std::thread::Builder::new().name("reports".into());
        let thread = thread.spawn(move || run(&received));
        Self {
            news: thread.is_ok().then_some(news),
            last: None,
        }
    }

    pub fn last(&self) -> Option<Progress> {
        self.last
    }

    pub fn tell(&mut self, progress: Option<Progress>) {
        if self.last != progress {
            self.last = progress;
            if let Some(news) = &self.news {
                let _ = news.send(progress);
            }
        }
    }
}

fn run(news: &mpsc::Receiver<Option<Progress>>) {
    // Only there while something goes on. When it ends, all of its reports are void.
    let mut connection = None;
    while let Ok(next) = news.recv() {
        let progress = news.try_iter().last().unwrap_or(next);
        let Some(progress) = progress else {
            connection = None;
            continue;
        };
        if connection.is_none() {
            connection = Connection::session().ok();
        }
        if let Some(connection) = &connection {
            let _ = send(connection, progress);
        }
        std::thread::sleep(PAUSE);
    }
}

fn send(connection: &Connection, progress: Progress) -> zbus::Result<()> {
    let fraction = match progress {
        Progress::Busy => 0.0,
        Progress::Percent(percent) => f64::from(percent) / 100.0,
    };
    let properties = HashMap::from([
        ("progress", Value::from(fraction)),
        ("progress-visible", Value::from(true)),
        // Unity has nothing for this. Others than tap-shell show 0% instead.
        ("tapwm-busy", Value::from(progress == Progress::Busy)),
    ]);
    let body = ("application://tap-progress.desktop", properties);
    connection.emit_signal(None::<&str>, PATH, INTERFACE, "Update", &body)
}
