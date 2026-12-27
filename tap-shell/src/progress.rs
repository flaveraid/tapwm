//! How far apps are with something, such as a download or a build.
//!
//! Apps say so with a signal that comes from Unity, and that docks of other desktops know as
//! well. tap-progress sends it for what runs in a terminal. It does not say which window it is
//! about, so that is found out here.

use std::{collections::HashMap, error::Error, fs, os::fd::AsFd, os::fd::BorrowedFd, sync::Arc};

use async_channel::{Receiver, Sender};
use futures_util::{pin_mut, stream::SelectAll, StreamExt};
use zbus::{message::Message, zvariant::OwnedValue, Connection, MatchRule, MessageStream};

use crate::{
    bus::{self, is_gone, owner_changes, process_of, Inbox, Outbox, Which},
    map::Window,
    tray::Owner,
};

const INTERFACE: &str = "com.canonical.Unity.LauncherEntry";
/// How many programs can be between one and the terminal that it runs in.
const LONGEST_CHAIN: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// Nobody knows how far it is.
    Busy,
    /// Up to 100.
    Percent(u8),
}

/// What says how far it is: its connection, and what it calls the app.
type Key = (String, String);

/// Who that is.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Source {
    owner: Owner,
    /// The programs that started it, the nearest first.
    parents: Vec<u32>,
}

/// What is new about one of them. `None` is for when it is done.
pub struct Update {
    key: Key,
    source: Arc<Source>,
    progress: Option<Progress>,
}

/// It ends when this is dropped.
pub struct Reports {
    updates: Inbox<Update>,
    _alive: Sender<()>,
}

impl Reports {
    pub fn start(address: Option<&str>) -> Result<Self, Box<dyn Error>> {
        let (alive, end) = async_channel::bounded(1);
        let updates = bus::start(
            "reports of progress",
            Which::Session(address),
            move |connection, outbox| run(connection, outbox, end),
        )?;
        Ok(Self {
            updates,
            _alive: alive,
        })
    }

    pub fn updates(&self) -> Vec<Update> {
        self.updates.updates()
    }
}

/// Readable when there are updates.
impl AsFd for Reports {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.updates.as_fd()
    }
}

/// What an app has said so far. It only repeats what changes.
struct Entry {
    source: Arc<Source>,
    fraction: Option<f64>,
    is_visible: bool,
    is_busy: bool,
}

impl Entry {
    fn change(&mut self, properties: &HashMap<String, OwnedValue>) {
        if let Some(fraction) = properties.get("progress") {
            self.fraction = fraction.downcast_ref().ok();
        }
        let flag = |name: &str| properties.get(name)?.downcast_ref().ok();
        self.is_visible = flag("progress-visible").unwrap_or(self.is_visible);
        // Only tap-progress says this, as Unity has nothing for it.
        self.is_busy = flag("tapwm-busy").unwrap_or(self.is_busy);
    }

    fn progress(&self) -> Option<Progress> {
        let known = self
            .fraction
            .filter(|part| !self.is_busy && part.is_finite());
        let percent = |part: f64| Progress::Percent((part.clamp(0.0, 1.0) * 100.0).round() as u8);
        self.is_visible
            .then(|| known.map_or(Progress::Busy, percent))
    }
}

async fn run(
    connection: Connection,
    outbox: Outbox<Update>,
    end: Receiver<()>,
) -> zbus::Result<()> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(INTERFACE)?
        .member("Update")?;
    let reports = MessageStream::for_match_rule(rule.build(), &connection, None).await?;
    let mut reports = reports.fuse();
    let mut entries: HashMap<Key, Entry> = HashMap::new();
    let mut leaving = SelectAll::new();
    let end = end.fuse();
    pin_mut!(end);
    loop {
        futures_util::select! {
            // The bar has ended, or does not want to know any more.
            _ = end.next() => return Ok(()),
            change = leaving.select_next_some() => {
                let (sender, change): (String, zbus::Result<Message>) = change;
                if !is_gone(&change) {
                    continue;
                }
                entries.retain(|key, entry| {
                    let is_its = key.0 == sender;
                    if is_its && entry.progress().is_some() {
                        let (key, source) = (key.clone(), entry.source.clone());
                        outbox.send(Update { key, source, progress: None });
                    }
                    !is_its
                });
            }
            report = reports.next() => {
                let Some(report) = report else { return Ok(()) };
                let Some((key, properties)) = read(report) else { continue };
                if !entries.contains_key(&key) {
                    if !entries.keys().any(|known| known.0 == key.0) {
                        let sender = key.0.clone();
                        let changes = owner_changes(&connection, &sender).await?;
                        leaving.push(changes.map(move |change| (sender.clone(), change)));
                    }
                    // Without a process it has gone already.
                    let Some(process) = process_of(&connection, &key.0).await else { continue };
                    let entry = Entry {
                        source: Arc::new(Source::of(process, &key.1)),
                        fraction: None,
                        is_visible: false,
                        is_busy: false,
                    };
                    entries.insert(key.clone(), entry);
                }
                let Some(entry) = entries.get_mut(&key) else { continue };
                let before = entry.progress();
                entry.change(&properties);
                let (source, progress) = (entry.source.clone(), entry.progress());
                if progress != before {
                    outbox.send(Update { key, source, progress });
                }
            }
        }
    }
}

fn read(report: zbus::Result<Message>) -> Option<(Key, HashMap<String, OwnedValue>)> {
    let report = report.ok()?;
    let sender = report.header().sender()?.to_string();
    let (app, properties) = report.body().deserialize().ok()?;
    Some(((sender, app), properties))
}

impl Source {
    /// `app` is an address such as `application://firefox.desktop`.
    fn of(process: u32, app: &str) -> Self {
        let id = app.strip_prefix("application://").unwrap_or(app);
        let id = id.strip_suffix(".desktop").unwrap_or(id);
        let parents = std::iter::successors(parent(process), |process| parent(*process));
        Self {
            owner: Owner {
                id: id.into(),
                ..Owner::of(process)
            },
            parents: parents.take(LONGEST_CHAIN).collect(),
        }
    }

    /// The window that it is about. The signal does not tell one window of an app from another,
    /// but most things start in the one that is in use.
    fn window(&self, windows: &[(&Window, bool)]) -> Option<u32> {
        let choose = |is_its: &dyn Fn(&Window) -> bool| {
            let its = || windows.iter().filter(|(window, _)| is_its(window));
            let (window, _) = its().find(|(_, in_use)| *in_use).or_else(|| its().next())?;
            Some(window.id)
        };
        choose(&|window| self.owner.has_window(&window.app_id, window.process)).or_else(|| {
            let mut parents = self.parents.iter();
            parents.find_map(|parent| choose(&|window| window.process == Some(*parent)))
        })
    }
}

fn parent(process: u32) -> Option<u32> {
    let about = fs::read_to_string(format!("/proc/{process}/status")).ok()?;
    let parent = about.lines().find_map(|line| line.strip_prefix("PPid:"))?;
    parent.trim().parse().ok().filter(|parent| *parent != 0)
}

struct Task {
    key: Key,
    source: Arc<Source>,
    progress: Progress,
    window: Option<u32>,
}

/// Everything that goes on, and in which windows.
#[derive(Default)]
pub struct Tasks {
    /// What changed last is at the end.
    all: Vec<Task>,
    /// Windows where something ended that nobody has been at since.
    ended: Vec<u32>,
}

impl Tasks {
    /// Each window comes with whether it is in use.
    pub fn take(&mut self, update: Update, windows: &[(&Window, bool)]) {
        let old = self.all.iter().position(|task| task.key == update.key);
        let old = old.map(|index| self.all.remove(index));
        let window = old.and_then(|task| task.window);
        match update.progress {
            Some(progress) => self.all.push(Task {
                key: update.key,
                source: update.source,
                progress,
                window,
            }),
            None => self.ended.extend(window),
        }
        self.settle(windows);
    }

    /// Find windows for what has none, and see which ones someone is at.
    pub fn settle(&mut self, windows: &[(&Window, bool)]) {
        for task in &mut self.all {
            let is_there = |id: &u32| windows.iter().any(|(window, _)| window.id == *id);
            task.window = task.window.filter(is_there);
            task.window = task.window.or_else(|| task.source.window(windows));
        }
        let is_unseen = |id: &u32| windows.iter().any(|(w, in_use)| w.id == *id && !in_use);
        self.ended.retain(is_unseen);
    }

    /// What to show on a window. A percentage says more than that something goes on.
    pub fn of(&self, window: u32) -> Option<Progress> {
        let its = self.all.iter().filter(|task| task.window == Some(window));
        let all = its.map(|task| task.progress);
        all.reduce(|before, last| match last {
            Progress::Busy => before,
            Progress::Percent(_) => last,
        })
    }

    pub fn has_ended(&self, window: u32) -> bool {
        self.ended.contains(&window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u32, app_id: &str, process: u32) -> Window {
        Window {
            id,
            app_id: app_id.into(),
            process: Some(process),
            ..Window::default()
        }
    }

    fn update(name: &str, source: &Source, progress: Option<Progress>) -> Update {
        Update {
            key: (name.into(), String::new()),
            source: Arc::new(source.clone()),
            progress,
        }
    }

    fn in_terminal(parents: &[u32]) -> Source {
        Source {
            parents: parents.to_vec(),
            ..Source::default()
        }
    }

    const HALF: Option<Progress> = Some(Progress::Percent(50));

    #[test]
    fn it_stays_in_the_window_where_it_began() {
        // All windows of a terminal can be from one process.
        let (a, b) = (window(1, "foot", 7), window(2, "foot", 7));
        let shell = in_terminal(&[9, 8, 7, 1]);
        let mut tasks = Tasks::default();
        tasks.take(update("x", &shell, HALF), &[(&a, false), (&b, true)]);
        tasks.settle(&[(&a, true), (&b, false)]);
        assert_eq!((tasks.of(1), tasks.of(2)), (None, HALF));
        // It ends while the other one is in use.
        tasks.take(update("x", &shell, None), &[(&a, true), (&b, false)]);
        assert_eq!(tasks.of(2), None);
        assert!(tasks.has_ended(2) && !tasks.has_ended(1));
        tasks.settle(&[(&a, false), (&b, true)]);
        assert!(!tasks.has_ended(2));
    }

    #[test]
    fn an_app_goes_before_the_terminal_that_started_it() {
        let (foot, web) = (window(1, "foot", 7), window(2, "org.example.Web", 30));
        let mut source = in_terminal(&[8, 7]);
        source.owner.id = "web".into();
        assert_eq!(source.window(&[(&foot, true), (&web, false)]), Some(2));
        assert_eq!(source.window(&[(&foot, true)]), Some(1));
        assert_eq!(in_terminal(&[5]).window(&[(&foot, true)]), None);
    }

    #[test]
    fn a_window_can_come_later() {
        let foot = window(1, "foot", 7);
        let mut tasks = Tasks::default();
        tasks.take(update("x", &in_terminal(&[7]), HALF), &[]);
        tasks.settle(&[(&foot, false)]);
        assert_eq!(tasks.of(1), HALF);
    }

    #[test]
    fn a_percentage_says_more() {
        let foot = window(1, "foot", 7);
        let windows = [(&foot, true)];
        let shell = in_terminal(&[7]);
        let mut tasks = Tasks::default();
        tasks.take(update("x", &shell, HALF), &windows);
        tasks.take(update("y", &shell, Some(Progress::Busy)), &windows);
        assert_eq!(tasks.of(1), HALF);
        tasks.take(update("x", &shell, None), &windows);
        assert_eq!(tasks.of(1), Some(Progress::Busy));
    }

    #[test]
    fn the_programs_before_this_one_are_known() {
        let source = Source::of(std::process::id(), "application://org.example.Web.desktop");
        assert_eq!(source.owner.id, "org.example.Web");
        assert_eq!(
            source.parents.first(),
            Some(&std::os::unix::process::parent_id())
        );
    }
}
