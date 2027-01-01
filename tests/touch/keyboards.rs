use super::*;

#[test]
fn tapboard_takes_new_settings_while_it_shows() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("config.toml");
    let mut rig = Rig::new(1);
    let watch = tapboard::config::Watch::new(&settings);
    start_tapboard_watching(&mut rig, Some(watch));
    // It is dark, so the light ones make no difference.
    let text = "[colors]\nbackground = '#201112'\n[light-colors]\nbackground = '#ffffff'";
    std::fs::write(dir.path().join("colors.toml"), text).unwrap();
    rig.until("the new color", |rig| rig.color_at(300, 398) == 0x201112);

    let whole = rig.app.monitors.in_use().output_size().h;
    std::fs::write(&settings, "height = 150\ntheme = 'light'").unwrap();
    rig.until("the new height", |rig| {
        rig.app.monitors.in_use_mut().usable.size.h == whole - 150
    });
    rig.until("the light colors", |rig| rig.color_at(300, 398) == 0xffffff);

    // The left end of a key with nothing written there.
    assert_ne!(rig.color_at(45, 265), 0xffffff);
    std::fs::write(
        &settings,
        "height = 150\ntheme = 'light'\nside-margin = 100",
    )
    .unwrap();
    rig.until("the new margins", |rig| {
        rig.color_at(45, 265) == 0xffffff && rig.color_at(115, 265) != 0xffffff
    });
}

#[test]
fn tapboard_types_into_the_focused_window() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.until("focus", |_| red.focused());
    let config = start_tapboard(&mut rig);
    let tap = |rig: &mut Rig, name| {
        let (x, y) = key(&config, name);
        rig.down(0, x, y);
        rig.up(0);
    };
    for name in ["shift", "a", "1", "space"] {
        tap(&mut rig, name);
    }
    let codes = || red.log.lock().unwrap().keys.clone();
    let typed = ["1 +30", "0 -30", "0 +2", "0 -2", "0 +57", "0 -57"];
    rig.until("the typing", |_| codes().len() == typed.len());
    // The modifiers are noted as they were when the key arrived.
    let got = codes();
    assert_eq!(got[0], typed[0]);
    assert_eq!(got[2..], typed[2..]);

    // Four keys at once are typing, not a gesture.
    for (finger, name) in ["a", "f", "j", "l"].into_iter().enumerate() {
        let (x, y) = key(&config, name);
        rig.down(finger as u32, x, y);
    }
    for finger in 0..4 {
        rig.up(finger);
    }
    rig.until("all four", |_| codes().len() == typed.len() + 8);
    assert_eq!(red.events(), Vec::<String>::new());
    assert!(red.focused());

    // Shift goes away when tapboard hides.
    let modifiers = |client: &Client| client.log.lock().unwrap().modifiers;
    tap(&mut rig, "shift");
    rig.until("Shift", |_| modifiers(&red) == 1);

    // The hide key closes it.
    tap(&mut rig, "hide");
    rig.until("the space back", |rig| {
        rig.app.monitors.in_use_mut().usable.size.h == HEIGHT
    });
    rig.until("Shift to go", |_| modifiers(&red) == 0);
}

#[test]
fn caps_lock_of_the_physical_keyboard_is_not_for_tapboard() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.until("focus", |_| red.focused());
    let config = start_tapboard(&mut rig);
    let tap = |rig: &mut Rig, name| {
        let (x, y) = key(&config, name);
        rig.down(0, x, y);
        rig.up(0);
    };
    let physical = |rig: &mut Rig, code| {
        for state in [KeyState::Pressed, KeyState::Released] {
            rig.app.key(Keycode::new(code), state, 0);
        }
    };
    let modifiers = |client: &Client| client.log.lock().unwrap().modifiers;
    const CAPS_LOCK: u32 = 2;
    physical(&mut rig, 66);
    rig.until("Caps Lock", |_| modifiers(&red) == CAPS_LOCK);
    tap(&mut rig, "a");
    rig.until("the typing", |_| keys(&red).ends_with(&["0 -30".into()]));
    assert!(keys(&red).ends_with(&["0 +30".into(), "0 -30".into()]));

    // Going to another window and back brings it along.
    let green = Client::start(&rig.app, GREEN);
    rig.until("focus", |_| green.focused());
    drop(green);
    rig.until("focus", |_| red.focused() && modifiers(&red) == CAPS_LOCK);
    red.log.lock().unwrap().keys.clear();
    tap(&mut rig, "a");
    rig.until("the typing", |_| keys(&red) == ["0 +30", "0 -30"]);

    // It still works on the keyboard that it is on.
    red.log.lock().unwrap().keys.clear();
    physical(&mut rig, 38);
    rig.until("the physical key", |_| keys(&red) == ["2 +30", "2 -30"]);
}

#[test]
fn caps_lock_does_not_outlast_the_keyboard() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.until("focus", |_| red.focused());
    rig.app.keyboard_added("cover".into());
    rig.app.check_keyboards();
    let modifiers = |client: &Client| client.log.lock().unwrap().modifiers;
    let physical = |rig: &mut Rig, code| {
        for state in [KeyState::Pressed, KeyState::Released] {
            rig.app.key(Keycode::new(code), state, 0);
        }
    };
    physical(&mut rig, 66);
    rig.until("Caps Lock", |_| modifiers(&red) == 2);
    rig.app.keyboard_removed("cover");
    rig.until("Caps Lock to go", |_| modifiers(&red) == 0);
    assert_eq!(rig.app.input.keyboard.led_state().caps, Some(false));

    // It works as before when the keyboard is back.
    rig.app.keyboard_added("cover".into());
    physical(&mut rig, 38);
    rig.until("a", |_| keys(&red).ends_with(&["0 -30".into()]));
    physical(&mut rig, 66);
    rig.until("Caps Lock", |_| modifiers(&red) == 2);
    assert_eq!(rig.app.input.keyboard.led_state().caps, Some(true));
}

#[test]
fn split_tapboard_leaves_the_window_between_its_halves() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.until("focus", |_| red.focused());
    let config = start_tapboard(&mut rig);
    let whole = rig.color_at(300, 398);
    let (x, y) = key(&config, "split");
    rig.down(0, x, y);
    rig.up(0);
    rig.until("the window between the halves", |rig| {
        rig.app.monitors.in_use_mut().usable.size.h == HEIGHT && rig.color_at(300, 398) == RED
    });
    assert_eq!(
        (rig.color_at(200, 398), rig.color_at(400, 398)),
        (whole, whole)
    );

    // Touches there are for the window.
    assert_eq!(red.events(), Vec::<String>::new());
    rig.down(0, 300.0, 350.0);
    rig.up(0);
    rig.until("the touch", |_| !red.events().is_empty());

    // The key is elsewhere now.
    let size = tapboard::layout::Size {
        width: f64::from(WIDTH),
        height: 200.0,
        side_margin: f64::from(config.side_margin),
        half: f64::from(config.split_width),
    };
    let split = config.layouts[0].split_letters.find("split").unwrap();
    let (x, y) = split.area(size).center();
    rig.down(0, x, y + f64::from(HEIGHT) - 200.0);
    rig.up(0);
    rig.until("the whole keyboard", |rig| {
        rig.app.monitors.in_use_mut().usable.size.h == HEIGHT - 200
            && rig.color_at(300, 398) == whole
    });
}

#[test]
fn tapboard_keys_work_as_shortcuts() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.until("focus", |_| green.focused());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let made = dir.path().join("made");
    std::fs::write(&path, format!("terminal = 'touch {}'", made.display())).unwrap();
    rig.app.watch_config(path);
    let config = start_tapboard(&mut rig);
    let tap = |rig: &mut Rig, name| {
        let (x, y) = key(&config, name);
        rig.down(0, x, y);
        rig.up(0);
    };
    for name in ["super", "enter"] {
        tap(&mut rig, name);
    }
    rig.until("the terminal", |_| made.exists());
    for name in ["super", "left"] {
        tap(&mut rig, name);
    }
    rig.until("the other window", |_| red.focused());
    // Without Super, the same key is for the app.
    tap(&mut rig, "enter");
    let codes = |client: &Client| client.log.lock().unwrap().keys.clone();
    rig.until("the typing", |_| codes(&red).len() == 2);
    assert_eq!(codes(&red), ["0 +28", "0 -28"]);
    assert_eq!(codes(&green), Vec::<String>::new());
}

#[test]
fn an_app_can_have_the_shortcuts() {
    const SUPER: u32 = 125;
    const ESCAPE: u32 = 1;
    const LEFT: u32 = 105;
    const PRESSED: [&str; 2] = ["64 +105", "64 -105"];
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.until("focus", |_| green.focused());
    let press = |rig: &mut Rig, code: u32| {
        for (code, state) in [
            (SUPER, KeyState::Pressed),
            (code, KeyState::Pressed),
            (code, KeyState::Released),
            (SUPER, KeyState::Released),
        ] {
            rig.app.key(Keycode::new(code + 8), state, 0);
        }
        rig.settle();
    };
    // Super itself always goes to the app.
    let arrows = |client: &Client| {
        let mut keys = keys(client);
        keys.retain(|key| key.ends_with("105"));
        keys
    };
    green.run(|state, qh| state.take_shortcuts(qh));
    rig.until("the shortcuts", |_| green.events() == ["has shortcuts"]);
    press(&mut rig, LEFT);
    rig.until("the keys", |_| arrows(&green) == PRESSED);
    assert!(green.focused());

    // So do those of the on-screen keyboard.
    let config = start_tapboard(&mut rig);
    for name in ["super", "left"] {
        let (x, y) = key(&config, name);
        rig.down(0, x, y);
        rig.up(0);
    }
    rig.until("the keys", |_| arrows(&green).len() == 4);
    assert!(green.focused());

    // The user can take them back, and the app is told.
    press(&mut rig, ESCAPE);
    rig.until("the end", |_| green.events().len() == 2);
    assert_eq!(green.events()[1], "lost shortcuts");
    press(&mut rig, LEFT);
    rig.until("the other window", |_| red.focused());
    assert_eq!(arrows(&green).len(), 4);
    rig.move_focus(1);
    rig.until("focus", |_| green.focused());
    press(&mut rig, ESCAPE);
    rig.until("the shortcuts", |_| green.events().len() == 3);
    assert_eq!(green.events()[2], "has shortcuts");

    // They are only for that window, which is not told when it loses the keyboard.
    rig.move_focus(-1);
    rig.until("the other window", |_| red.focused());
    press(&mut rig, 106);
    rig.until("focus", |_| green.focused());
    assert_eq!(green.events().len(), 3);

    // The lock screen has none of it.
    let locker = lock(&mut rig);
    assert!(!rig.app.app_has_shortcuts());
    unlock(&locker);
    rig.until("the shortcuts", |rig| rig.app.app_has_shortcuts());

    // Once the app lets go, they are back.
    green.run(|state, _| state.inhibitor.take().unwrap().destroy());
    rig.settle();
    press(&mut rig, LEFT);
    rig.until("the other window", |_| red.focused());
}

#[test]
fn gestures_send_shortcuts_that_suit_the_app() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let gesture = |movement: &str, keys: &str| {
        format!("[[gesture]]\nfingers = 2\n{movement}\nregion = 'r'\nshortcut = '{keys}'\n")
    };
    let settings = [
        "[[region]]\nname = 'r'\nx = 40\ny = 20\nwidth = 60\nheight = 60\n".to_string(),
        gesture("tap = true", "Paste"),
        gesture("swipe = 'up'", "Undo"),
        gesture("swipe = 'down'", "F5"),
    ];
    let path = dir.path().join("config.toml");
    std::fs::write(&path, settings.concat()).unwrap();
    rig.app.watch_config(path);
    let (app, terminal) = rig.open_app_and_terminal(dir.path());
    let typed = |client: &Client| std::mem::take(&mut client.log.lock().unwrap().keys);
    let send = |rig: &mut Rig, client: &Client, dy: f64| {
        for finger in 0..2 {
            rig.down(finger, 350.0 + 40.0 * f64::from(finger), 200.0);
        }
        for step in 1..=10 {
            for finger in 0..2 {
                let y = 200.0 + dy * f64::from(step) / 10.0;
                rig.motion(finger, 350.0 + 40.0 * f64::from(finger), y);
            }
        }
        for finger in 0..2 {
            rig.up(finger);
        }
        rig.settle();
        typed(client)
    };
    let paste_in_terminal = ["0 +29", "4 +42", "5 +47", "5 -47", "5 -42", "4 -29"];
    assert_eq!(send(&mut rig, &terminal, 0.0), paste_in_terminal);
    // Ctrl+Z would stop what runs there.
    assert_eq!(send(&mut rig, &terminal, -100.0), Vec::<String>::new());
    let reload = ["0 +63", "0 -63"];
    assert_eq!(send(&mut rig, &terminal, 100.0), reload);

    rig.command(Command::Action(ActionKind::FocusLeft));
    rig.until("the app", |_| app.focused());
    rig.settle();
    let paste = ["0 +29", "4 +47", "4 -47", "4 -29"];
    assert_eq!(send(&mut rig, &app, 0.0), paste);
    let undo = ["0 +29", "4 +44", "4 -44", "4 -29"];
    assert_eq!(send(&mut rig, &app, -100.0), undo);
    assert_eq!(send(&mut rig, &app, 100.0), reload);
    // No finger got through.
    assert_eq!(app.events(), Vec::<String>::new());
    assert_eq!(terminal.events(), Vec::<String>::new());

    // The keys can be one of tapwm's own.
    rig.command(Command::Shortcut("Super+Right".into()));
    rig.until("the terminal", |_| terminal.focused());

    let _shield = lock(&mut rig);
    typed(&terminal);
    rig.command(Command::Shortcut("Paste".into()));
    rig.settle();
    assert_eq!(typed(&terminal), Vec::<String>::new());
}

/// The box around everything that has another color than the window: left, top, right, bottom.
fn box_of_others(rig: &mut Rig, color: u32) -> Option<(i32, i32, i32, i32)> {
    let pixels = rig.pixels().into_iter().enumerate();
    let others = pixels.filter(|(_, pixel)| *pixel != color);
    others
        .map(|(at, _)| (at as i32 % WIDTH, at as i32 / WIDTH))
        .map(|(x, y)| (x, y, x, y))
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
}

#[test]
fn a_label_at_the_fingers_says_which_shortcut_was_sent() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let gesture = |movement: &str, keys: &str| {
        format!("[[gesture]]\nfingers = 2\n{movement}\nregion = 'r'\nshortcut = '{keys}'\n")
    };
    let settings = [
        "[[region]]\nname = 'r'\nx = 40\ny = 0\nwidth = 60\nheight = 100\n".to_string(),
        gesture("tap = true", "Copy"),
        gesture("swipe = 'down'", "Undo"),
        "[[gesture]]\nfingers = 3\nswipe = 'up'\nshortcut = 'F5'\n".to_string(),
    ];
    let path = dir.path().join("config.toml");
    std::fs::write(&path, settings.concat()).unwrap();
    rig.app.watch_config(path);
    let (_app, terminal) = rig.open_app_and_terminal(dir.path());
    rig.settle();
    let tap = |rig: &mut Rig, x: f64, y: f64| {
        for finger in 0..2 {
            rig.down(finger, x - 20.0 + 40.0 * f64::from(finger), y);
        }
        for finger in 0..2 {
            rig.up(finger);
        }
    };
    let shown = |rig: &mut Rig| {
        rig.until("the label", |rig| box_of_others(rig, GREEN).is_some());
        box_of_others(rig, GREEN).unwrap()
    };

    tap(&mut rig, 400.0, 250.0);
    let (left, top, right, bottom) = shown(&mut rig);
    assert!(((left + right) / 2 - 400).abs() <= 2, "{left} to {right}");
    assert!(top > 100 && bottom < 220, "{top} to {bottom}");
    let lit = (0xe5e5e5, bottom - 3);
    assert_eq!(rig.color_at(400, lit.1), lit.0);
    // Nothing is drawn while it stays, and then it goes away by itself.
    assert!(!rig.is_moving());
    rig.until("the label to go", |rig| rig.all(GREEN));

    // It stays on the screen.
    tap(&mut rig, f64::from(WIDTH) - 25.0, 10.0);
    let (_, top, right, _) = shown(&mut rig);
    assert!(top >= 12 && right < WIDTH - 12, "{top}, {right}");

    // It is there where a swipe ends, in another color if nothing was sent. The one before it
    // goes at once.
    for finger in 0..2 {
        rig.down(finger, 380.0 + 40.0 * f64::from(finger), 150.0);
    }
    for step in 1..=10 {
        for finger in 0..2 {
            let y = 150.0 + 15.0 * f64::from(step);
            rig.motion(finger, 380.0 + 40.0 * f64::from(finger), y);
        }
    }
    terminal.log.lock().unwrap().keys.clear();
    for finger in 0..2 {
        rig.up(finger);
    }
    rig.step();
    let (_, top, _, bottom) = shown(&mut rig);
    assert!(top > 150 && bottom < 270, "{top} to {bottom}");
    assert_eq!(rig.color_at(400, bottom - 3), 0x4c4c4c);
    assert_eq!(terminal.log.lock().unwrap().keys, Vec::<String>::new());

    // The lock screen does not show it.
    let locker = lock(&mut rig);
    assert!(rig.all(BLUE));
    unlock(&locker);
    rig.until("the window", |rig| rig.all(GREEN));

    // On a touchpad, there are no fingers to show it at.
    rig.app.touchpad_begin(TouchpadGesture::Swipe, 3, rig.time);
    for _ in 0..10 {
        rig.app.touchpad_motion((0.0, -30.0).into(), rig.time);
    }
    rig.app.touchpad_end(false, rig.time);
    rig.until("the keys", |_| terminal.log.lock().unwrap().keys.len() == 2);
    rig.settle();
    assert!(rig.all(GREEN));
}

#[test]
fn a_label_says_if_no_app_gets_the_keys() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    rig.settle();
    let mut send = |keys: &str| {
        rig.settle();
        rig.app.send_shortcut(keys)
    };
    let sent = |keys: &str| Outcome::Sent(keys.parse().unwrap());
    assert_eq!(send("Copy"), sent("Ctrl+C"));
    assert_eq!(send("F5"), sent("F5"));
    assert_eq!(send("Ctrl+ß"), Outcome::NoKey);
    // This one opens the overview, where nothing gets keys, but it still works there.
    assert_eq!(send("Super+Tab"), sent("Super+Tab"));
    assert_eq!(send("F5"), Outcome::NoApp);
    assert_eq!(send("Copy"), Outcome::NoApp);
    assert_eq!(send("Super+Tab"), sent("Super+Tab"));
}

#[test]
fn nothing_shows_through_while_tapboard_comes_and_goes() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    // Its first commit reserves space without drawing anything.
    let _keyboard = Client::start_as(&rig.app, GREEN, Kind::SlowPanel);
    let check = |rig: &mut Rig| {
        for y in [20, 60, 250, 390] {
            assert_ne!(rig.color_at(300, y), BACKGROUND, "hole at {y}");
        }
    };
    rig.until("the panel", |rig| {
        check(rig);
        rig.color_at(300, 20) == GREEN
    });
    rig.settle();

    let config = start_tapboard(&mut rig);
    rig.settle();
    let (x, y) = key(&config, "hide");
    rig.down(0, x, y);
    rig.up(0);
    rig.until("the window behind it", |rig| {
        check(rig);
        rig.color_at(300, 390) == RED
    });
}

#[test]
fn tapboard_covers_its_place_until_a_slow_window_fills_it() {
    for animation in [
        "",
        "[animations.on-screen-keyboard]\nenabled = true\nduration = 20",
    ] {
        let mut rig = Rig::new(1);
        rig.animate(animation);
        let red = rig.open(RED);
        let config = start_tapboard(&mut rig);
        rig.until("the window to shrink", |_| red.size().1 == HEIGHT - 200);
        rig.settle();
        red.run(|_, _| std::thread::sleep(Duration::from_millis(90)));
        let (x, y) = key(&config, "hide");
        rig.down(0, x, y);
        rig.up(0);
        rig.until("the window behind it", |rig| {
            for y in [250, 390] {
                assert_ne!(rig.color_at(300, y), BACKGROUND, "hole at {y}");
            }
            rig.color_at(300, 390) == RED
        });
        // tapboard did not wait for the window.
        let overlay = smithay::wayland::shell::wlr_layer::Layer::Overlay;
        assert!(rig.app.monitors.in_use().layers(&[overlay]).is_empty());
    }
}

#[test]
fn typing_leaves_the_launcher_open() {
    let mut rig = Rig::new(1);
    let config = start_tapboard(&mut rig);
    let launcher = Client::start_as(&rig.app, BLUE, Kind::Launcher);
    rig.until("the launcher", |_| launcher.focused());
    let (x, y) = key(&config, "q");
    rig.down(0, x, y);
    rig.up(0);
    rig.until("the typing", |_| {
        launcher.log.lock().unwrap().keys.len() == 2
    });
    assert!(launcher.focused());
    assert_eq!(launcher.events(), Vec::<String>::new());
}

#[test]
fn on_screen_keyboard_runs_while_the_physical_one_is_away() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let pid_file = dir.path().join("pid");
    let command = format!("echo $$ > {}; sleep 100; true", pid_file.display());
    let text = format!("on-screen-keyboard = '{command}'\non-screen-keyboard-auto = true");
    std::fs::write(&path, text).unwrap();
    let running = || {
        let pid = std::fs::read_to_string(&pid_file).unwrap_or_default();
        !pid.trim().is_empty() && Path::new("/proc").join(pid.trim()).exists()
    };

    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.keyboard_added("cover".into());
    rig.app.check_keyboards();
    rig.settle();
    assert!(!pid_file.exists());

    // Reconnecting straight away changes nothing.
    rig.app.keyboard_removed("cover");
    rig.app.keyboard_added("cover".into());
    std::thread::sleep(Duration::from_millis(600));
    rig.settle();
    assert!(!pid_file.exists());

    rig.app.keyboard_removed("cover");
    rig.until("the on-screen keyboard", |_| running());
    rig.app.keyboard_added("cover".into());
    rig.until("it to stop", |_| !running());
    rig.app.keyboard_folded(true);
    rig.until("the on-screen keyboard when folded", |_| running());
    rig.app.toggle_on_screen_keyboard();
    rig.until("it to stop", |_| !running());
}

/// Longer than the on-screen keyboard takes to follow a text field.
fn wait(rig: &mut Rig) {
    std::thread::sleep(Duration::from_millis(600));
    rig.settle();
}

fn tap(rig: &mut Rig) {
    rig.down(0, 300.0, 100.0);
    rig.up(0);
}

/// Say that there is a text field to type in, or none any more.
fn turn(client: &Client, on: bool) {
    client.run(move |state, _| {
        let text = state.shell.text.as_ref().unwrap();
        if on {
            text.enable();
        } else {
            text.disable();
        }
        text.commit();
    });
}

#[test]
fn on_screen_keyboard_comes_with_text_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, own_tapboard()).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path.clone());
    rig.app.keyboard_added("cover".into());
    rig.app.check_keyboards();

    // This has a text field from the start, but there is a keyboard.
    let writer = Client::start_as(&rig.app, RED, Kind::Writer);
    rig.until("focus", |_| writer.focused());
    tap(&mut rig);
    wait(&mut rig);
    assert!(!rig.app.is_on_screen_keyboard_wanted());

    // Taking the keyboard off while there is a text field is not tapping that.
    rig.app.keyboard_removed("cover");
    wait(&mut rig);
    assert!(rig.all(RED));
    tap(&mut rig);
    rig.until("the keyboard", shows_tapboard);
    // Folding it as well changes nothing.
    rig.app.keyboard_folded(true);
    wait(&mut rig);
    assert!(shows_tapboard(&mut rig));
    turn(&writer, false);
    rig.until("it to go", |rig| rig.all(RED));

    // The app chose the field by itself.
    turn(&writer, true);
    wait(&mut rig);
    assert!(rig.all(RED));
    // Dragging over it is not tapping it.
    rig.down(0, 300.0, 100.0);
    rig.motion(0, 300.0, 200.0);
    rig.up(0);
    wait(&mut rig);
    assert!(rig.all(RED));
    // Some apps say nothing new when the field is tapped that is in use already.
    tap(&mut rig);
    rig.until("the keyboard after a tap", shows_tapboard);

    // Another window has no text field, and the gesture works without one.
    let green = rig.open(GREEN);
    rig.until("the keyboard to go", |rig| {
        green.focused() && rig.all(GREEN)
    });
    tap(&mut rig);
    wait(&mut rig);
    assert!(rig.all(GREEN));
    rig.app.toggle_on_screen_keyboard();
    rig.until("the keyboard by hand", shows_tapboard);
    tap(&mut rig);
    wait(&mut rig);
    assert!(shows_tapboard(&mut rig));
    rig.app.toggle_on_screen_keyboard();
    rig.until("it to go by hand", |rig| rig.all(GREEN));

    // A new setting counts at once.
    let set = |value: &str| {
        let text = format!("{}\non-screen-keyboard-auto = {value}", own_tapboard());
        std::fs::write(&path, text).unwrap();
    };
    set("'auto'");
    rig.until("the keyboard for good", shows_tapboard);
    set("'never'");
    rig.until("it to go for good", |rig| rig.all(GREEN));
}

#[test]
fn on_screen_keyboard_can_follow_the_focus() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let text = format!("{}\non-screen-keyboard-auto = 'focus'", own_tapboard());
    std::fs::write(&path, text).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.keyboard_folded(true);
    rig.app.check_keyboards();

    // Nobody touched the screen.
    let writer = Client::start_as(&rig.app, RED, Kind::Writer);
    rig.until("the keyboard", shows_tapboard);
    turn(&writer, false);
    rig.until("it to go", |rig| rig.all(RED));
    turn(&writer, true);
    rig.until("the keyboard again", shows_tapboard);

    // Once it is closed by hand, the app has to be tapped or choose another field.
    rig.app.toggle_on_screen_keyboard();
    rig.until("it to go by hand", |rig| rig.all(RED));
    turn(&writer, true);
    wait(&mut rig);
    assert!(rig.all(RED));
    tap(&mut rig);
    rig.until("the keyboard after a tap", shows_tapboard);
}

#[test]
fn apps_can_say_that_a_text_field_was_tapped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, own_tapboard()).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.keyboard_folded(true);
    rig.app.check_keyboards();
    let ask = |client: &Client| {
        client.run(|state, _| state.shell.text.as_ref().unwrap().show_input_panel());
    };

    let writer = Client::start_as(&rig.app, RED, Kind::AskingWriter);
    rig.until("focus", |_| writer.focused());
    ask(&writer);
    wait(&mut rig);
    assert!(rig.all(RED), "nobody touched it");
    tap(&mut rig);
    turn(&writer, false);
    turn(&writer, true);
    wait(&mut rig);
    assert!(rig.all(RED), "something else was tapped");
    tap(&mut rig);
    ask(&writer);
    rig.until("the keyboard", shows_tapboard);
    turn(&writer, false);
    rig.until("it to go", |rig| rig.all(RED));
}

#[test]
fn cover_that_reconnects_after_sleep_may_be_folded_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let (gone, back) = (dir.path().join("gone"), dir.path().join("back"));
    let text = format!(
        "lock-on-sleep = false
        on-screen-keyboard-auto = false
        keyboard-detached = 'touch {}'
        keyboard-attached = 'touch {}'",
        gone.display(),
        back.display()
    );
    std::fs::write(&path, text).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.keyboard_added("cover".into());
    rig.app.check_keyboards();
    rig.until("the first command", |_| back.exists());
    std::fs::remove_file(&back).unwrap();
    let wake_up = |rig: &mut Rig| {
        // Closing the cover counts as folding it, and it says no more after waking.
        rig.app.keyboard_folded(true);
        rig.app.lid_moved(true);
        std::thread::sleep(Duration::from_millis(600));
        rig.settle();
        rig.app.lid_moved(false);
        rig.app.cover_removed();
        rig.app.keyboard_removed("cover");
        rig.app.keyboard_added("cover".into());
        std::thread::sleep(Duration::from_millis(600));
        rig.settle();
    };
    // Nothing happens until someone does something, and then not if it is on the cover.
    wake_up(&mut rig);
    rig.app.keyboard_used("cover");
    rig.app.check_keyboards();
    rig.down(0, 300.0, 200.0);
    rig.up(0);
    rig.settle();
    assert!(!gone.exists() && !back.exists());
    for proof in ["letter", "touchpad", "unfolded"] {
        wake_up(&mut rig);
        assert!(!gone.exists(), "{proof}");
        rig.down(0, 300.0, 200.0);
        rig.up(0);
        rig.until("the detached command", |_| gone.exists());
        std::thread::sleep(Duration::from_millis(600));
        rig.settle();
        assert!(!back.exists(), "{proof}");
        match proof {
            "letter" => rig.app.keyboard_used("cover"),
            "touchpad" => rig.app.cover_in_use(),
            _ => rig.app.keyboard_folded(false),
        }
        rig.until(proof, |_| back.exists());
        std::fs::remove_file(&gone).unwrap();
        std::fs::remove_file(&back).unwrap();
    }
    // It says so by itself.
    wake_up(&mut rig);
    rig.app.keyboard_folded(true);
    rig.until("the folded cover", |_| gone.exists());
}

#[test]
fn keyboard_that_is_not_there_does_not_hide_a_detached_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let (gone, back) = (dir.path().join("gone"), dir.path().join("back"));
    let text = format!(
        "on-screen-keyboard-auto = false
        keyboard-detached = 'touch {}'
        keyboard-attached = 'touch {}'",
        gone.display(),
        back.display()
    );
    std::fs::write(&path, text).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    rig.app.keyboard_added("built-in".into());
    rig.app.keyboard_added("cover".into());
    rig.app.check_keyboards();
    rig.app.keyboard_removed("cover");
    rig.until("the detached command", |_| gone.exists());
    // It turns out to be real after all.
    std::fs::remove_file(&back).ok();
    rig.app.keyboard_used("built-in");
    rig.until("the attached command", |_| back.exists());

    // Folding it back, and then taking it off, are both noticed.
    for change in ["fold", "remove"] {
        std::fs::remove_file(&gone).unwrap();
        match change {
            "fold" => rig.app.keyboard_folded(true),
            _ => rig.app.keyboard_removed("built-in"),
        }
        rig.until(change, |_| gone.exists());
    }
}

#[test]
fn suggestions_show_next_to_the_text_cursor() {
    let mut rig = Rig::new(1);
    let mut suggestions = Client::start_as(&rig.app, BLUE, Kind::InputMethod);
    rig.settle();
    let writer = Client::start_as(&rig.app, RED, Kind::Writer);
    let shown = |rig: &mut Rig| {
        let pixels = rig.pixels();
        let at = |i: usize| (i as i32 % WIDTH, i as i32 / WIDTH);
        let first = pixels.iter().position(|c| *c == BLUE)?;
        let last = pixels.iter().rposition(|c| *c == BLUE)?;
        Some((at(first), at(last)))
    };
    rig.until("the suggestions", |rig| shown(rig).is_some());
    assert_eq!(shown(&mut rig), Some(((50, 80), (149, 109))));

    // They can be tapped, and the text field keeps the focus.
    rig.down(0, 60.0, 90.0);
    rig.up(0);
    let tapped = ["down 0 10 10".to_string(), "up 0".into()];
    rig.until("the tap", |_| suggestions.events().ends_with(&tapped));
    assert!(writer.focused());

    // No room below or to the right.
    writer.run(|state, _| write_at(state.shell.text.as_ref().unwrap(), 580, 375));
    rig.until("the suggestions to move", |rig| {
        shown(rig) == Some(((500, 345), (599, 374)))
    });

    // Another window has no text field.
    let green = rig.open(GREEN);
    assert_eq!(shown(&mut rig), None);
    drop(green);
    rig.until("the suggestions to return", |rig| shown(rig).is_some());
    suggestions.kill();
    rig.until("the suggestions to go", |rig| rig.all(RED));
}

#[test]
fn input_methods_get_what_is_typed_on_tapboard() {
    let mut rig = Rig::new(1);
    let mut method = Client::start_as(&rig.app, BLUE, Kind::InputMethod);
    rig.settle();
    let writer = Client::start_as(&rig.app, RED, Kind::Writer);
    rig.until("the text field", |rig| rig.pixels().contains(&BLUE));
    let config = start_tapboard(&mut rig);
    let place = |name| key(&config, name);
    let tap = |rig: &mut Rig, name| {
        let (x, y) = place(name);
        rig.down(0, x, y);
        rig.up(0);
    };

    for name in ["shift", "a", "b", "enter"] {
        tap(&mut rig, name);
    }
    rig.until("the typing", |_| keys(&method).len() == 6);
    let typed = keys(&method);
    assert_eq!(typed[0], "1 +30");
    assert_eq!(typed[2..], ["0 +48", "0 -48", "0 +28", "0 -28"]);
    // What the input method passes on does not come back to it.
    rig.until("Enter", |_| keys(&writer).len() == 2);
    rig.settle();
    assert_eq!(keys(&writer), ["0 +28", "0 -28"]);
    assert_eq!(keys(&method).len(), 6);

    // Each keyboard has a keymap of its own.
    let keymaps = |client: &Client| client.events().iter().filter(|e| *e == "keymap").count();
    assert_eq!(keymaps(&method), 2);
    for state in [KeyState::Pressed, KeyState::Released] {
        rig.app.key(Keycode::new(38), state, 0);
    }
    rig.until("the physical key", |_| keys(&method).len() == 8);
    assert_eq!(keymaps(&method), 3);
    tap(&mut rig, "a");
    rig.until("the tap", |_| keys(&method).len() == 10);
    assert_eq!(keymaps(&method), 4);

    // Without a text field, the keys go to the app.
    let green = Client::start(&rig.app, GREEN);
    rig.until("focus", |_| green.focused());
    rig.settle();
    tap(&mut rig, "a");
    rig.until("the typing", |_| keys(&green) == ["0 +30", "0 -30"]);
    assert_eq!(keys(&method).len(), 10);
    drop(green);
    rig.until("the text field", |rig| rig.pixels().contains(&BLUE));

    // No key stays pressed when the input method goes away. Letters would wait for the finger to lift.
    let (x, y) = place("1");
    rig.down(0, x, y);
    rig.until("the press", |_| keys(&method).len() == 11);
    method.kill();
    rig.settle();
    rig.up(0);
    rig.until("the release", |_| keys(&writer).ends_with(&["0 -2".into()]));
    tap(&mut rig, "a");
    rig.until("the typing", |_| keys(&writer).ends_with(&["0 -30".into()]));
}

#[test]
fn keys_held_since_before_the_input_method_are_let_go_in_the_app() {
    let mut rig = Rig::new(1);
    let writer = Client::start_as(&rig.app, RED, Kind::Writer);
    rig.until("the window", |rig| rig.all(RED));
    let config = start_tapboard(&mut rig);
    let (x, y) = key(&config, "1");
    rig.down(0, x, y);
    rig.until("the press", |_| keys(&writer) == ["0 +2"]);
    let method = Client::start_as(&rig.app, BLUE, Kind::InputMethod);
    rig.settle();
    writer.run(|state, _| {
        let text = state.shell.text.as_ref().unwrap();
        text.disable();
        text.commit();
        text.enable();
        write_at(text, 50, 60);
    });
    rig.until("the text field", |rig| rig.pixels().contains(&BLUE));
    rig.up(0);
    rig.until("the release", |_| keys(&writer) == ["0 +2", "0 -2"]);
    rig.settle();
    assert_eq!(keys(&method), Vec::<String>::new());
}

#[test]
fn a_second_input_method_does_not_take_the_place_of_the_first() {
    let mut rig = Rig::new(1);
    let writer = Client::start_as(&rig.app, RED, Kind::Writer);
    rig.until("focus", |_| writer.focused());
    start_tapboard(&mut rig);
    let mut method = Client::start_as(&rig.app, BLUE, Kind::InputMethod);
    rig.until("the input method", |rig| rig.pixels().contains(&BLUE));

    // Not even when it ends.
    let mut second = Client::start_as(&rig.app, GREEN, Kind::InputMethod);
    rig.settle();
    second.kill();
    rig.settle();
    writer.run(|state, _| write_at(state.shell.text.as_ref().unwrap(), 100, 60));
    rig.until("the first to follow", |rig| rig.color_at(199, 90) == BLUE);
    method.kill();
    rig.until("it to go", |rig| !rig.pixels().contains(&BLUE));
}

#[test]
fn on_screen_keyboard_slides_over_the_windows() {
    let mut rig = Rig::new(1);
    rig.animate("[animations.on-screen-keyboard]\nduration = 400");
    let red = rig.open(RED);
    // This only returns once windows made room, which has to be after it is all there.
    start_tapboard(&mut rig);
    rig.until("the window to shrink", |_| red.size().1 == HEIGHT - 200);
    assert!(!rig.is_moving());
}
