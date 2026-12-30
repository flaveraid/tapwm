use super::*;

/// The real bar, on a thread instead of in a program of its own.
struct Bar {
    stream: UnixStream,
    thread: Option<JoinHandle<()>>,
    _dir: tempfile::TempDir,
}

impl Bar {
    fn start(rig: &mut Rig, settings: &str) -> Self {
        // There can be a real tray where this runs.
        let sources = Self::sources(None);
        Self::with_sources(
            rig,
            &format!("tray = false\nnotifications = false\nsearch = false\n{settings}"),
            sources,
        )
    }

    fn with_tray(rig: &mut Rig, settings: &str, bus: Option<&pretend::Bus>) -> Self {
        Self::with_sources(rig, settings, Self::sources(bus))
    }

    /// Nothing of the computer that this runs on.
    fn sources(bus: Option<&pretend::Bus>) -> tap_shell::Sources {
        let address = bus.map(|bus| bus.address.clone());
        tap_shell::Sources {
            session_bus: address.clone(),
            system_bus: address.or(Some("unix:path=/nowhere".into())),
            backlights: "/nowhere".into(),
            batteries: "/nowhere".into(),
            mixer: "/nowhere".into(),
            connectors: "/nowhere".into(),
            ddcutil: "/nowhere".into(),
            settings: "/nowhere".into(),
            browser: "/nowhere".into(),
            downloads: None,
            airplane: None,
            show_keys: None,
            tray: None,
            others: Duration::ZERO,
            apps: tapdraw::Library::of(Vec::new()),
            recent: None,
            pinned: None,
            home: None,
            weather: None,
        }
    }

    fn with_sources(rig: &mut Rig, settings: &str, sources: tap_shell::Sources) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, settings).unwrap();
        let stream = UnixStream::connect(runtime_dir().join(&rig.app.socket_name)).unwrap();
        let own = stream.try_clone().unwrap();
        let thread = std::thread::spawn(move || {
            let connection = Connection::from_socket(own).unwrap();
            // It ends when the connection does.
            let _ = tap_shell::run(&connection, Some(&path), sources);
        });
        rig.until("room for the bar", |rig| {
            rig.app.monitor.usable.size.h == rig.app.output_size().h - 44
        });
        Self {
            stream,
            thread: Some(thread),
            _dir: dir,
        }
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

/// Where the bar is when nothing happens.
const ON_BAR: f64 = 380.0;

impl Rig {
    /// Move a finger that is down in small steps.
    fn slide(&mut self, from: (f64, f64), to: (f64, f64)) {
        for step in 1..=10 {
            let part = f64::from(step) / 10.0;
            let (x, y) = (to.0 - from.0, to.1 - from.1);
            self.motion(0, from.0 + x * part, from.1 + y * part);
        }
    }

    /// Hold a finger on the bar until the previews are open, and let go.
    fn open_previews(&mut self) {
        self.down(0, 300.0, ON_BAR);
        self.until("the previews", |rig| {
            rig.app.shrunk().is_some_and(|shrunk| shrunk.zoom < 0.5) && !rig.app.is_moving()
        });
        self.up(0);
        self.wait(Duration::from_millis(300));
    }

    /// The distinct colors of windows in a row.
    fn windows_at(&mut self, y: i32) -> Vec<u32> {
        let mut row = self.row_at(y);
        row.retain(|color| [RED, GREEN, BLUE].contains(color));
        row.dedup();
        row
    }
}

/// In the middle of the pictures on the bar.
const PREVIEWS: i32 = 295;

#[test]
fn the_bar_goes_from_window_to_window() {
    let mut rig = Rig::new(1);
    let _bar = Bar::start(&mut rig, "");
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let blue = rig.open(BLUE);
    assert_eq!(red.size(), (WIDTH, HEIGHT - 44));
    // The bar shows below the windows.
    assert!(rig.pixels()[((HEIGHT - 44) * WIDTH) as usize..]
        .iter()
        .any(|color| *color != BACKGROUND));

    // A flick goes one window on, however far it is.
    rig.down(0, 300.0, ON_BAR);
    rig.slide((300.0, ON_BAR), (500.0, ON_BAR));
    rig.up(0);
    rig.until("the empty screen", |rig| {
        rig.colors() == [BACKGROUND] && !rig.app.is_moving()
    });
    for color in [BLUE, GREEN] {
        rig.down(0, 300.0, ON_BAR);
        rig.slide((300.0, ON_BAR), (100.0, ON_BAR));
        rig.up(0);
        rig.until("the window before", |rig| {
            rig.colors() == [color] && !rig.app.is_moving()
        });
    }
    rig.until("focus", |_| green.focused() && !blue.focused());

    // A slide takes the windows along, which make room for the larger bar.
    rig.down(0, 300.0, ON_BAR);
    rig.slide((300.0, ON_BAR), (280.0, ON_BAR));
    rig.until("small windows", |rig| rig.app.shrunk().is_some());
    rig.until("both windows", |rig| rig.windows_at(100) == [RED, GREEN]);
    rig.slide((280.0, ON_BAR), (245.0, ON_BAR));
    rig.time += Duration::from_millis(500);
    rig.up(0);
    rig.until("the first window", |rig| {
        rig.colors() == [RED] && rig.app.shrunk().is_none() && red.focused()
    });
    // It has not been told of any other size.
    assert_eq!(red.size(), (WIDTH, HEIGHT - 44));
    // Nothing on the bar is for the windows.
    assert_eq!(red.events(), Vec::<String>::new());

    // Swiping up on the bar uses tapwm's configured bottom-edge gesture (default: launcher).
    let dir = tempfile::tempdir().unwrap();
    let launched = dir.path().join("launched");
    rig.app.config.launcher = format!("touch {}", launched.display());
    rig.down(0, 300.0, ON_BAR);
    rig.slide((300.0, ON_BAR), (300.0, 250.0));
    rig.up(0);
    rig.until("the launcher", |_| launched.exists());
    assert!(!rig.app.monitor.overview.is_open());

    // Setting bottom-edge swipe-up to none suppresses swipe-up on the bar too.
    let (config, problems) =
        Config::parse("[[gesture]]\nfingers = 1\nswipe = 'up'\nedge = 'bottom'\naction = 'none'");
    assert!(problems.is_empty(), "{problems:?}");
    rig.app.config.gestures = config.gestures;
    rig.app
        .recognizer
        .set_gestures(rig.app.config.gestures.clone());
    std::fs::remove_file(&launched).unwrap();
    rig.down(0, 300.0, ON_BAR);
    rig.slide((300.0, ON_BAR), (300.0, 250.0));
    rig.up(0);
    rig.wait(Duration::from_millis(50));
    assert!(!launched.exists());
    assert!(!rig.app.monitor.overview.is_open());

    // Three-finger swipe down starting on the bar escalates to tapwm and opens overview mid-swipe.
    for finger in 0..3 {
        rig.down(finger, 240.0 + 40.0 * f64::from(finger), ON_BAR);
    }
    for step in 1..=10 {
        for finger in 0..3 {
            rig.motion(
                finger,
                240.0 + 40.0 * f64::from(finger),
                ON_BAR + 10.0 * f64::from(step),
            );
        }
    }
    rig.until("the overview", |rig| rig.app.monitor.overview.is_open());
    for finger in 0..3 {
        rig.up(finger);
    }
}

#[test]
fn holding_the_bar_shows_previews() {
    let dir = tempfile::tempdir().unwrap();
    let made = dir.path().join("launcher");
    let mut rig = Rig::new(1);
    rig.app.config.launcher = format!("touch {}", made.display());
    let _bar = Bar::start(&mut rig, "");
    let red = rig.open(RED);
    let green = rig.open(GREEN);

    rig.open_previews();
    rig.until("both pictures", |rig| {
        rig.windows_at(PREVIEWS) == [RED, GREEN]
    });
    // The large window is in the middle, with the one before beside it.
    rig.until("the windows", |rig| rig.windows_at(80) == [RED, GREEN]);

    // They can be moved, too.
    rig.down(0, 200.0, 80.0);
    rig.slide((200.0, 80.0), (420.0, 80.0));
    rig.until("the window before", |rig| rig.color_at(300, 80) == RED);
    rig.time += Duration::from_millis(500);
    rig.up(0);
    rig.until("focus", |rig| red.focused() && !rig.app.is_moving());
    assert_eq!(rig.windows_at(80), [RED, GREEN]);

    // A tap on a picture goes there.
    let x = rig.row_at(PREVIEWS).iter().rposition(|c| *c == GREEN);
    rig.tap((x.unwrap() as f64 - 20.0, f64::from(PREVIEWS)));
    rig.until("the window", |rig| {
        rig.colors() == [GREEN] && rig.app.shrunk().is_none() && green.focused()
    });

    // So does one on a large window.
    rig.settle();
    rig.open_previews();
    let x = rig.row_at(80).iter().position(|color| *color == RED);
    rig.tap((x.unwrap() as f64 + 10.0, 80.0));
    rig.until("the other window", |rig| {
        rig.colors() == [RED] && rig.app.shrunk().is_none()
    });

    // The search field is for opening apps.
    rig.settle();
    rig.open_previews();
    assert!(!made.exists());
    rig.tap((300.0, 208.0));
    rig.until("the launcher", |rig| {
        made.exists() && rig.app.shrunk().is_none()
    });
    assert_eq!(red.events(), Vec::<String>::new());
    assert_eq!(green.events(), Vec::<String>::new());
}

#[test]
fn holding_three_fingers_shows_previews_and_moves_along_them() {
    let mut rig = Rig::new(1);
    let _bar = Bar::start(&mut rig, "");
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let blue = rig.open(BLUE);
    let hold = |rig: &mut Rig| {
        for finger in 0..3 {
            rig.down(finger, 300.0 + 40.0 * f64::from(finger), 150.0);
        }
        rig.until("the previews", |rig| {
            rig.app.shrunk().is_some_and(|shrunk| shrunk.zoom < 0.5) && !rig.app.is_moving()
        });
    };
    let lift = |rig: &mut Rig| (0..3).for_each(|finger| rig.up(finger));

    // They stay open for a tap.
    hold(&mut rig);
    lift(&mut rig);
    rig.wait(Duration::from_millis(300));
    assert!(rig.app.shrunk().is_some());

    rig.tap((300.0, 80.0));
    rig.until("the window again", |rig| {
        rig.colors() == [BLUE] && rig.app.shrunk().is_none()
    });
    rig.settle();

    // Or the same fingers go on to a window.
    hold(&mut rig);
    for step in 1..=20 {
        for finger in 0..3 {
            let x = 300.0 + 40.0 * f64::from(finger) - 9.0 * f64::from(step);
            rig.motion(finger, x, 150.0);
        }
    }
    rig.until("the first window", |rig| rig.color_at(300, 80) == RED);
    lift(&mut rig);
    rig.until("only that", |rig| {
        rig.colors() == [RED] && rig.app.shrunk().is_none() && red.focused()
    });

    // On a touchpad, a hold ends when the fingers move, and a swipe begins.
    rig.settle();
    rig.app.touchpad_begin(3, false, rig.time);
    rig.until("the previews", |rig| {
        rig.app.shrunk().is_some_and(|shrunk| shrunk.zoom < 0.5) && !rig.app.is_moving()
    });
    rig.app.touchpad_end(true, rig.time);
    rig.app.touchpad_begin(3, true, rig.time);
    for _ in 0..10 {
        rig.app.touchpad_motion((10.0, 0.0).into(), rig.time);
    }
    rig.app.touchpad_end(false, rig.time);
    rig.until("the next window", |rig| {
        rig.colors() == [GREEN] && rig.app.shrunk().is_none() && green.focused()
    });
    // The app below gets nothing out of it, as with all gestures.
    assert_eq!(blue.events().last().unwrap(), "cancel");
    assert!(!blue.events().iter().any(|event| event.starts_with("up")));
    assert_eq!(red.events(), Vec::<String>::new());
    assert_eq!(green.events(), Vec::<String>::new());
}

#[test]
fn a_bar_that_stops_leaves_everything_in_order() {
    let mut rig = Rig::new(1);
    let bar = Bar::start(&mut rig, "");
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.down(0, 300.0, ON_BAR);
    rig.slide((300.0, ON_BAR), (280.0, ON_BAR));
    rig.until("small windows", |rig| rig.windows_at(100) == [RED, GREEN]);
    drop(bar);
    rig.until("the whole screen", |rig| {
        let color = rig.color_at(300, 200);
        (color == RED || color == GREEN) && rig.all(color) && !rig.app.is_moving()
    });
    assert_eq!(red.size(), (WIDTH, HEIGHT));
    assert_eq!(green.size(), (WIDTH, HEIGHT));
    rig.up(0);

    // Another one can take its place.
    let _bar = Bar::start(&mut rig, "");
    rig.open_previews();
}

#[test]
fn the_mouse_gets_previews_in_desktop_mode() {
    let mut rig = Rig::new(1);
    let _bar = Bar::start(&mut rig, "mode = 'desktop'\nshortcuts = []");
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let on_red = (60.0, ON_BAR);
    rig.mouse_to(on_red.0, on_red.1);
    let shows = |color| move |rig: &mut Rig| rig.windows_at(280).contains(&color);
    rig.until("the preview", shows(RED));
    // Windows stay as they are.
    assert!(rig.app.shrunk().is_none());
    assert_eq!(rig.color_at(500, 200), GREEN);
    rig.mouse_to(300.0, 150.0);
    rig.until("no preview", |rig| rig.windows_at(280) == [GREEN]);
    // The mouse can go there, and click.
    rig.mouse_to(on_red.0, on_red.1);
    rig.until("the preview", shows(RED));
    rig.mouse_to(100.0, 280.0);
    rig.wait(Duration::from_millis(300));
    assert!(shows(RED)(&mut rig));
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("the window", |rig| rig.colors() == [RED] && red.focused());
    rig.wait(Duration::from_millis(300));

    // So it can on the pieces, any number of times.
    for color in [GREEN, RED, GREEN, RED] {
        rig.mouse_to(300.0, 150.0);
        rig.until("no preview", |rig| rig.windows_at(280).len() == 1);
        let x = if color == RED { 60.0 } else { 350.0 };
        rig.mouse_to(x, ON_BAR);
        rig.wait(Duration::from_millis(700));
        rig.mouse_button(ButtonState::Pressed);
        rig.mouse_button(ButtonState::Released);
        rig.until("the window", |rig| rig.color_at(590, 100) == color);
    }
    rig.wait(Duration::from_millis(300));

    // The wheel goes on by one window.
    rig.mouse_to(300.0, ON_BAR);
    let pointer = rig.app.pointer.clone();
    let turn = AxisFrame::new(0)
        .source(AxisSource::Wheel)
        .value(Axis::Vertical, 15.0);
    pointer.axis(&mut rig.app, turn);
    pointer.frame(&mut rig.app);
    // At the side, where no preview gets.
    rig.until("the other window", |rig| {
        rig.color_at(590, 100) == GREEN && !rig.app.is_moving()
    });
    rig.mouse_to(on_red.0, on_red.1);
    rig.until("the preview", shows(RED));
    // It may have come from another window.
    rig.wait(Duration::from_millis(400));
    // The cross is below the picture, on the right.
    let row = rig.row_at(280);
    let right = row.iter().take(320).rposition(|color| *color == RED);
    rig.mouse_to(right.unwrap() as f64 - 10.0, 340.0);
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("it to close", |_| {
        red.events().contains(&"close".to_string())
    });
    assert!(green.focused());
}

#[test]
fn the_clock_can_show_in_tablet_mode() {
    // From here on is the corner at the right, and the bar does not get there by itself.
    const CORNER: i32 = 560;
    let in_corner = |rig: &mut Rig| {
        let row = rig.row_at(HEIGHT - 22);
        row[CORNER as usize..].iter().any(|c| *c != BACKGROUND)
    };
    let mut rig = Rig::new(1);
    // Its button would be there.
    rig.app.config.on_screen_keyboard.clear();
    let bar = Bar::start(&mut rig, "shortcuts = []");
    let _red = rig.open(RED);
    let _green = rig.open(GREEN);
    rig.until("the bar", |rig| {
        rig.color_at(300, HEIGHT - 22) != BACKGROUND && !rig.app.is_moving()
    });
    rig.wait(Duration::from_millis(500));
    assert!(!in_corner(&mut rig));
    drop(bar);

    let _bar = Bar::start(&mut rig, "tablet-clock = true\nshortcuts = []");
    rig.until("the clock", in_corner);
    rig.wait(Duration::from_millis(300));
    // A slide can still begin there.
    let on_clock = (f64::from(CORNER), ON_BAR);
    rig.down(0, on_clock.0, on_clock.1);
    rig.slide(on_clock, (on_clock.0 - 200.0, on_clock.1));
    rig.up(0);
    rig.until("the window before", |rig| {
        rig.color_at(300, 100) == RED && !rig.app.is_moving()
    });
    rig.wait(Duration::from_millis(1500));
    assert_eq!(rig.color_at(300, 100), RED);
    // A tap opens the panel there, and one beside it closes it.
    let (at_clock, beside) = ((WIDTH - 100, 300), (30, 300));
    rig.tap(on_clock);
    rig.until("the panel", |rig| {
        rig.color_at(at_clock.0, at_clock.1) != RED
    });
    rig.wait(Duration::from_millis(300));
    assert_eq!(rig.color_at(beside.0, beside.1), RED);
    rig.tap((beside.0.into(), beside.1.into()));
    rig.until("no panel", |rig| {
        rig.color_at(at_clock.0, at_clock.1) == RED
    });
    // The shortcut has no place, so it still comes from the top.
    rig.wait(Duration::from_millis(300));
    rig.command(Command::Action(ActionKind::ControlPanel));
    rig.until("the panel", |rig| rig.color_at(300, 20) != RED);
}

#[test]
fn only_the_search_on_home_brings_up_the_on_screen_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    rig.app.config.on_screen_keyboard = "sleep 100".into();
    rig.app.keyboard_folded(true);
    rig.app.check_keyboards();
    let sources = some_apps(dir.path(), &["Alpha", "Beta", "Gamma"]);
    let settings = format!("{ONLY_SEARCH}\ntablet-clock = true\nshortcuts = []");
    let _bar = Bar::with_sources(&mut rig, &settings, sources);
    rig.until("Home with a field to type in", |rig| {
        rig.app.text_fields.is_active()
    });
    rig.wait(Duration::from_millis(500));
    // Below Home.
    let corner = |rig: &mut Rig| rig.color_at(WIDTH - 100, HEIGHT - 44 - 11);
    let bare = corner(&mut rig);

    rig.tap((f64::from(WIDTH) - 40.0, ON_BAR));
    rig.until("the panel", |rig| corner(rig) != bare);
    rig.wait(Duration::from_millis(600));
    assert!(!rig.app.is_on_screen_keyboard_wanted());
    rig.tap((10.0, 300.0));
    rig.until("no panel", |rig| corner(rig) == bare);
    rig.wait(Duration::from_millis(600));
    assert!(!rig.app.is_on_screen_keyboard_wanted());

    rig.tap(TO_SEARCH);
    rig.until("the keyboard", |rig| rig.app.is_on_screen_keyboard_wanted());
    rig.app.hide_on_screen_keyboard();
}

#[test]
fn a_button_on_the_bar_shows_and_hides_the_on_screen_keyboard() {
    let on_button = (f64::from(WIDTH) - 30.0, ON_BAR);
    let has_button = |rig: &mut Rig| rig.color_at(WIDTH - 40, HEIGHT - 22) != BACKGROUND;
    for mode in ["tablet", "desktop"] {
        let mut rig = Rig::new(1);
        rig.app.config.on_screen_keyboard = "sleep 100".into();
        let settings = format!("mode = '{mode}'\nclock = false");
        let bar = Bar::start(&mut rig, &settings);
        rig.until("the button", has_button);
        let when = rig.app.config.on_screen_keyboard_auto;
        for wanted in [true, false, true, false] {
            rig.tap(on_button);
            rig.until("the keyboard to change", |rig| {
                rig.app.is_on_screen_keyboard_wanted() == wanted
            });
        }
        // It leaves alone when the keyboard comes up by itself.
        assert_eq!(rig.app.config.on_screen_keyboard_auto, when);
        drop(bar);

        let bar = Bar::start(&mut rig, &format!("{settings}\nkeyboard-button = false"));
        rig.until("a bar without the button", |rig| {
            rig.color_at(300, HEIGHT - 22) != BACKGROUND && !has_button(rig)
        });
        drop(bar);

        // Nor is there one without a keyboard to show.
        rig.app.config.on_screen_keyboard.clear();
        let _bar = Bar::start(&mut rig, &settings);
        rig.until("a bar without the button", |rig| {
            rig.color_at(300, HEIGHT - 22) != BACKGROUND && !has_button(rig)
        });
    }
}

#[test]
fn shortcuts_on_the_bar_go_to_the_window_in_use() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let settings = "clock = false\nkeyboard-button = false\nshortcut-labels = 'icons'\n\
                    shortcuts = ['Paste', 'Undo', 'esc']";
    let _bar = Bar::start(&mut rig, settings);
    let is_there = |rig: &mut Rig| rig.color_at(20, HEIGHT - 22) != BACKGROUND;
    let (app, terminal) = rig.open_app_and_terminal(dir.path());
    // Each is 44 wide, with 8 between them.
    let [paste, undo, escape] = [36.0, 88.0, 140.0].map(|x| (x, ON_BAR));
    rig.until("the shortcuts", is_there);
    rig.settle();
    let send = |rig: &mut Rig, client: &Client, pill: (f64, f64)| {
        rig.tap(pill);
        rig.settle();
        std::mem::take(&mut client.log.lock().unwrap().keys)
    };
    let paste_in_terminal = ["0 +29", "4 +42", "5 +47", "5 -47", "5 -42", "4 -29"];
    assert_eq!(send(&mut rig, &terminal, paste), paste_in_terminal);
    assert_eq!(send(&mut rig, &terminal, undo), Vec::<String>::new());
    // It shows that a finger is on it.
    let on_pill = |rig: &mut Rig| rig.color_at(20, HEIGHT - 22);
    let at_rest = on_pill(&mut rig);
    rig.down(0, paste.0, paste.1);
    rig.until("another color", |rig| on_pill(rig) != at_rest);
    rig.up(0);
    rig.until("the same color again", |rig| on_pill(rig) == at_rest);
    rig.settle();
    terminal.log.lock().unwrap().keys.clear();
    let escaped = ["0 +1", "0 -1"];
    assert_eq!(send(&mut rig, &terminal, escape), escaped);

    // A slide can begin there, and sends nothing.
    rig.down(0, paste.0, paste.1);
    rig.slide(paste, (paste.0 + 60.0, paste.1));
    rig.slide((paste.0 + 60.0, paste.1), (paste.0 - 20.0, paste.1));
    rig.up(0);
    rig.until("the app", |rig| app.focused() && !rig.app.is_moving());
    rig.wait(Duration::from_millis(1500));
    assert_eq!(
        send(&mut rig, &terminal, (300.0, 100.0)),
        Vec::<String>::new()
    );
    let own = ["0 +29", "4 +47", "4 -47", "4 -29"];
    assert_eq!(send(&mut rig, &app, paste), own);

    // Home has nothing to send them to.
    rig.command(Command::Action(ActionKind::FocusRight));
    rig.command(Command::Action(ActionKind::FocusRight));
    rig.until("only the bar", |rig| !is_there(rig));
}

#[test]
fn windows_have_the_menu_of_their_tray_icon() {
    let bus = pretend::Bus::new();
    let mut rig = Rig::new(1);
    // With a clock, the bar could change at any time.
    let settings = "mode = 'desktop'\nclock = false\nshortcuts = []";
    let _bar = Bar::with_tray(&mut rig, settings, Some(&bus));
    let app = pretend::App::start(&bus);
    let red = rig.open(RED);
    let bare = rig.pixels();
    app.sign_up();
    // Its dot. The app wants to be looked at, and has the same process as the window.
    rig.until("the dot", |rig| rig.pixels() != bare);

    let on_piece = (300.0, ON_BAR);
    let elsewhere = (300.0, 100.0);
    rig.mouse_to(elsewhere.0, elsewhere.1);
    let bar = |rig: &mut Rig| rig.pixels().split_off(((HEIGHT - 44) * WIDTH) as usize);
    // It has grown for the new window by then.
    rig.wait(Duration::from_millis(500));
    let plain = bar(&mut rig);
    let has_menu = |rig: &mut Rig| {
        // There is only the window and the mouse otherwise.
        let row = rig.row_at(330);
        row.iter().filter(|color| **color != RED).count() > 100
    };
    let open = |rig: &mut Rig| {
        rig.mouse_to(on_piece.0, on_piece.1);
        rig.button(0x111, ButtonState::Pressed);
        rig.button(0x111, ButtonState::Released);
        rig.until("the menu", has_menu);
    };
    open(&mut rig);
    // Somewhere else, it goes away and nothing else happens.
    rig.mouse_to(20.0, 100.0);
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("no menu", |rig| !has_menu(rig));
    rig.mouse_to(elsewhere.0, elsewhere.1);
    rig.until("the bar as before", |rig| bar(rig) == plain);

    // From the bottom: a gap, "Close window", "Pin tray icon to bar", a line and "Quit".
    let quit = ON_BAR - 124.0;
    open(&mut rig);
    rig.mouse_to(on_piece.0, quit);
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("the click", |_| app.events() == ["clicked 7"]);
    rig.until("no menu", |rig| !has_menu(rig));
    assert!(red.focused());

    // Without the app there is still something to do.
    rig.mouse_to(elsewhere.0, elsewhere.1);
    rig.until("the bar as before", |rig| bar(rig) == plain);
    app.quit();
    open(&mut rig);
    rig.mouse_to(on_piece.0, ON_BAR - 45.0);
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("it to close", |_| {
        red.events().contains(&"close".to_string())
    });
}

#[test]
fn a_piece_fills_with_the_progress_of_its_app() {
    let bus = pretend::Bus::new();
    let mut rig = Rig::new(1);
    let settings = "mode = 'desktop'\nclock = false\nshortcuts = []";
    let bar = Bar::with_tray(&mut rig, settings, Some(&bus));
    let _red = rig.open(RED);
    rig.wait(Duration::from_millis(800));
    // Close to the top of the piece, where there is no name.
    let row = |rig: &mut Rig| rig.row_at(HEIGHT - 5 - 34 + 3);
    let plain = row(&mut rig);
    // How many pixels differ, and the last of them.
    let filled = |rig: &mut Rig| {
        let now = row(rig);
        let mut differ = (0..now.len()).filter(|x| now[*x] != plain[*x]);
        (differ.clone().count(), differ.next_back().unwrap_or(0))
    };
    let app = bus.connect();
    let tell = |progress: f64, is_visible: bool| {
        let properties = HashMap::from([
            ("progress", zbus::zvariant::Value::from(progress)),
            ("progress-visible", is_visible.into()),
        ]);
        let body = ("application://example.desktop", properties);
        let interface = "com.canonical.Unity.LauncherEntry";
        let sent = app.emit_signal(None::<&str>, "/example", interface, "Update", &body);
        zbus::block_on(sent).unwrap();
    };
    // It may not listen yet.
    rig.until("some of it", |rig| {
        tell(0.3, true);
        filled(rig).0 > 20
    });
    let (some, end) = filled(&mut rig);
    tell(0.6, true);
    rig.until("more of it", |rig| filled(rig).0 > some * 3 / 2);
    assert!(filled(&mut rig).1 > end);
    tell(0.6, false);
    rig.until("nothing", |rig| filled(rig).0 == 0);

    // The settings can turn it off at once, and on again.
    tell(0.6, true);
    rig.until("it again", |rig| filled(rig).0 > some);
    let path = bar._dir.path().join("config.toml");
    let off = format!("tray = false\nnotifications = false\nsearch = false\n{settings}");
    std::fs::write(&path, format!("{off}\nprogress = false")).unwrap();
    rig.until("nothing", |rig| filled(rig).0 == 0);
    std::fs::write(&path, off).unwrap();
    rig.until("it again", |rig| {
        tell(0.6, true);
        filled(rig).0 > some
    });
    // An app that ends does not say that it is done.
    drop(app);
    rig.until("nothing", |rig| filled(rig).0 == 0);
}

#[test]
fn tray_icons_can_be_pinned_to_the_bar() {
    let bus = pretend::Bus::new();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pinned");
    let mut rig = Rig::new(1);
    rig.app.config.on_screen_keyboard.clear();
    let sources = tap_shell::Sources {
        tray: Some(file.clone()),
        ..Bar::sources(Some(&bus))
    };
    let _bar = Bar::with_sources(&mut rig, "search = false\nshortcuts = []", sources);
    let app = pretend::App::start(&bus);
    let _red = rig.open(RED);
    let bare = rig.pixels();
    app.sign_up();
    rig.until("the dot", |rig| rig.pixels() != bare);
    let has_menu = |rig: &mut Rig| {
        let row = rig.row_at(330);
        row.iter().filter(|color| **color != RED).count() > 100
    };
    let icon = |rig: &mut Rig| {
        let row = rig.row_at(ON_BAR as i32);
        row[WIDTH as usize - 14 - 40..WIDTH as usize - 14].to_vec()
    };
    let empty = icon(&mut rig);

    // Pin it from the menu of its window, below "Quit" and a line.
    rig.open_previews();
    let row = rig.row_at(PREVIEWS);
    let right = row.iter().rposition(|color| *color == RED).unwrap() as f64;
    let whole = row.iter().filter(|color| **color == RED).count();
    rig.tap((right - 12.0, 373.0));
    rig.until("the menu", |rig| {
        let row = rig.row_at(PREVIEWS);
        (1..whole).contains(&row.iter().filter(|color| **color == RED).count())
    });
    rig.tap((190.0, 356.0 - 8.0 - 46.0 - 23.0));
    rig.until("large windows", |rig| rig.app.shrunk().is_none());
    rig.until("the icon", |rig| icon(rig) != empty);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "example\n");
    rig.wait(Duration::from_millis(500));

    // A tap is a click, and holding opens its menu instead of the previews.
    let on_icon = (WIDTH as f64 - 36.0, ON_BAR);
    rig.tap(on_icon);
    rig.until("the click", |_| app.events() == ["activate"]);
    rig.down(0, on_icon.0, on_icon.1);
    rig.until("the menu", has_menu);
    rig.wait(Duration::from_millis(300));
    rig.up(0);
    rig.wait(Duration::from_millis(100));
    assert!(has_menu(&mut rig) && rig.app.shrunk().is_none());
    // "Unpin" is the last one there.
    rig.tap((WIDTH as f64 - 60.0, 356.0 - 8.0 - 23.0));
    rig.until("no icon", |rig| icon(rig) == empty);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
    assert_eq!(app.events(), ["activate"]);
}

/// The colors of the bar's right end, where the clock is.
fn clock(rig: &mut Rig) -> Vec<u32> {
    let row = rig.row_at(ON_BAR as i32);
    row[WIDTH as usize - 80..].to_vec()
}

#[test]
fn the_control_panel_comes_down_with_a_finger() {
    let bus = pretend::Bus::new();
    let (radio, _services) = pretend::radio::Radio::start(&bus);
    let app = pretend::App::start(&bus);
    let dir = tempfile::tempdir().unwrap();
    let light = dir.path().join("panel");
    std::fs::create_dir(&light).unwrap();
    std::fs::write(light.join("max_brightness"), "100").unwrap();
    std::fs::write(light.join("brightness"), "25").unwrap();
    let mut rig = Rig::new(1);
    // Everything has to fit on this small screen.
    rig.app.config.on_screen_keyboard.clear();
    let sources = tap_shell::Sources {
        backlights: dir.path().into(),
        ..Bar::sources(Some(&bus))
    };
    let _bar = Bar::with_sources(&mut rig, "search = false\nnotifications = false", sources);
    app.sign_up();
    let bare = rig.pixels();
    // Rows with something of the panel on them. Everything beside it is darker.
    let height = |rig: &mut Rig| {
        let pixels = rig.pixels();
        let is_light = |y: &i32| pixels[(y * WIDTH + 300) as usize] > BACKGROUND;
        (0..HEIGHT - 44).filter(is_light).count()
    };

    // It stays with the finger, and goes back up without a push.
    rig.down(0, 300.0, 2.0);
    rig.slide((300.0, 2.0), (300.0, 112.0));
    rig.until("part of it", |rig| (80..105).contains(&height(rig)));
    rig.wait(Duration::from_millis(200));
    let now = height(&mut rig);
    assert!((80..105).contains(&now), "{now}");
    rig.time += Duration::from_millis(500);
    rig.up(0);
    rig.until("nothing", |rig| rig.pixels() == bare);

    let open = |rig: &mut Rig| {
        rig.down(0, 300.0, 2.0);
        rig.slide((300.0, 2.0), (300.0, 200.0));
        rig.up(0);
        rig.until("all of it", |rig| height(rig) > 330);
        rig.until_still();
    };
    open(&mut rig);
    rig.tap((200.0, 182.0));
    rig.until("Wi-Fi", |_| *radio.wifi.lock().unwrap());
    rig.tap((400.0, 182.0));
    rig.until("Bluetooth", |_| *radio.bluetooth.lock().unwrap());
    rig.tap((200.0, 182.0));
    rig.until("no Wi-Fi", |_| !*radio.wifi.lock().unwrap());
    let brightness = || std::fs::read_to_string(light.join("brightness")).unwrap();
    rig.down(0, 150.0, 118.0);
    rig.slide((150.0, 118.0), (510.0, 118.0));
    rig.until("a bright screen", |_| brightness() == "100");
    rig.slide((510.0, 118.0), (300.0, 118.0));
    rig.up(0);
    rig.until("half of that", |_| brightness() == "25");
    rig.tap((400.0, 252.0));
    rig.until("the rotation lock", |rig| rig.app.is_rotation_locked());
    // Bluetooth is on, and Wi-Fi is not.
    let airplane = (200.0, 252.0);
    rig.tap(airplane);
    rig.until("silence", |_| !*radio.bluetooth.lock().unwrap());
    rig.tap(airplane);
    rig.until("Bluetooth again", |_| *radio.bluetooth.lock().unwrap());
    assert!(!*radio.wifi.lock().unwrap());

    // Its app has no window, so this is the place for its icon.
    let icon = (121.0, 354.0);
    rig.down(0, icon.0, icon.1);
    rig.wait(Duration::from_millis(800));
    rig.up(0);
    // There is more room for the menu above it. "Pin tray icon to bar" is the last entry.
    rig.wait(Duration::from_millis(300));
    rig.tap((icon.0, 326.0 - 6.0 - 8.0 - 46.0 - 9.0 - 23.0));
    rig.until("the click", |_| app.events() == ["clicked 7"]);
    rig.until("nothing", |rig| rig.pixels() == bare);
    open(&mut rig);
    // Clicks and the wheel leave the panel open.
    let all = height(&mut rig);
    rig.tap(icon);
    rig.until("the app", |_| app.events().last().unwrap() == "activate");
    rig.mouse_to(icon.0, icon.1);
    let turn = AxisFrame::new(0)
        .source(AxisSource::Wheel)
        .value(Axis::Vertical, -15.0);
    let pointer = rig.app.pointer.clone();
    pointer.axis(&mut rig.app, turn);
    pointer.frame(&mut rig.app);
    let turned = "scroll 120 vertical";
    rig.until("the wheel", |_| app.events().last().unwrap() == turned);
    rig.button(0x112, ButtonState::Pressed);
    rig.button(0x112, ButtonState::Released);
    let other = "activate other";
    rig.until("the other", |_| app.events().last().unwrap() == other);
    rig.wait(Duration::from_millis(500));
    assert_eq!(height(&mut rig), all);
    // An app that has only a menu refuses the click, which opens that.
    app.only_menu
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let before = rig.pixels();
    rig.tap(icon);
    rig.until("the menu", |rig| rig.pixels() != before);
    rig.wait(Duration::from_millis(300));
    rig.tap((20.0, 200.0));
    rig.wait(Duration::from_millis(300));
    assert_eq!(height(&mut rig), all);
    // It does not stay in front of a window that the app opens.
    app.only_menu
        .store(false, std::sync::atomic::Ordering::Relaxed);
    rig.tap(icon);
    let clicks = |app: &pretend::App| app.events().iter().filter(|it| *it == "activate").count();
    rig.until("the click", |_| clicks(&app) == 2);
    let red = rig.open(RED);
    rig.until("only the window", |rig| rig.color_at(300, 200) == RED);
    drop(red);
    rig.until("nothing", |rig| {
        rig.color_at(300, 200) == bare[(200 * WIDTH + 300) as usize]
    });

    // A push up closes it, and so does a tap beside it.
    open(&mut rig);
    rig.down(0, 300.0, 168.0);
    rig.slide((300.0, 168.0), (300.0, 40.0));
    rig.up(0);
    rig.until("nothing", |rig| rig.pixels() == bare);
    open(&mut rig);
    rig.tap((20.0, 200.0));
    rig.until("nothing", |rig| rig.pixels() == bare);
    assert!(!*radio.wifi.lock().unwrap());
}

#[test]
fn the_power_button_can_open_a_menu() {
    use tapwm::config::PowerButton;
    let bus = pretend::Bus::new();
    let (calls, _logind) = Logind::start(&bus);
    let has = |what: &str| calls.lock().unwrap().iter().any(|call| call == what);
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    let mut rig = Rig::new(1);
    rig.app.config.lock_on_sleep = false;
    rig.app.config.lock_command = format!("touch {}", locked.display());
    rig.app.config.power_button = PowerButton::PowerMenu;
    tapwm::sleep::watch(&rig.app, Some(bus.address.clone()));
    rig.until("the button", |_| has("block handle-power-key"));
    rig.settle();
    // Without tap-shell, there is none.
    rig.press_power_button();
    rig.until("sleep", |_| has("suspend false"));

    let settings = "tray = false\nnotifications = false\nsearch = false";
    let _bar = Bar::with_sources(&mut rig, settings, Bar::sources(Some(&bus)));
    let _red = rig.open(RED);
    rig.until("the window", |rig| rig.colors() == [RED]);
    rig.wait(Duration::from_millis(500));
    let bare = rig.pixels();
    let open = |rig: &mut Rig| {
        rig.press_power_button();
        rig.until("the menu", |rig| rig.color_at(300, 340) != RED);
        rig.wait(Duration::from_millis(600));
    };
    open(&mut rig);
    rig.press_power_button();
    rig.until("no menu", |rig| rig.pixels() == bare);

    // The rows of the page, from the top.
    let row = |index: f64| (300.0, 80.0 + (index + 0.5) * 56.0);
    open(&mut rig);
    rig.tap(row(0.0));
    rig.until("the lock program", |_| locked.exists());
    rig.until("no menu", |rig| rig.pixels() == bare);

    // A tap is not enough to turn it off.
    open(&mut rig);
    let (x, y) = row(4.0);
    rig.tap((x, y));
    rig.wait(Duration::from_millis(300));
    assert!(!has("power off true"));
    rig.down(0, x, y);
    rig.until("the end", |_| has("power off true"));
    rig.up(0);
    rig.until("no menu", |rig| rig.pixels() == bare);
}

#[test]
fn the_clock_opens_the_control_panel() {
    let mut rig = Rig::new(1);
    let _bar = Bar::start(&mut rig, "mode = 'desktop'\nhours = '24'");
    rig.until("the clock", |rig| {
        clock(rig).iter().any(|color| *color != BACKGROUND)
    });
    rig.wait(Duration::from_millis(200));
    rig.mouse_to(300.0, 100.0);
    rig.wait(Duration::from_millis(50));
    // Without the bar, as the clock can go on to the next minute at any time.
    let above_bar = |rig: &mut Rig| {
        let mut pixels = rig.pixels();
        pixels.truncate(((HEIGHT - 44) * WIDTH) as usize);
        pixels
    };
    let bare = above_bar(&mut rig);
    let at_clock = (WIDTH as f64 - 30.0, ON_BAR);
    let click = |rig: &mut Rig| {
        rig.mouse_to(at_clock.0, at_clock.1);
        rig.mouse_button(ButtonState::Pressed);
        rig.mouse_button(ButtonState::Released);
        rig.mouse_to(300.0, 100.0);
    };
    let is_open = |rig: &mut Rig| rig.color_at(WIDTH - 100, 300) != BACKGROUND;
    for _ in 0..2 {
        click(&mut rig);
        rig.until("the panel", is_open);
        // It is over the rest, so this is a click beside it.
        rig.wait(Duration::from_millis(100));
        click(&mut rig);
        rig.until("no panel", |rig| above_bar(rig) == bare);
    }
    rig.command(Command::Action(ActionKind::ControlPanel));
    rig.until("the panel", is_open);
    rig.command(Command::Action(ActionKind::ControlPanel));
    rig.until("no panel", |rig| above_bar(rig) == bare);
}

#[test]
fn notifications_come_out_of_the_bar() {
    let bus = pretend::Bus::new();
    let mut rig = Rig::new(1);
    let _bar = Bar::with_tray(&mut rig, "search = false", Some(&bus));
    let mut app = pretend::Sender::new(&bus);
    let red = rig.open(RED);
    let hint = |name: &'static str, value: zbus::zvariant::Value<'static>| [(name, value)].into();
    // Everything above the bar.
    let has_bubble = |rig: &mut Rig| rig.windows_at(330) != [RED] || rig.row_at(330)[300] != RED;

    // A tap on it is a tap on what the app wants.
    let first = app.say("One", &["default", "Open"], Default::default());
    rig.until("the bubble", has_bubble);
    rig.wait(Duration::from_millis(500));
    rig.tap((300.0, 330.0));
    rig.until("no bubble", |rig| !has_bubble(rig));
    assert_eq!(
        app.hear(),
        ("ActionInvoked".into(), first, "default".into())
    );
    assert_eq!(app.hear(), ("NotificationClosed".into(), first, "2".into()));

    // From elsewhere, it brings its window, which has a dot until then.
    rig.command(Command::Action(ActionKind::FocusRight));
    rig.until("the empty screen", |rig| {
        rig.colors() == [BACKGROUND] && !rig.app.is_moving()
    });
    let bar = |rig: &mut Rig| rig.pixels().split_off(((HEIGHT - 44) * WIDTH) as usize);
    rig.wait(Duration::from_millis(300));
    let plain = bar(&mut rig);
    let is_shown = |rig: &mut Rig| rig.row_at(330).iter().any(|c| *c != BACKGROUND);
    app.say("Two", &["yes", "Yes"], Default::default());
    rig.until("the bubble", is_shown);
    rig.until("the dot", |rig| bar(rig) != plain);
    rig.wait(Duration::from_millis(500));
    // Pushed aside, it is still in the panel.
    rig.down(0, 250.0, 320.0);
    rig.slide((250.0, 320.0), (400.0, 320.0));
    rig.up(0);
    rig.until("no bubble", |rig| !is_shown(rig));
    assert!(bar(&mut rig) != plain);
    let open = |rig: &mut Rig| {
        rig.down(0, 300.0, 2.0);
        rig.slide((300.0, 2.0), (300.0, 200.0));
        rig.up(0);
        rig.wait(Duration::from_millis(900));
    };
    open(&mut rig);
    // Below the time, two rows of switches and the heading.
    let first_line = (300.0, 94.0 + 2.0 * 70.0 + 34.0 + 33.0);
    rig.tap(first_line);
    rig.until("the window", |rig| rig.colors() == [RED] && red.focused());
    assert_eq!(app.hear().0, "NotificationClosed");

    // The app can take it back.
    let third = app.say("Three", &[], Default::default());
    rig.until("the bubble", has_bubble);
    app.call("CloseNotification", &third);
    rig.until("no bubble", |rig| !has_bubble(rig));
    assert_eq!(app.hear(), ("NotificationClosed".into(), third, "3".into()));

    // Only what is critical disturbs.
    open(&mut rig);
    rig.tap((200.0, 110.0));
    rig.tap((20.0, 200.0));
    rig.until("no panel", |rig| rig.colors() == [RED]);
    app.say("Four", &[], Default::default());
    rig.wait(Duration::from_millis(500));
    assert!(!has_bubble(&mut rig));
    app.say("Five", &[], hint("urgency", 2_u8.into()));
    rig.until("the bubble", has_bubble);
}

/// Apps to start, each of which makes a file with its name in this directory.
fn some_apps(dir: &Path, names: &[&str]) -> tap_shell::Sources {
    std::fs::create_dir_all(dir.join("applications")).unwrap();
    for name in names {
        let exec = format!("touch {}/{name}", dir.display());
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n");
        std::fs::write(dir.join(format!("applications/{name}.desktop")), text).unwrap();
    }
    tap_shell::Sources {
        apps: tapdraw::Library::of(vec![dir.into()]),
        recent: Some(dir.join("recent")),
        pinned: Some(dir.join("pinned.toml")),
        home: Some(dir.join("home.toml")),
        weather: None,
        ..Bar::sources(None)
    }
}

/// Without what would look for the real ones.
const ONLY_SEARCH: &str = "tray = false\nnotifications = false";

/// The second app in the list over the windows.
const SECOND_APP: (f64, f64) = (300.0, 230.0);

/// On Home, while nothing is pinned: the second app, the button to search, and where the fan
/// starts.
const SECOND_ON_HOME: (f64, f64) = (148.0, 250.0);

const TO_SEARCH: (f64, f64) = (480.0, 34.0);

impl Rig {
    fn press(&mut self, code: u32) {
        for state in [KeyState::Pressed, KeyState::Released] {
            self.app.key(Keycode::new(code + 8), state, 0);
        }
    }

    /// Wait until an app has started, and forget about it.
    fn until_started(&mut self, dir: &Path, name: &str) {
        self.until(name, |_| dir.join(name).exists());
        std::fs::remove_file(dir.join(name)).unwrap();
    }
}

#[test]
fn the_empty_screen_has_apps_to_start() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let (config, shown) = (dir.path().join("config"), dir.path().join("shown"));
    let command = format!("on-screen-keyboard = 'touch {}'", shown.display());
    std::fs::write(&config, command).unwrap();
    rig.app.watch_config(config);
    let sources = some_apps(dir.path(), &["Alpha", "Beta", "Gamma"]);
    let _bar = Bar::with_sources(&mut rig, ONLY_SEARCH, sources);
    let has_list = |rig: &mut Rig| rig.color_at(300, 300) != BACKGROUND;
    rig.until("the list", has_list);
    rig.wait(Duration::from_millis(200));
    rig.tap(SECOND_ON_HOME);
    rig.until_started(dir.path(), "Beta");
    // It is noted right after the start, which can be later than the app is done.
    let recent = || {
        let text = std::fs::read_to_string(dir.path().join("recent")).unwrap_or_default();
        let name = |line: &str| line.split('\t').next().unwrap_or_default().to_string();
        text.lines().map(name).collect::<Vec<_>>()
    };
    rig.until("the note", |_| recent() == ["Beta"]);

    // There is nothing else that wants the keys. G and Enter.
    rig.until("the keyboard", |rig| {
        rig.app.keyboard.current_focus().is_some()
    });
    rig.wait(Duration::from_millis(200));
    rig.press(34);
    rig.press(28);
    rig.until_started(dir.path(), "Gamma");
    rig.until("the note", |_| recent() == ["Gamma", "Beta"]);
    // Without a keyboard, there is one on the screen for the search.
    assert!(!shown.exists());
    rig.wait(Duration::from_millis(200));
    rig.tap(TO_SEARCH);
    rig.until("the on-screen keyboard", |_| shown.exists());
    // The list and the field make way for that.
    let above = |rig: &mut Rig| rig.color_at(300, HEIGHT - 44 - 120 - 40);
    let keys = Client::start_as(&rig.app, BLUE, Kind::Keys);
    rig.until("the keys", |rig| rig.color_at(300, 300) == BLUE);
    rig.until("the field above them", |rig| above(rig) != BACKGROUND);
    drop(keys);
    rig.until("the keys to go", |rig| rig.color_at(300, 300) != BLUE);

    // It goes along with the windows, also under a finger.
    let red = rig.open(RED);
    rig.until("the window", |rig| rig.colors() == [RED] && red.focused());
    rig.wait(Duration::from_millis(300));
    rig.command(Command::Action(ActionKind::FocusRight));
    rig.until("the list", |rig| has_list(rig) && !rig.app.is_moving());
    rig.wait(Duration::from_millis(300));
    rig.down(0, 200.0, 230.0);
    rig.slide((200.0, 230.0), (400.0, 230.0));
    rig.until("part of the window", |rig| rig.color_at(60, 100) == RED);
    assert!(rig.color_at(500, 100) != RED);
    rig.slide((400.0, 230.0), (560.0, 230.0));
    rig.up(0);
    rig.until("the window", |rig| rig.colors() == [RED] && red.focused());
    assert!(!dir.path().join("Alpha").exists());
}

#[test]
fn home_keeps_up_with_the_windows() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let sources = some_apps(dir.path(), &["Alpha", "Beta", "Gamma"]);
    let _bar = Bar::with_sources(&mut rig, ONLY_SEARCH, sources);
    let red = rig.open(RED);
    // It gets ready while nobody sees it.
    rig.wait(Duration::from_millis(500));
    rig.animate("[animations.slide]\nenabled = true");
    for command in [
        Command::Action(ActionKind::FocusRight),
        Command::Action(ActionKind::FocusLeft),
    ] {
        rig.command(command);
        let mut frames = 0;
        while rig.app.is_moving() {
            let position = rig.app.monitor.strip.position();
            rig.step();
            if rig.app.monitor.strip.position() == position {
                continue;
            }
            let row = rig.row_at(200);
            let window = row.iter().rposition(|color| *color == RED);
            let home = row.iter().position(|c| *c != RED && *c != BACKGROUND);
            if let Some(window) = window.filter(|window| window + 40 < row.len()) {
                // Its lists begin 12 pixels from the edge of its page.
                let gap = home.expect("Home to be there at once") - window;
                assert!((11..=15).contains(&gap), "{gap} at {position}");
                frames += 1;
            }
        }
        assert!(frames > 2);
    }
    // Keys go to the window again.
    rig.until("focus", |_| red.focused());
}

#[test]
fn home_makes_way_for_the_search() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let sources = some_apps(dir.path(), &["Alpha", "Beta", "Gamma"]);
    let settings = format!("{ONLY_SEARCH}\nmode = 'desktop'\nclock = false");
    let _bar = Bar::with_sources(&mut rig, &settings, sources);
    // Where the fan starts, or else the field.
    let below = |rig: &mut Rig| {
        let rows = rig.pixels();
        let from = (HEIGHT - 44 - 12 - 60) * WIDTH;
        rows[from as usize..(from + 60 * WIDTH) as usize].to_vec()
    };
    rig.until("the keyboard", |rig| {
        rig.app.keyboard.current_focus().is_some()
    });
    rig.wait(Duration::from_millis(300));
    rig.mouse_to(300.0, 20.0);
    rig.wait(Duration::from_millis(100));
    let before = below(&mut rig);
    let click = |rig: &mut Rig| {
        rig.mouse_to(TO_SEARCH.0, TO_SEARCH.1);
        rig.mouse_button(ButtonState::Pressed);
        rig.mouse_button(ButtonState::Released);
        rig.mouse_to(300.0, 20.0);
    };
    click(&mut rig);
    rig.until("the field", |rig| below(rig) != before);
    rig.wait(Duration::from_millis(200));
    rig.press(34);
    rig.press(28);
    rig.until_started(dir.path(), "Gamma");
    rig.until("Home", |rig| below(rig) == before);
    // Escape leads back as well.
    rig.wait(Duration::from_millis(200));
    click(&mut rig);
    rig.until("the field", |rig| below(rig) != before);
    rig.press(1);
    rig.until("Home", |rig| below(rig) == before);
}

#[test]
fn two_apps_open_side_by_side() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let sources = some_apps(dir.path(), &["Alpha", "Beta", "Gamma"]);
    let pinned = dir.path().join("pinned.toml");
    std::fs::write(&pinned, "[[pin]]\npair = ['Alpha', 'Beta']\n").unwrap();
    let _bar = Bar::with_sources(&mut rig, ONLY_SEARCH, sources);
    let is_home = |rig: &mut Rig| rig.color_at(300, 300) != BACKGROUND;
    rig.until("Home", is_home);
    rig.wait(Duration::from_millis(300));
    rig.tap((100.0, 150.0));
    rig.until_started(dir.path(), "Alpha");
    rig.until_started(dir.path(), "Beta");
    // Whichever is faster, the first one is on the left.
    let _beta = Client::start_as(&rig.app, RED, Kind::Of("Beta"));
    rig.until("Beta", |rig| rig.windows_at(100) == [RED]);
    rig.wait(Duration::from_millis(200));
    let alpha = Client::start_as(&rig.app, GREEN, Kind::Of("Alpha"));
    let are_together = |rig: &mut Rig| {
        !rig.app.is_moving()
            && rig.windows_at(100) == [GREEN, RED]
            && rig.app.monitor.strip.pages().len() == 1
    };
    rig.until("both", are_together);

    // From Home, they only come back.
    rig.wait(Duration::from_millis(300));
    rig.command(Command::Action(ActionKind::FocusRight));
    rig.command(Command::Action(ActionKind::FocusRight));
    rig.until("Home", |rig| {
        !rig.app.is_moving() && rig.windows_at(100).is_empty()
    });
    rig.wait(Duration::from_millis(300));
    rig.tap((100.0, 150.0));
    rig.until("both", are_together);
    assert!(!dir.path().join("Alpha").exists() && !dir.path().join("Beta").exists());

    // What was closed is in Recents, which also start it.
    drop(alpha);
    let recent = || std::fs::read_to_string(dir.path().join("recent")).unwrap_or_default();
    rig.until("the note", |_| recent().starts_with("Alpha\t"));
    rig.until("the other", |rig| rig.windows_at(100) == [RED]);
    rig.command(Command::Action(ActionKind::FocusRight));
    rig.until("Home", |rig| {
        !rig.app.is_moving() && rig.windows_at(100).is_empty()
    });
    rig.wait(Duration::from_millis(300));
    rig.tap((480.0, 140.0));
    rig.until_started(dir.path(), "Alpha");

    // The other one is there already, and this one gives its window a name of its own.
    rig.wait(Duration::from_millis(300));
    rig.tap((100.0, 150.0));
    rig.until_started(dir.path(), "Alpha");
    let _alpha = Client::start(&rig.app, GREEN);
    rig.until("both", are_together);
    assert!(!dir.path().join("Beta").exists());
}

#[test]
fn pairs_can_be_pinned_in_the_overview() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let sources = some_apps(dir.path(), &["Alpha", "Beta"]);
    let _bar = Bar::with_sources(&mut rig, ONLY_SEARCH, sources);
    let pinned = || std::fs::read_to_string(dir.path().join("pinned.toml")).unwrap_or_default();
    let mut windows = Vec::new();
    for (color, kind) in [
        (RED, Kind::Of("Alpha")),
        (GREEN, Kind::Of("Beta")),
        (BLUE, Kind::Window),
    ] {
        windows.push(Client::start_as(&rig.app, color, kind));
        rig.until("the window", |rig| rig.windows_at(100) == [color]);
    }
    rig.command(Command::Action(ActionKind::Overview));
    rig.app.monitor.overview.step(-2.0);
    rig.app.monitor.needs_redraw = true;
    rig.settle();
    tap_button(&mut rig, Button::PairWithNext);
    tap_button(&mut rig, Button::PinPair);
    let pin = "[[pin]]\npair = [\"Alpha\", \"Beta\"]\n";
    rig.until("the pin", |_| !pinned().is_empty());
    assert_eq!(pinned(), pin);
    // The button is for the opposite now.
    tap_button(&mut rig, Button::UnpinPair);
    rig.until("no pin", |_| !pinned().contains("Alpha"));
    tap_button(&mut rig, Button::PinPair);
    rig.until("the pin again", |_| pinned().contains("Alpha"));

    // It is still pinned when the overview opens the next time.
    rig.command(Command::Action(ActionKind::Overview));
    rig.settle();
    rig.command(Command::Action(ActionKind::Overview));
    rig.until("the button", |rig| {
        let mut buttons = rig.app.overview_buttons().into_iter();
        buttons.any(|shown| shown.button == Button::UnpinPair)
    });

    // An app that is not installed cannot be pinned.
    tap_button(&mut rig, Button::SplitApart);
    rig.app.move_focus(1);
    rig.settle();
    tap_button(&mut rig, Button::PairWithNext);
    rig.wait(Duration::from_millis(200));
    let buttons = rig.app.overview_buttons();
    assert_eq!(buttons.len(), 1);
    assert_eq!(buttons[0].button, Button::SplitApart);
}

#[test]
fn search_finds_windows_and_apps() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let sources = some_apps(dir.path(), &["Alpha", "Beta", "Gamma"]);
    let _bar = Bar::with_sources(&mut rig, ONLY_SEARCH, sources);
    let red = rig.open(RED);
    let _green = rig.open(GREEN);
    rig.until("the window", |rig| rig.colors() == [GREEN]);
    rig.wait(Duration::from_millis(300));
    let is_open = |rig: &mut Rig| rig.color_at(300, 300) != GREEN;

    let config = dir.path().join("config");
    let settings = "launcher = 'bar'\non-screen-keyboard = 'true'";
    std::fs::write(&config, settings).unwrap();
    rig.app.watch_config(config);

    // From the field over the previews.
    rig.open_previews();
    rig.tap((300.0, 208.0));
    rig.until("the search", |rig| {
        is_open(rig) && rig.app.exclusive_layer().is_some()
    });
    rig.wait(Duration::from_millis(500));
    rig.tap(SECOND_APP);
    rig.until_started(dir.path(), "Beta");
    rig.until("the window", |rig| rig.colors() == [GREEN]);

    // As the launcher of tapwm, which closes with a second time or beside it.
    for close in 0..3 {
        rig.command(Command::Action(ActionKind::Launcher));
        rig.until("the search", is_open);
        rig.wait(Duration::from_millis(200));
        match close {
            0 => rig.command(Command::Action(ActionKind::Launcher)),
            1 => rig.tap((300.0, 20.0)),
            // Escape.
            _ => rig.press(1),
        }
        rig.until("the window", |rig| rig.colors() == [GREEN]);
    }
    // By the title of its window: F, F, 0 and Enter.
    rig.command(Command::Action(ActionKind::Launcher));
    rig.until("the search", is_open);
    rig.until("the keyboard", |rig| rig.app.exclusive_layer().is_some());
    rig.wait(Duration::from_millis(300));
    for code in [33, 33, 11, 28] {
        rig.press(code);
    }
    rig.until("the other window", |rig| {
        rig.colors() == [RED] && red.focused()
    });
}

#[test]
fn each_monitor_has_its_own_bar() {
    let mut rig = Rig::new(1);
    let _bar = Bar::start(&mut rig, "");
    let _red = rig.open(RED);
    let monitor = rig.plug("A");
    let shows = |rig: &mut Rig| {
        let pixels = rig.pixels_of(monitor);
        let edge = (MONITOR.0 * (MONITOR.1 - 44)) as usize;
        pixels[edge..].iter().any(|color| *color != BACKGROUND)
    };
    rig.until("a bar on the monitor", shows);
    let _green = rig.open(GREEN);
    rig.command(Command::Action(ActionKind::MoveToMonitor));
    rig.until("the window to move", |rig| {
        rig.colors_of(monitor) == [GREEN] && rig.colors() == [RED]
    });
    // This one is about the windows of the tablet.
    rig.open_previews();
    rig.until("one picture", |rig| rig.windows_at(PREVIEWS) == [RED]);
    backend::headless::disconnect(&mut rig.app, monitor);
    rig.settle();
}

/// Everything that the settings app can write has to be fine for the program that reads it.
#[test]
fn the_settings_app_only_writes_what_the_programs_accept() {
    use tap_settings::{
        files::{Files, Val, Which},
        gestures::{self, Doing},
        pages::{Kind, FLOATING, ON_BAR, SETTINGS},
        regions::Area,
        shortcuts::{Button, Choice, For, KeysFor, Pad},
    };
    let dir = tempfile::tempdir().unwrap();
    let mut files = Files::new(dir.path());
    let check = |files: &Files, what: &str| {
        let text = |which| {
            let path = files.dir(which).join("config.toml");
            std::fs::read_to_string(path).unwrap_or_default()
        };
        let mut problems = Config::parse(&text(Which::Tapwm)).1;
        problems.extend(tap_shell::config::Config::parse(&text(Which::Shell), "").1);
        problems.extend(tapboard::config::Config::parse(&text(Which::Keyboard)).1);
        assert_eq!(problems, Vec::<String>::new(), "{what}");
    };
    for setting in SETTINGS {
        let values: Vec<Option<Val>> = match setting.kind {
            Kind::Switch => [true, false].map(|on| Some(Val::Bool(on))).into(),
            Kind::Slider { from, to, step, .. } => [from, from + step, to]
                .map(|value| Some(Val::Number(value)))
                .into(),
            Kind::Choice(choices) => choices.iter().map(|(_, value)| value.val()).collect(),
            Kind::Program(programs) => programs
                .iter()
                .map(|program| Some(Val::Text(program.command.into())))
                .collect(),
        };
        for value in values {
            files
                .set(setting.which, setting.key, value.as_ref())
                .unwrap();
            check(&files, &format!("{}: {value:?}", setting.key));
        }
    }
    files.add_region().unwrap();
    let area = Area {
        x: 33.3,
        y: 0.0,
        width: 66.7,
        height: 5.0,
    };
    files.set_region("Region 1", area).unwrap();
    files.rename_region("Region 1", "corner").unwrap();
    let groups = gestures::groups(&[]);
    let anywhere = groups.iter().flat_map(|group| &group.slots);
    let slots = anywhere.map(|(_, slot)| slot.clone());
    for slot in slots.chain(gestures::in_region("corner")) {
        for (action, _) in slot.actions() {
            files
                .set_gesture(&slot, &Doing::Action(action.to_string()))
                .unwrap();
            check(&files, &format!("{slot:?}: {action}"));
        }
    }
    // Every key of the pad, for a gesture, a pill and a shortcut with a name.
    let corner = gestures::in_region("corner").next().unwrap();
    let copy = For::App("emacs".into());
    for button in Pad::new(KeysFor::New, "").buttons {
        let Button::Key(key) = button else { continue };
        let keys = format!("Ctrl+{key}");
        let doing = Doing::Shortcut(keys.clone());
        files.set_gesture(&corner, &doing).unwrap();
        files.add_to_list(Which::Shell, ON_BAR, key).unwrap();
        files.set_keys("Copy", &copy, Choice::Keys(keys)).unwrap();
    }
    for choice in [Choice::Nothing, Choice::Same] {
        files.set_keys("Copy", &For::Terminals, choice).unwrap();
        check(&files, "keys");
    }
    let floating = |files: &Files| {
        let text = std::fs::read_to_string(files.dir(Which::Tapwm).join("config.toml"));
        Config::parse(&text.unwrap()).0.floating_apps
    };
    files
        .add_to_list(FLOATING.which, FLOATING.key, "maps")
        .unwrap();
    assert_eq!(floating(&files), ["maps"]);
    files.remove_region("corner").unwrap();
    check(&files, "no region");
    files.add_to_list(Which::Tapwm, "startup", "mako").unwrap();
    let picture = Val::Text("/a.jpg".into());
    files
        .set(Which::Tapwm, "wallpaper", Some(&picture))
        .unwrap();
    check(&files, "the rest");
    assert_eq!(
        include_str!("../../tap-settings/assets/config.toml"),
        include_str!("../../assets/config.toml"),
        "tap-settings/assets/config.toml is out of date with assets/config.toml"
    );
    assert_eq!(
        include_str!("../../tap-settings/assets/matugen/tapwm.toml"),
        include_str!("../../assets/matugen/tapwm.toml"),
        "tap-settings/assets/matugen/tapwm.toml is out of date with assets/matugen/tapwm.toml"
    );
    assert_eq!(
        include_str!("../../tap-settings/assets/matugen/tapboard.toml"),
        include_str!("../../tapboard/assets/matugen/tapboard.toml"),
        "tap-settings/assets/matugen/tapboard.toml is out of date with tapboard/assets/matugen/tapboard.toml"
    );
}
