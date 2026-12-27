//! Runs the tray on a D-Bus of its own, with apps and another shell that are only pretend.

use std::{sync::atomic::Ordering, time::Duration};

use pretend::{until, App, Bus, Icon, Menu, ICON, MENU, WATCHER, WATCHER_PATH};
use tap_shell::tray::{Entry, Item, Status, Tray, Turn, Update};
use zbus::{block_on, interface, object_server::SignalEmitter, zvariant::Value, Connection};

mod pretend;

/// The list of another shell.
struct OtherList(Vec<String>);

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl OtherList {
    fn register_status_notifier_host(&self, _service: &str) {}

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.0.clone()
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;
}

fn items(tray: &mut Tray, what: &str, wanted: impl Fn(&[Item]) -> bool) -> Vec<Item> {
    until(what, || {
        tray.updates().into_iter().find_map(|update| match update {
            Update::Items(items) if wanted(&items) => Some(items),
            _ => None,
        })
    })
}

fn menu(tray: &mut Tray) -> Option<Vec<Entry>> {
    until("a menu", || {
        tray.updates().into_iter().find_map(|update| match update {
            Update::Menu(_, menu) => Some(menu),
            _ => None,
        })
    })
}

fn start(bus: &Bus) -> Tray {
    let tray = Tray::start(Some(&bus.address)).unwrap();
    let connection = bus.connect();
    let has_list = || {
        let bus = Some("org.freedesktop.DBus");
        let call = connection.call_method(bus, "/", bus, "NameHasOwner", &WATCHER);
        block_on(call)
            .unwrap()
            .body()
            .deserialize::<bool>()
            .unwrap()
    };
    until("the list", || has_list().then_some(()));
    tray
}

fn emitter(connection: &Connection, path: &'static str) -> SignalEmitter<'static> {
    SignalEmitter::new(connection, path).unwrap()
}

#[test]
fn icons_come_change_and_go() {
    let bus = Bus::new();
    let mut tray = start(&bus);
    let app = App::start(&bus);
    app.sign_up();
    let found = items(&mut tray, "the icon", |items| items.len() == 1);
    assert_eq!(found[0].key, app.key());
    assert_eq!(found[0].title, "Example");
    assert_eq!(found[0].status, Status::NeedsAttention);
    assert!(found[0].has_menu);
    // These apps all run in this very process.
    assert!(found[0].owner.has_window("x", Some(std::process::id())));

    *app.title.lock().unwrap() = "Another".into();
    block_on(Icon::new_title(&emitter(&app.connection, ICON))).unwrap();
    items(&mut tray, "the new title", |items| {
        items[0].title == "Another"
    });

    tray.activate(&app.key());
    until("the click", || (app.events() == ["activate"]).then_some(()));
    tray.activate_other(&app.key());
    let turn = |steps, is_sideways| Turn { steps, is_sideways };
    tray.scroll(&app.key(), turn(1, false));
    tray.scroll(&app.key(), turn(-1, true));
    let all = [
        "activate other",
        "scroll -120 vertical",
        "scroll 120 horizontal",
    ];
    until("the rest", || (app.events()[1..] == all).then_some(()));

    let other = App::start(&bus);
    other.sign_up();
    items(&mut tray, "another icon", |items| items.len() == 2);
    app.quit();
    let left = items(&mut tray, "it to go", |items| items.len() == 1);
    assert_eq!(left[0].key, other.key());
}

#[test]
fn menus_open_change_and_take_clicks() {
    let bus = Bus::new();
    let mut tray = start(&bus);
    let app = App::start(&bus);
    app.sign_up();
    items(&mut tray, "the icon", |items| items.len() == 1);
    tray.open_menu(&app.key());
    let entries = menu(&mut tray).unwrap();
    assert_eq!((entries[0].id, entries[0].label.as_str()), (7, "Quit"));

    *app.label.lock().unwrap() = "Stop".into();
    let emitter = emitter(&app.connection, MENU);
    block_on(Menu::layout_updated(&emitter, 2, 0)).unwrap();
    assert_eq!(menu(&mut tray).unwrap()[0].label, "Stop");

    tray.choose(&app.key(), 7);
    until("the click", || {
        (app.events() == ["clicked 7"]).then_some(())
    });

    // Some have that for a click as well, and say so by refusing it.
    app.only_menu.store(true, Ordering::Relaxed);
    tray.activate(&app.key());
    let wants = Update::WantsMenu(app.key());
    until("the wish", || tray.updates().contains(&wants).then_some(()));

    // Nobody is told once it is closed.
    tray.close_menu();
    std::thread::sleep(Duration::from_millis(100));
    block_on(Menu::layout_updated(&emitter, 3, 0)).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(tray.updates(), []);

    tray.open_menu("nobody/there");
    assert_eq!(menu(&mut tray), None);
}

#[test]
fn the_list_of_another_shell_is_shared() {
    let bus = Bus::new();
    let (first, second) = (App::start(&bus), App::start(&bus));
    let shell = bus.connect();
    let list = OtherList(vec![first.key()]);
    block_on(shell.object_server().at(WATCHER_PATH, list)).unwrap();
    block_on(shell.request_name(WATCHER)).unwrap();
    let mut tray = start(&bus);
    items(&mut tray, "the icon on the list", |items| items.len() == 1);

    let emitter = emitter(&shell, WATCHER_PATH);
    block_on(OtherList::status_notifier_item_registered(
        &emitter,
        &second.key(),
    ))
    .unwrap();
    items(&mut tray, "a new one", |items| items.len() == 2);
    block_on(OtherList::status_notifier_item_unregistered(
        &emitter,
        &second.key(),
    ))
    .unwrap();
    items(&mut tray, "it to go", |items| items.len() == 1);
    // It is not looked after any more.
    *second.title.lock().unwrap() = "Another".into();
    let own = SignalEmitter::new(&second.connection, ICON).unwrap();
    block_on(Icon::new_title(&own)).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(tray.updates(), []);

    // The other shell ends. The icon stays, although its app does not sign up again.
    block_on(shell.close()).unwrap();
    let (reader, own) = (bus.connect(), first.key());
    let listed = || {
        let to = (Some(WATCHER), WATCHER_PATH);
        let interface = Some("org.freedesktop.DBus.Properties");
        let property = (WATCHER, "RegisteredStatusNotifierItems");
        let call = reader.call_method(to.0, to.1, interface, "Get", &property);
        let reply = block_on(call).ok()?;
        let body = reply.body();
        Vec::<String>::try_from(body.deserialize::<Value>().ok()?).ok()
    };
    until("the list to be taken over", || {
        listed().filter(|list| *list == [own.clone()])
    });
    second.sign_up();
    items(&mut tray, "the other one", |items| items.len() == 2);
    first.quit();
    items(&mut tray, "it to go", |items| items.len() == 1);
    until("it to go from the list", || {
        listed().filter(|list| *list == [second.key()])
    });
}

#[test]
fn strange_icons_do_no_harm() {
    let bus = Bus::new();
    let mut tray = start(&bus);
    let stranger = bus.connect();
    for service in ["", "/no path", "/nothing/here", "org.example.Nobody", "a b"] {
        let method = "RegisterStatusNotifierItem";
        let to = (Some(WATCHER), WATCHER_PATH, Some(WATCHER));
        let call = stranger.call_method(to.0, to.1, to.2, method, &service);
        let _ = block_on(call);
    }
    let app = App::start(&bus);
    app.sign_up();
    let found = items(&mut tray, "the good one", |items| !items.is_empty());
    assert_eq!(found[0].key, app.key());
}
