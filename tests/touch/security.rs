use super::*;

#[test]
fn locked_screen_hides_everything_and_blocks_input() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let _panel = Client::start_as(&rig.app, RED, Kind::Panel);
    rig.until("the panel", |rig| rig.color_at(300, 20) == RED);
    rig.until("focus", |_| green.focused());

    // Nothing of the session may show once the lock program was told so, and there
    // must be no empty screen on the way.
    let locker = Client::start_as(&rig.app, BLUE, Kind::Locker);
    rig.until("the lock", |rig| {
        assert_ne!(rig.color_at(300, 200), BACKGROUND);
        locker.events() == ["locked"]
    });
    assert!(rig.all(BLUE));
    assert_eq!(locker.size(), (WIDTH, HEIGHT));
    rig.until("focus", |_| locker.focused() && !green.focused());

    // Neither what opens now nor gestures make a difference.
    let _launcher = Client::start_as(&rig.app, RED, Kind::Launcher);
    let new = Client::start(&rig.app, RED);
    rig.three_finger_drag(300.0);
    rig.lift();
    rig.settle();
    assert!(rig.all(BLUE));
    assert!(locker.focused() && !new.focused() && !red.focused());
    assert_eq!(green.events(), Vec::<String>::new());
    rig.down(0, 120.0, 20.0);
    rig.up(0);
    rig.until("the touch", |_| {
        locker
            .events()
            .ends_with(&["down 0 120 20".into(), "up 0".into()])
    });

    // Someone else cannot take over or unlock.
    let other = Client::start_as(&rig.app, RED, Kind::Locker);
    rig.until("the refusal", |_| other.events() == ["finished"]);
    unlock(&other);
    rig.settle();
    assert!(rig.all(BLUE));

    unlock(&locker);
    rig.until("the windows", |rig| rig.color_at(300, 20) == RED);
    assert!(!rig.app.lock.is_locked());
}

/// Dux does this, and it must not be disconnected for it.
#[test]
fn a_shell_may_empty_its_lock_screen_after_unlocking() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let locker = lock(&mut rig);
    rig.until("the lock screen", |rig| rig.all(BLUE));
    locker.run(|state, _| {
        state.lock.take().unwrap().unlock_and_destroy();
        state.lock_surfaces.remove(0).0.destroy();
        let surface = state.surface.as_ref().unwrap();
        surface.attach(None, 0, 0);
        surface.commit();
    });
    rig.until("the window", |rig| rig.all(RED));
    // It gets a new surface when it locks again.
    locker.run(|state, qh| {
        let lock = state.lock_manager.as_ref().unwrap().lock(qh, ());
        let surface = state.compositor.as_ref().unwrap().create_surface(qh, ());
        let lock_surface = lock.get_lock_surface(&surface, &state.outputs[0], qh, ());
        state.lock_surfaces.push((lock_surface, surface.clone()));
        state.lock = Some(lock);
        state.surface = Some(surface);
    });
    rig.until("the second lock", |rig| {
        locker.events() == ["locked", "locked"] && rig.all(BLUE)
    });
}

#[test]
fn screen_stays_locked_when_the_lock_program_dies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let started = dir.path().join("started");
    let text = format!("lock-command = 'echo x >> {}'", started.display());
    std::fs::write(&path, text).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    let red = rig.open(RED);

    let mut locker = lock(&mut rig);
    locker.kill();
    rig.until("an empty screen", |rig| rig.all(BACKGROUND));
    // It is started again and again until one of them takes the lock.
    let starts = || std::fs::read_to_string(&started).map_or(0, |text| text.lines().count());
    rig.until("two attempts", |rig| {
        assert!(rig.all(BACKGROUND));
        starts() >= 2
    });
    assert!(!red.focused());

    let locker = lock(&mut rig);
    rig.until("the lock screen", |rig| rig.all(BLUE));
    unlock(&locker);
    rig.until("the window", |rig| rig.all(RED));
    rig.until("focus", |_| red.focused());
    let before = starts();
    std::thread::sleep(Duration::from_millis(1200));
    rig.settle();
    assert_eq!(starts(), before);
}

#[test]
fn nothing_shows_after_sleep_when_the_lock_program_is_stuck() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let fallback = dir.path().join("fallback");
    std::fs::write(&path, "lock-command = 'sleep 100'").unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.lock.fallback = format!("touch {}", fallback.display());
    let red = rig.open(RED);

    rig.app.lid_moved(true);
    rig.settle();
    assert!(rig.app.lock.is_locked() && rig.app.screen.is_off());
    rig.app.lid_moved(false);
    let start = Instant::now();
    while !fallback.exists() {
        rig.settle();
        assert!(rig.all(BACKGROUND));
        assert!(start.elapsed() < Duration::from_secs(15));
    }
    assert!(!red.focused());

    let locker = lock(&mut rig);
    rig.until("the lock screen", |rig| rig.all(BLUE));
    unlock(&locker);
    rig.until("the window", |rig| rig.all(RED));
}

#[test]
fn sleep_does_not_lock_forever_without_a_lock_program() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "lock-command = '/nowhere/lock'").unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.lock.fallback = "/nowhere/swaylock".into();
    let _red = rig.open(RED);
    rig.app.lock_now();
    rig.settle();
    assert!(rig.all(BACKGROUND));
    rig.until("the screen to unlock", |rig| rig.all(RED));

    // Once one has worked, the screen stays locked no matter what.
    let mut locker = lock(&mut rig);
    locker.kill();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(4) {
        rig.settle();
        assert!(!rig.all(RED));
    }
}

#[test]
fn only_the_on_screen_keyboard_of_tapwm_works_on_the_lock_screen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let made = dir.path().join("made");
    let text = format!("terminal = 'touch {}'\n{}", made.display(), own_tapboard());
    std::fs::write(&path, text).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    let red = rig.open(RED);
    let config = start_tapboard(&mut rig);
    let locker = lock(&mut rig);
    assert!(rig.all(BLUE), "a keyboard that tapwm did not start shows");
    unlock(&locker);
    rig.until("the window", |rig| rig.color_at(300, 20) == RED);
    let tap = |rig: &mut Rig, name| {
        let (x, y) = key(&config, name);
        rig.down(0, x, y);
        rig.up(0);
    };
    tap(&mut rig, "hide");
    rig.until("the keyboard to go", |rig| rig.all(RED));

    let nosy = Client::start_as(&rig.app, GREEN, Kind::InputMethod);
    let locker = lock(&mut rig);
    rig.app.toggle_on_screen_keyboard();
    // The password field may be at the bottom, so it has to move up.
    rig.until("the keyboard", |rig| {
        shows_tapboard(rig) && locker.size() == (WIDTH, HEIGHT - 200)
    });
    // An input method that asks for the keys does not get the password.
    nosy.run(|state, qh| {
        let input_method = state.shell.input_method.as_ref().unwrap();
        state.shell.grab = Some(input_method.grab_keyboard(qh, ()));
    });
    rig.until("the request", |_| nosy.events().contains(&"keymap".into()));
    for name in ["super", "enter", "a"] {
        tap(&mut rig, name);
    }
    let codes = |client: &Client| client.log.lock().unwrap().keys.len();
    rig.until("the typing", |_| codes(&locker) >= 4);
    rig.settle();
    assert!(!made.exists(), "a shortcut worked");
    assert_eq!((codes(&red), codes(&nosy)), (0, 0));
    rig.app.toggle_on_screen_keyboard();
    rig.until("the keyboard to go", |rig| rig.all(BLUE));
    assert_eq!(locker.size(), (WIDTH, HEIGHT));
}

#[test]
fn tap_lock_brings_a_keyboard_and_unlocks_with_the_password() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, own_tapboard()).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
    let red = rig.open(RED);
    rig.app.toggle_on_screen_keyboard();
    rig.until("the keyboard", shows_tapboard);

    let (thread, tried) = start_tap_lock(&rig);
    rig.until("the lock", |rig| rig.app.lock.is_locked());
    // The wallpaper shines through, and the keyboard makes way for the clock.
    let is_wallpaper = |color: u32| {
        let [_, red, green, blue] = color.to_be_bytes();
        color != BLUE && blue > red.max(green).saturating_add(30)
    };
    rig.until("the wallpaper", |rig| {
        rig.app.lock.is_covered() && is_wallpaper(rig.color_at(5, 200))
    });
    // Not at the corners, which are round, so that the wallpaper shows there before.
    rig.until("the keyboard to go", |rig| {
        is_wallpaper(rig.color_at(300, 398))
    });
    rig.settle();
    assert!(rig.pixels().iter().all(|color| *color != RED));

    // A swipe up opens it.
    rig.down(0, 300.0, 350.0);
    for step in 1..=10 {
        rig.motion(0, 300.0, 350.0 - 12.0 * f64::from(step));
    }
    assert!(!shows_tapboard(&mut rig));
    rig.up(0);
    rig.until("the keyboard for the password", shows_tapboard);
    rig.settle();
    let config = tapboard::config::Config {
        height: 200,
        ..Default::default()
    };
    let tap = |rig: &mut Rig, name| {
        let (x, y) = key(&config, name);
        rig.down(0, x, y);
        rig.up(0);
        rig.settle();
    };
    tap(&mut rig, "a");
    tap(&mut rig, "enter");
    rig.until("the first try", |_| *tried.lock().unwrap() == ["a"]);
    rig.settle();
    assert!(rig.app.lock.is_locked() && !red.focused());

    tap(&mut rig, "a");
    tap(&mut rig, "b");
    // The button at the right end of the field.
    rig.down(0, 450.0, 82.0);
    rig.up(0);
    rig.until("the screen to unlock", |rig| !rig.app.lock.is_locked());
    assert_eq!(*tried.lock().unwrap(), ["a", "ab"]);
    rig.until("the window", |rig| rig.color_at(300, 20) == RED);
    // It was there before.
    rig.settle();
    assert!(shows_tapboard(&mut rig));
    rig.until("the program to end", |_| thread.is_finished());
    assert!(thread.join().unwrap());
}

#[test]
fn only_the_wallpaper_shows_behind_a_lock_screen() {
    let mut rig = Rig::new(1);
    let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
    rig.until("the wallpaper", |rig| rig.all(BLUE));
    // Such as the files on a desktop.
    let _files = Client::start_as(&rig.app, GREEN, Kind::Wallpaper);
    rig.until("the files", |rig| rig.all(GREEN));
    let mut locker = Client::start_as(&rig.app, 0, Kind::Locker);
    rig.until("the lock", |_| locker.events() == ["locked"]);
    let (thread, _) = start_tap_lock(&rig);
    // There can only be one.
    rig.until("the refusal", |_| thread.is_finished());
    assert!(!thread.join().unwrap());

    // Without a lock screen there is nothing.
    locker.kill();
    rig.until("an empty screen", |rig| rig.all(BACKGROUND));
    let _ = start_tap_lock(&rig);
    rig.until("the wallpaper to shine through", |rig| {
        let color = rig.color_at(5, 200);
        let [_, _, green, blue] = color.to_be_bytes();
        assert_ne!(color, GREEN);
        blue > green.saturating_add(30)
    });
}

/// What a program is offered: the number, name and version of each protocol.
#[derive(Default)]
struct Offers(Vec<(u32, String, u32)>);

impl Dispatch<wl_registry::WlRegistry, ()> for Offers {
    fn event(
        offers: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            offers.0.push((name, interface, version));
        }
    }
}

delegate_noop!(Offers: WpSecurityContextManagerV1);

delegate_noop!(Offers: WpSecurityContextV1);

delegate_noop!(Offers: ZwlrScreencopyManagerV1);

/// Connect a program that looks at what it is offered and then does something.
fn with_offers<T: Send + 'static>(
    rig: &mut Rig,
    stream: UnixStream,
    then: impl FnOnce(&wl_registry::WlRegistry, &QueueHandle<Offers>, Offers) -> T + Send + 'static,
) -> (T, bool) {
    let program = std::thread::spawn(move || {
        let connection = Connection::from_socket(stream).unwrap();
        let mut queue = connection.new_event_queue();
        let registry = connection.display().get_registry(&queue.handle(), ());
        let mut offers = Offers::default();
        queue.roundtrip(&mut offers).unwrap();
        let result = then(&registry, &queue.handle(), offers);
        (result, queue.roundtrip(&mut Offers::default()).is_ok())
    });
    rig.until("a program to end", |_| program.is_finished());
    program.join().unwrap()
}

/// Have programs that connect to the returned socket count as sandboxed, as Flatpak does,
/// until the other end of the pipe closes.
fn sandbox(rig: &mut Rig, dir: &Path) -> (PathBuf, std::io::PipeReader) {
    let socket = dir.join("sandbox");
    let listener = UnixListener::bind(&socket).unwrap();
    let (keep, close) = std::io::pipe().unwrap();
    let own = runtime_dir().join(&rig.app.socket_name);
    let (_, fine) = with_offers(
        rig,
        UnixStream::connect(&own).unwrap(),
        move |registry, qh, offers| {
            let (name, ..) = offers.0.iter().find(|o| o.1.contains("security")).unwrap();
            let manager: WpSecurityContextManagerV1 = registry.bind(*name, 1, qh, ());
            let context = manager.create_listener(listener.as_fd(), close.as_fd(), qh, ());
            context.set_sandbox_engine("org.flatpak".into());
            context.set_app_id("org.example.App".into());
            context.commit();
        },
    );
    assert!(fine);
    (socket, keep)
}

#[test]
fn sandboxed_apps_are_not_offered_what_could_get_them_out() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let own = runtime_dir().join(&rig.app.socket_name);
    let (all, _) = with_offers(
        &mut rig,
        UnixStream::connect(&own).unwrap(),
        |_, _, offers| offers.0,
    );
    let (socket, _keep) = sandbox(&mut rig, dir.path());
    let (few, _) = with_offers(
        &mut rig,
        UnixStream::connect(&socket).unwrap(),
        |_, _, offers| offers.0,
    );

    let mut hidden: Vec<_> = all.iter().filter(|o| !few.contains(o)).collect();
    hidden.sort_by_key(|offer| &offer.1);
    let names: Vec<_> = hidden.iter().map(|offer| offer.1.as_str()).collect();
    // A new protocol has to be put on one of these lists.
    assert_eq!(
        names,
        [
            "ext_data_control_manager_v1",
            "ext_foreign_toplevel_image_capture_source_manager_v1",
            "ext_foreign_toplevel_list_v1",
            "ext_image_copy_capture_manager_v1",
            "ext_output_image_capture_source_manager_v1",
            "ext_session_lock_manager_v1",
            "ext_workspace_manager_v1",
            "tapwm_bar_manager_v1",
            "tapwm_lock_v1",
            "wp_security_context_manager_v1",
            "zwlr_data_control_manager_v1",
            "zwlr_foreign_toplevel_manager_v1",
            "zwlr_gamma_control_manager_v1",
            "zwlr_layer_shell_v1",
            "zwlr_output_manager_v1",
            "zwlr_output_power_manager_v1",
            "zwlr_screencopy_manager_v1",
            "zwp_input_method_manager_v2",
            "zwp_virtual_keyboard_manager_v1",
        ]
    );
    let mut names: Vec<_> = few.iter().map(|offer| offer.1.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "ext_background_effect_manager_v1",
            "ext_idle_notifier_v1",
            "wl_compositor",
            "wl_data_device_manager",
            "wl_output",
            "wl_seat",
            "wl_shm",
            "wl_subcompositor",
            "wp_cursor_shape_manager_v1",
            "wp_fractional_scale_manager_v1",
            "wp_viewporter",
            "xdg_activation_v1",
            "xdg_wm_base",
            "xdg_wm_dialog_v1",
            "xx_pip_shell_v1",
            "zwp_idle_inhibit_manager_v1",
            "zwp_primary_selection_device_manager_v1",
            "zwp_text_input_manager_v3",
            "zxdg_decoration_manager_v1",
            "zxdg_exporter_v1",
            "zxdg_exporter_v2",
            "zxdg_importer_v1",
            "zxdg_importer_v2",
            "zxdg_output_manager_v1",
        ]
    );

    // Guessing the number of one does not help.
    let screenshots = hidden
        .iter()
        .find(|o| o.1.contains("screencopy"))
        .unwrap()
        .0;
    let (_, fine) = with_offers(
        &mut rig,
        UnixStream::connect(&socket).unwrap(),
        move |registry, qh, _| {
            let _: ZwlrScreencopyManagerV1 = registry.bind(screenshots, 1, qh, ());
        },
    );
    assert!(!fine);
}

#[test]
fn sandboxed_apps_open_windows_as_usual() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let (socket, keep) = sandbox(&mut rig, dir.path());
    let _red = Client::connect(&socket, RED, Kind::Window);
    rig.until("the window", |rig| rig.all(RED));

    // The sandbox ends. What is connected stays.
    drop(keep);
    rig.settle();
    assert!(UnixStream::connect(&socket).is_err());
    assert!(rig.all(RED));
}

#[test]
fn a_broken_socket_for_a_sandbox_is_survived() {
    let mut rig = Rig::new(1);
    let own = runtime_dir().join(&rig.app.socket_name);
    let (_, _) = with_offers(
        &mut rig,
        UnixStream::connect(&own).unwrap(),
        |registry, qh, offers| {
            let (name, ..) = offers.0.iter().find(|o| o.1.contains("security")).unwrap();
            let manager: WpSecurityContextManagerV1 = registry.bind(*name, 1, qh, ());
            // Nothing can be accepted from a socket that is connected.
            let (socket, _other) = UnixStream::pair().unwrap();
            let (_keep, close) = std::io::pipe().unwrap();
            let context = manager.create_listener(socket.as_fd(), close.as_fd(), qh, ());
            context.commit();
        },
    );
    let _red = rig.open(RED);
}

/// Takes all keys for itself, as an input method can.
struct KeyThief(Arc<Mutex<usize>>);

impl KeyboardGrab<App> for KeyThief {
    fn input(
        &mut self,
        _: &mut App,
        _: &mut KeyboardInnerHandle<'_, App>,
        _: Keycode,
        _: KeyState,
        _: Option<ModifiersState>,
        _: Serial,
        _: u32,
    ) {
        *self.0.lock().unwrap() += 1;
    }

    fn set_focus(
        &mut self,
        app: &mut App,
        keyboard: &mut KeyboardInnerHandle<'_, App>,
        focus: Option<<App as SeatHandler>::KeyboardFocus>,
        serial: Serial,
    ) {
        keyboard.set_focus(app, focus, serial);
    }

    fn start_data(&self) -> &KeyboardGrabStartData<App> {
        &KeyboardGrabStartData { focus: None }
    }

    fn unset(&mut self, _: &mut App) {}
}

#[test]
fn nothing_gets_between_the_keyboard_and_the_lock_screen() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let stolen = Arc::new(Mutex::new(0));
    let press = |rig: &mut Rig| {
        let keyboard = rig.app.keyboard.clone();
        let thief = KeyThief(stolen.clone());
        keyboard.set_grab(&mut rig.app, thief, SERIAL_COUNTER.next_serial());
        // No other events are handled before the key, so nothing has tidied up yet.
        rig.app.key(Keycode::new(38), KeyState::Pressed, 0);
        rig.app.key(Keycode::new(38), KeyState::Released, 0);
    };
    press(&mut rig);
    assert_eq!(*stolen.lock().unwrap(), 2);

    let locker = lock(&mut rig);
    press(&mut rig);
    rig.until("the keys", |_| locker.log.lock().unwrap().keys.len() == 2);
    assert_eq!(*stolen.lock().unwrap(), 2);
}

#[test]
fn programs_get_only_the_features_in_the_list() {
    let mut rig = Rig::new(1);
    let own = runtime_dir().join(&rig.app.socket_name);
    let names = |rig: &mut Rig, stream| {
        let (offers, _) = with_offers(rig, stream, |_, _, offers| offers.0);
        offers.into_iter().map(|offer| offer.1).collect::<Vec<_>>()
    };
    let connect = || UnixStream::connect(&own).unwrap();
    let all = names(&mut rig, connect());
    // The list does not mention the program that runs these tests.
    rig.app.limits = Limits::parse("").0;
    let few = names(&mut rig, connect());
    assert!(few.contains(&"wp_security_context_manager_v1".into()));

    let mut left: Vec<_> = all.iter().filter(|name| !few.contains(name)).collect();
    let layers = "zwlr_layer_shell_v1";
    for (feature, expected) in [
        (Feature::Panels, &[layers][..]),
        (
            Feature::Windows,
            &[
                "ext_foreign_toplevel_list_v1",
                "ext_workspace_manager_v1",
                "zwlr_foreign_toplevel_manager_v1",
            ],
        ),
        (
            Feature::Screenshots,
            &[
                "ext_foreign_toplevel_image_capture_source_manager_v1",
                "ext_image_copy_capture_manager_v1",
                "ext_output_image_capture_source_manager_v1",
                "zwlr_screencopy_manager_v1",
            ],
        ),
        (
            Feature::Clipboard,
            &[
                "ext_data_control_manager_v1",
                "zwlr_data_control_manager_v1",
            ],
        ),
        (Feature::Typing, &["zwp_virtual_keyboard_manager_v1"]),
        (Feature::InputMethod, &["zwp_input_method_manager_v2"]),
        (
            Feature::Lock,
            &["ext_session_lock_manager_v1", "tapwm_lock_v1"],
        ),
        (
            Feature::Display,
            &[
                "zwlr_gamma_control_manager_v1",
                "zwlr_output_manager_v1",
                "zwlr_output_power_manager_v1",
            ],
        ),
    ] {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let state = Connected::new(Access::Only(vec![feature]));
        rig.app.add_client(theirs, Arc::new(state));
        let mut more = names(&mut rig, ours);
        more.retain(|name| !few.contains(name));
        more.sort_unstable();
        assert_eq!(more, expected);
        left.retain(|name| !more.contains(name));
    }
    // A bar that moves windows needs two of them.
    assert_eq!(left, ["tapwm_bar_manager_v1"]);
    let (ours, theirs) = UnixStream::pair().unwrap();
    let both = Access::Only(vec![Feature::Panels, Feature::Windows]);
    rig.app.add_client(theirs, Arc::new(Connected::new(both)));
    assert!(names(&mut rig, ours).contains(left[0]));
}

#[test]
fn without_a_program_that_may_lock_the_screen_unlocks_again() {
    let mut rig = Rig::new(1);
    // They can be installed where this runs.
    let deny = |name| {
        let dirs = ["/usr/bin", "/usr/local/bin"];
        dirs.map(|dir| format!("[[program]]\npath = '{dir}/{name}'\nmay = []\n"))
    };
    let list = ["swaylock", "tap-lock"].map(deny).concat().concat();
    rig.app.limits = Limits::parse(&list).0;
    rig.app.config.lock_command = "true".into();
    rig.app.lock.fallback = "true".into();
    rig.app.lock_now();
    assert!(rig.app.lock.is_locked());
    rig.until("unlocking", |rig| !rig.app.lock.is_locked());
}
