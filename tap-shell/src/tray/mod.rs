//! Icons that apps put in a tray, and their menus.
//!
//! Apps offer them over D-Bus, by the StatusNotifierItem protocol. They sign up on a list
//! that only one program has at a time. If another shell has it, this uses that one, and
//! takes over once it is gone.
//!
//! Older apps only know the tray of X11, which is in `old`. Their icons are on the same list.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    error::Error,
    future::Future,
    os::fd::{AsFd, BorrowedFd},
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use async_channel::{Receiver, Sender};
use enumflags2::BitFlags;
use futures_util::{
    future::{self, AbortHandle, Either, LocalBoxFuture},
    pin_mut,
    stream::{self, FuturesUnordered, SelectAll},
    FutureExt, StreamExt,
};
use zbus::{
    message::Message,
    names::BusName,
    zvariant::{DynamicType, ObjectPath, Value},
    Connection, MatchRule, MessageStream,
};

use crate::{
    bus::{self, is_gone, new_owner, owner_changes, Inbox, Outbox, Which, BUS, BUS_PATH},
    config::Color,
};

pub use item::{Icon, Item, Picture, Status};
pub use menu::{Entry, Mark};
use old::OldTray;
pub use owner::Owner;
pub use pins::Pins;
use watcher::Watcher;

mod item;
mod menu;
mod old;
mod owner;
mod pins;
mod watcher;

const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
/// Menus do not wait longer than this for an app that wants to update them first.
const MENU_PATIENCE: Duration = Duration::from_millis(500);
/// Apps often change several things in a row. They are only read once then.
const CALM: Duration = Duration::from_millis(50);

/// What is new.
#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    /// All icons, in no particular order.
    Items(Vec<Item>),
    /// The menu that was asked for, or how it is now. Without one, there is none, or it is
    /// gone along with its app.
    Menu(String, Option<Vec<Entry>>),
    /// The app with this key does nothing by itself after a click, but has a menu.
    WantsMenu(String),
}

/// How far a wheel turned over an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Turn {
    /// More than 0 is down, or to the right.
    pub steps: i32,
    pub is_sideways: bool,
}

/// What the user does. Each is for the icon with a key.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Command {
    Activate(String),
    /// A click with the middle button.
    ActivateOther(String),
    Scroll(String, Turn),
    OpenMenu(String),
    CloseMenu,
    Choose(String, i32),
    Prepare(String, i32),
}

/// The tray. It ends when this is dropped.
pub struct Tray {
    commands: Sender<Command>,
    updates: Inbox<Update>,
    old: Option<OldTray>,
    /// The icons of apps on D-Bus, and the older ones.
    items: [Vec<Item>; 2],
    is_new: bool,
}

impl Tray {
    /// Use the D-Bus of the session, or the one at `address`.
    pub fn start(address: Option<&str>) -> Result<Self, Box<dyn Error>> {
        let (commands, received) = async_channel::unbounded();
        let updates = bus::start(
            "tray icons",
            Which::Session(address),
            move |connection, outbox| {
                let host = Host {
                    connection,
                    outbox,
                    items: RefCell::default(),
                };
                Rc::new(host).run(received)
            },
        )?;
        Ok(Self {
            commands,
            updates,
            old: None,
            items: Default::default(),
            is_new: false,
        })
    }

    /// What happened since the last call.
    pub fn updates(&mut self) -> Vec<Update> {
        let old = self.old.as_ref().map(|old| old.updates.updates());
        let mut others = Vec::new();
        for (own, updates) in [self.updates.updates(), old.unwrap_or_default()]
            .into_iter()
            .enumerate()
        {
            for update in updates {
                match update {
                    Update::Items(items) => {
                        self.items[own] = items;
                        self.is_new = true;
                    }
                    menu => others.push(menu),
                }
            }
        }
        let is_new = std::mem::take(&mut self.is_new);
        let items = is_new.then(|| Update::Items(self.items.concat()));
        items.into_iter().chain(others).collect()
    }

    /// Readable when there are updates.
    pub fn fds(&self) -> impl Iterator<Item = BorrowedFd<'_>> {
        let old = self.old.as_ref().map(|old| old.updates.as_fd());
        [self.updates.as_fd()].into_iter().chain(old)
    }

    /// Have the icons of X11 apps as well, which run on this display. `None` is for no such
    /// apps. Connecting to X11 is what starts it, so this has to wait for the first one.
    /// `text` is the color of text on the bar.
    pub fn set_x11(&mut self, display: Option<String>, text: Color) {
        self.old = display.and_then(|display| {
            OldTray::start(display, text)
                .inspect_err(|err| eprintln!("tap-shell: no tray icons of X11 apps: {err}"))
                .ok()
        });
        self.items[1].clear();
        self.is_new = true;
    }

    /// The tray and the window of an icon, if it is one of an X11 app.
    fn old(&self, key: &str) -> Option<(&OldTray, u32)> {
        Some((self.old.as_ref()?, old::window(key)?))
    }

    fn send(&self, command: Command) {
        // Without D-Bus there is nobody to tell.
        let _ = self.commands.try_send(command);
    }

    /// Do what a click on the icon does. For some apps that is to open the menu, which is an
    /// update.
    pub fn activate(&self, key: &str) {
        match self.old(key) {
            Some((old, window)) => old.click(window),
            None => self.send(Command::Activate(key.into())),
        }
    }

    /// The same for the middle button.
    pub fn activate_other(&self, key: &str) {
        match self.old(key) {
            Some((old, window)) => old.click_other(window),
            None => self.send(Command::ActivateOther(key.into())),
        }
    }

    pub fn scroll(&self, key: &str, turn: Turn) {
        match self.old(key) {
            Some((old, window)) => old.scroll(window, turn),
            None => self.send(Command::Scroll(key.into(), turn)),
        }
    }

    /// Ask for the menu, and for changes to it from now on. Only one is open at a time.
    pub fn open_menu(&self, key: &str) {
        match self.old(key) {
            Some((old, window)) => old.open_menu(window),
            None => self.send(Command::OpenMenu(key.into())),
        }
    }

    pub fn close_menu(&self) {
        self.send(Command::CloseMenu);
    }

    /// A menu below this entry opens. Some apps only fill it now, which is an update.
    pub fn prepare(&self, key: &str, entry: i32) {
        self.send(Command::Prepare(key.into(), entry));
    }

    /// Choose an entry of a menu.
    pub fn choose(&self, key: &str, entry: i32) {
        match self.old(key) {
            Some((old, window)) => old.choose(window, entry),
            None => self.send(Command::Choose(key.into(), entry)),
        }
    }
}

/// The app and the path of an icon.
fn split(key: &str) -> Option<(&str, &str)> {
    let (app, path) = key.split_at(key.find('/')?);
    BusName::try_from(app).ok()?;
    ObjectPath::try_from(path).ok()?;
    Some((app, path))
}

type Reply = zbus::Result<Message>;

async fn call<B>(
    connection: &Connection,
    (app, path): (&str, &str),
    interface: &str,
    method: &str,
    body: &B,
) -> Reply
where
    B: serde::ser::Serialize + DynamicType,
{
    connection
        .call_method(Some(app), path, Some(interface), method, body)
        .await
}

/// `None` if it takes too long.
async fn within<T>(time: Duration, task: impl Future<Output = T>) -> Option<T> {
    pin_mut!(task);
    match future::select(task, async_io::Timer::after(time)).await {
        Either::Left((result, _)) => Some(result),
        Either::Right(_) => None,
    }
}

/// Signals of one object. An empty `member` is for all of them.
async fn signals(
    connection: &Connection,
    (app, path): (&str, &str),
    interface: &str,
    member: &str,
) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(app)?
        .path(path)?
        .interface(interface)?;
    let rule = if member.is_empty() {
        rule
    } else {
        rule.member(member)?
    };
    MessageStream::for_match_rule(rule.build(), connection, None).await
}

async fn has_owner(connection: &Connection, name: &str) -> bool {
    let reply = call(connection, (BUS, BUS_PATH), BUS, "NameHasOwner", &name).await;
    reply.is_ok_and(|reply| reply.body().deserialize().unwrap_or(false))
}

/// The icons that there are, with a way to stop watching them.
type Known = BTreeMap<String, AbortHandle>;

struct Host {
    connection: Connection,
    outbox: Outbox<Update>,
    items: RefCell<BTreeMap<String, Item>>,
}

impl Host {
    async fn run(self: Rc<Self>, commands: Receiver<Command>) -> zbus::Result<()> {
        let connection = &self.connection;
        let watcher = Watcher::default();
        let list = watcher.icons();
        connection
            .object_server()
            .at(watcher::PATH, watcher)
            .await?;
        let mut owners = owner_changes(connection, watcher::NAME).await?.fuse();
        // Without a flag, this waits until the name is free.
        connection
            .request_name_with_flags(watcher::NAME, BitFlags::empty())
            .await?;
        let own = connection.unique_name().map(|name| name.to_string());
        let host = format!("org.kde.StatusNotifierHost-{}", std::process::id());
        let _ = connection.request_name(host.as_str()).await;

        let mut signs: SelectAll<MessageStream> = SelectAll::new();
        for signal in [
            "StatusNotifierItemRegistered",
            "StatusNotifierItemUnregistered",
        ] {
            let address = (watcher::NAME, watcher::PATH);
            signs.push(signals(connection, address, watcher::NAME, signal).await?);
        }
        let mut icons: FuturesUnordered<LocalBoxFuture<Option<String>>> = FuturesUnordered::new();
        let mut jobs: FuturesUnordered<LocalBoxFuture<()>> = FuturesUnordered::new();
        let mut known = Known::new();
        let mut menu: LocalBoxFuture<()> = future::pending().boxed_local();
        // Apps can have signed up already, also when the list is our own.
        for key in self.listed(&host).await {
            self.follow(key, &mut known, &icons);
        }
        let commands = commands.fuse();
        pin_mut!(commands);
        loop {
            futures_util::select_biased! {
                command = commands.next() => match command {
                    Some(Command::OpenMenu(key)) => {
                        menu = self.clone().show_menu(key).boxed_local();
                    }
                    Some(Command::CloseMenu) => menu = future::pending().boxed_local(),
                    Some(Command::Activate(key)) => {
                        jobs.push(self.clone().activate(key).boxed_local());
                    }
                    Some(Command::ActivateOther(key)) => {
                        jobs.push(self.clone().activate_other(key).boxed_local());
                    }
                    Some(Command::Scroll(key, turn)) => {
                        jobs.push(self.clone().scroll(key, turn).boxed_local());
                    }
                    Some(Command::Choose(key, entry)) => {
                        jobs.push(self.clone().choose(key, entry).boxed_local());
                    }
                    Some(Command::Prepare(key, entry)) => {
                        jobs.push(self.clone().prepare(key, entry).boxed_local());
                    }
                    // The bar has ended.
                    None => return Ok(()),
                },
                change = owners.select_next_some() => {
                    let owner = new_owner(&change);
                    if owner.is_some() && owner == own {
                        // Apps sign up again when the list is in other hands. Not all of
                        // them do, so keep those that are there.
                        for key in known.keys() {
                            if list.lock().is_ok_and(|mut list| list.insert(key.clone())) {
                                let follow = Watcher::follow(
                                    list.clone(), connection.clone(), key.clone());
                                connection.executor().spawn(follow, "tray icon").detach();
                            }
                        }
                    } else if owner.is_some() {
                        for key in self.listed(&host).await {
                            self.follow(key, &mut known, &icons);
                        }
                    }
                },
                sign = signs.select_next_some() => {
                    let Ok(sign) = sign else { continue };
                    let Ok(key) = sign.body().deserialize::<String>() else { continue };
                    let header = sign.header();
                    match header.member().map(|member| member.as_str()) {
                        Some("StatusNotifierItemRegistered") => {
                            self.follow(key, &mut known, &icons);
                        }
                        // An app can take away an icon and stay.
                        _ => self.remove(&key, &mut known),
                    }
                },
                key = icons.select_next_some() => {
                    if let Some(key) = key {
                        self.remove(&key, &mut known);
                    }
                }
                () = jobs.select_next_some() => {}
                () = (&mut menu).fuse() => menu = future::pending().boxed_local(),
            }
        }
    }

    /// Show the icons of the program that has the list, and get those that are on it.
    async fn listed(&self, host: &str) -> Vec<String> {
        let address = (watcher::NAME, watcher::PATH);
        let method = "RegisterStatusNotifierHost";
        let _ = call(&self.connection, address, watcher::NAME, method, &host).await;
        let property = (watcher::NAME, "RegisteredStatusNotifierItems");
        let Ok(reply) = call(&self.connection, address, PROPERTIES, "Get", &property).await else {
            return Vec::new();
        };
        let body = reply.body();
        let list = body.deserialize::<Value>().ok();
        list.and_then(|list| Vec::<String>::try_from(list).ok())
            .unwrap_or_default()
    }

    /// Keep an eye on an icon until its app is gone.
    fn follow(
        self: &Rc<Self>,
        key: String,
        known: &mut Known,
        icons: &FuturesUnordered<LocalBoxFuture<'static, Option<String>>>,
    ) {
        if split(&key).is_some() && !known.contains_key(&key) && known.len() < watcher::MOST {
            let host = self.clone();
            let own = key.clone();
            // Those that cannot be read stay unknown to the user.
            let watch = async move { host.watch_icon(&own).await.ok() };
            let (watch, stop) = future::abortable(watch);
            known.insert(key.clone(), stop);
            // One that was stopped is gone already, and may be there again.
            let follow = watch.map(|result| result.ok().map(|_| key));
            icons.push(follow.boxed_local());
        }
    }

    fn remove(&self, key: &str, known: &mut Known) {
        if let Some(stop) = known.remove(key) {
            stop.abort();
        }
        if self.items.borrow_mut().remove(key).is_some() {
            self.publish();
        }
    }

    fn publish(&self) {
        let items = self.items.borrow().values().cloned().collect();
        self.outbox.send(Update::Items(items));
    }

    async fn watch_icon(&self, key: &str) -> zbus::Result<()> {
        let Some(address @ (app, _)) = split(key) else {
            return Ok(());
        };
        let connection = &self.connection;
        let changes = stream::select(
            signals(connection, address, ITEM, "").await?,
            signals(connection, address, PROPERTIES, "PropertiesChanged").await?,
        );
        let mut changes = changes.fuse();
        let mut owners = owner_changes(connection, app).await?.fuse();
        let owner = self.owner(app).await?;
        loop {
            let reply = call(connection, address, PROPERTIES, "GetAll", &ITEM).await;
            // Taken away in the meantime.
            if !has_owner(connection, app).await {
                return Ok(());
            }
            if let Ok(properties) = reply.and_then(|reply| reply.body().deserialize()) {
                let item = Item::new(key, &owner, &properties);
                let old = self.items.borrow_mut().insert(key.into(), item.clone());
                if old != Some(item) {
                    self.publish();
                }
            }
            futures_util::select! {
                _ = changes.next() => {}
                change = owners.next() => {
                    if change.is_none_or(|change| is_gone(&change)) {
                        return Ok(());
                    }
                }
            }
            async_io::Timer::after(CALM).await;
            while changes.next().now_or_never().flatten().is_some() {}
        }
    }

    async fn owner(&self, app: &str) -> zbus::Result<Owner> {
        let address = (BUS, BUS_PATH);
        let method = "GetConnectionUnixProcessID";
        let reply = call(&self.connection, address, BUS, method, &app).await?;
        Ok(Owner::of(reply.body().deserialize()?))
    }

    fn item(&self, key: &str) -> Option<Item> {
        self.items.borrow().get(key).cloned()
    }

    async fn activate(self: Rc<Self>, key: String) {
        let (Some(item), Some(address)) = (self.item(&key), split(&key)) else {
            return;
        };
        if !item.only_menu {
            // The place of the icon, which nobody can know in Wayland.
            let done = call(&self.connection, address, ITEM, "Activate", &(0, 0)).await;
            if done.is_ok() || item.menu.is_none() {
                return;
            }
        }
        self.outbox.send(Update::WantsMenu(key));
    }

    async fn activate_other(self: Rc<Self>, key: String) {
        if let Some(address) = split(&key) {
            let _ = call(
                &self.connection,
                address,
                ITEM,
                "SecondaryActivate",
                &(0, 0),
            )
            .await;
        }
    }

    async fn scroll(self: Rc<Self>, key: String, turn: Turn) {
        if let (Some(item), Some(address)) = (self.item(&key), split(&key)) {
            let _ = call(
                &self.connection,
                address,
                ITEM,
                "Scroll",
                &item.scroll(turn),
            )
            .await;
        }
    }

    async fn menu(&self, item: &Item) -> Option<Vec<Entry>> {
        let (app, _) = split(&item.key)?;
        let address = (app, item.menu.as_ref()?.as_str());
        let connection = &self.connection;
        // Some apps only fill the menu now. Others do not know this and say so.
        let about = call(connection, address, MENU, "AboutToShow", &0);
        let _ = within(MENU_PATIENCE, about).await;
        let names: [&str; 0] = [];
        let reply = call(connection, address, MENU, "GetLayout", &(0, -1, &names[..])).await;
        let layout: (u32, menu::Layout) = reply.ok()?.body().deserialize().ok()?;
        Some(menu::parse(layout.1))
    }

    /// Show a menu and its changes, until this is dropped.
    async fn show_menu(self: Rc<Self>, key: String) {
        let item = self.item(&key);
        let path = item.as_ref().and_then(|item| item.menu.clone());
        let (Some(item), Some(path), Some((app, _))) = (item, path, split(&key)) else {
            return self.outbox.send(Update::Menu(key, None));
        };
        let changes = signals(&self.connection, (app, path.as_str()), MENU, "").await;
        let mut old = None;
        let mut changes = changes.ok();
        loop {
            let menu = self.menu(&item).await;
            let is_there = menu.is_some();
            if old.as_ref() != Some(&menu) {
                self.outbox.send(Update::Menu(key.clone(), menu.clone()));
                old = Some(menu);
            }
            let Some(changes) = changes.as_mut().filter(|_| is_there) else {
                return;
            };
            if changes.next().await.is_none() {
                return;
            }
            async_io::Timer::after(CALM).await;
            while changes.next().now_or_never().flatten().is_some() {}
        }
    }

    async fn prepare(self: Rc<Self>, key: String, entry: i32) {
        let (Some(item), Some((app, _))) = (self.item(&key), split(&key)) else {
            return;
        };
        let Some(menu) = &item.menu else { return };
        let address = (app, menu.as_str());
        let _ = call(&self.connection, address, MENU, "AboutToShow", &entry).await;
    }

    async fn choose(self: Rc<Self>, key: String, entry: i32) {
        let (Some(item), Some((app, _))) = (self.item(&key), split(&key)) else {
            return;
        };
        let Some(menu) = &item.menu else { return };
        let time = SystemTime::now().duration_since(UNIX_EPOCH);
        let time = time.map_or(0, |time| time.as_secs() as u32);
        let click = (entry, "clicked", Value::from(0), time);
        let address = (app, menu.as_str());
        let _ = call(&self.connection, address, MENU, "Event", &click).await;
    }
}
