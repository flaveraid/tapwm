use super::*;

#[test]
fn windows_fill_the_screen_and_take_focus() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    assert_eq!(red.log.lock().unwrap().size, (WIDTH, HEIGHT));
    rig.until("focus", |_| red.focused());
    let green = rig.open(GREEN);
    rig.until("focus to move", |_| green.focused() && !red.focused());
}

#[test]
fn scale_halves_the_size_apps_see() {
    let mut rig = Rig::new(2);
    let red = Client::start(&rig.app, RED);
    rig.until("window to fill the screen", |rig| {
        // Upscaling blends the outermost pixels, so look just inside them.
        let row = rig.row();
        row[2..WIDTH as usize - 2].iter().all(|c| *c == RED)
    });
    assert_eq!(red.log.lock().unwrap().size, (WIDTH / 2, HEIGHT / 2));
}

#[test]
fn one_finger_reaches_the_app() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.down(0, 120.0, 80.0);
    rig.motion(0, 130.0, 90.0);
    rig.up(0);
    rig.until("the touch", |_| red.events().len() >= 3);
    assert_eq!(red.events(), ["down 0 120 80", "motion 0 130 90", "up 0"]);
}

#[test]
fn three_finger_swipe_changes_window() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);

    rig.three_finger_drag(300.0);
    rig.until("both windows to show", |rig| {
        let colors = rig.colors();
        colors.first() == Some(&RED) && colors.last() == Some(&GREEN) && colors.len() == 3
    });
    rig.lift();
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.until("focus to move", |_| red.focused() && !green.focused());

    // The one that is off screen changes nothing when it draws, but it is not left waiting.
    rig.settle();
    for (client, shows) in [(&green, false), (&red, true)] {
        client.run(|state, qh| {
            let surface = state.surface.as_ref().unwrap();
            surface.frame(qh, ());
            surface.commit();
            state.note("drawn".into());
        });
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(100) {
            // Without drawing.
            let wait = Some(Duration::from_millis(5));
            rig.event_loop.dispatch(wait, &mut rig.app).unwrap();
            rig.app.display.flush_clients().unwrap();
        }
        assert!(client.events().contains(&"drawn".into()));
        assert_eq!(rig.app.monitor.needs_redraw, shows);
        rig.until("the next frame", |_| {
            client.events().contains(&"frame".into())
        });
    }
}

#[test]
fn touchpad_swipe_changes_window() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);

    rig.app.touchpad_begin(3, true, rig.time);
    for _ in 0..20 {
        rig.time += Duration::from_millis(5);
        rig.app.touchpad_motion((15.0, 0.0).into(), rig.time);
    }
    rig.until("both windows to show", |rig| {
        let colors = rig.colors();
        colors.first() == Some(&RED) && colors.last() == Some(&GREEN)
    });
    rig.app.touchpad_end(false, rig.time);
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.until("focus to move", |_| red.focused() && !green.focused());

    // Scrolling now goes to the window that moved under the pointer.
    rig.app.refresh_pointer_focus();
    let under = rig.app.pointer.current_focus();
    let shown = rig.app.monitor.strip.focused().and_then(|w| w.wl_surface());
    assert!(under.is_some());
    assert_eq!(under, shown.map(|surface| surface.into_owned()));
}

#[test]
fn app_is_told_its_touches_were_taken() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.three_finger_drag(300.0);
    rig.lift();
    rig.settle();

    let events = green.events();
    let cancel = events
        .iter()
        .position(|e| e == "cancel")
        .expect("no cancel was sent");
    let downs = events.iter().filter(|e| e.starts_with("down")).count();
    assert_eq!(downs, 2, "the third finger must not reach the app");
    assert!(
        events[cancel..].iter().all(|e| e == "cancel"),
        "app saw touches after the cancel: {events:?}"
    );

    // The next ordinary tap works as usual, on the window now showing.
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.down(0, 10.0, 10.0);
    rig.up(0);
    rig.settle();
    assert_eq!(_red.events(), ["down 0 10 10", "up 0"]);
}

#[test]
fn background_program_draws_behind_the_windows() {
    let mut rig = Rig::new(1);
    let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
    rig.until("the wallpaper", |rig| rig.colors() == [BLUE]);
    let _red = rig.open(RED);
    let _green = rig.open(GREEN);
    // Past the last window.
    rig.three_finger_drag(-300.0);
    rig.until("the wallpaper at the end", |rig| {
        rig.colors() == [GREEN, BLUE]
    });
}

#[test]
fn the_wallpaper_moves_a_little_with_the_windows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "").unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path.clone());
    let picture = Client::start_as(&rig.app, BLUE, Kind::Picture);
    // Where its left half ends.
    let half = |rig: &mut Rig| {
        let row = rig.row_at(200);
        row.iter().filter(|color| **color == BLUE).count() as i32
    };
    // It is a quarter wider than the screen.
    let wide = WIDTH * 5 / 4;
    rig.until("the picture", |rig| half(rig) == wide / 2);
    assert_eq!(picture.size(), (wide, HEIGHT));

    let _red = rig.open(RED);
    let _white = rig.open(0xff_ffff);
    rig.three_finger_drag(-300.0);
    rig.lift();
    rig.until("the empty page", |rig| {
        rig.row_at(200).iter().all(|c| [BLUE, GREEN].contains(c))
    });
    rig.settle();
    let moved = half(&mut rig);
    assert!((wide / 2 - 100..wide / 2 - 40).contains(&moved), "{moved}");
    // It does not cost anything once it is there.
    assert!(!rig.app.is_moving());

    // It stays there behind the lock screen, which makes it darker.
    let (thread, _) = start_tap_lock(&rig);
    rig.until("the lock screen", |rig| {
        rig.app.lock.is_covered() && rig.color_at(5, 200) != BLUE
    });
    // Above the clock of the lock screen, whose digits change.
    let row = rig.row_at(5);
    let is_blue = |color: &u32| (color & 0xff) > (color >> 8 & 0xff);
    assert!(is_blue(&row[moved as usize - 5]) && !is_blue(&row[moved as usize + 5]));
    drop(thread);
}

#[test]
fn the_wallpaper_can_stay_where_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "moving-wallpaper = false").unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path.clone());
    let picture = Client::start_as(&rig.app, BLUE, Kind::Picture);
    let whole = |rig: &mut Rig| {
        let row = rig.row_at(200);
        let middle = WIDTH as usize / 2;
        picture.size() == (WIDTH, HEIGHT) && row[middle - 1] == BLUE && row[middle] == GREEN
    };
    rig.until("the picture", whole);

    std::fs::write(&path, "moving-wallpaper = true").unwrap();
    rig.until("a wider one", |_| picture.size().0 > WIDTH);
    std::fs::write(&path, "moving-wallpaper = false").unwrap();
    rig.until("the picture as before", whole);

    // What takes touches stays within reach.
    std::fs::write(&path, "moving-wallpaper = true").unwrap();
    rig.until("a wider one again", |_| picture.size().0 > WIDTH);
    let files = Client::start_as(&rig.app, RED, Kind::Wallpaper);
    rig.until("the files on the desktop", |rig| rig.all(RED));
    assert_eq!(files.size(), (WIDTH, HEIGHT));
}

/// Settings where the gestures under test leave a file behind.
fn config_file(dir: &Path, name: &str, gesture: &str) -> PathBuf {
    let path = dir.join("config.toml");
    let made = dir.join(name);
    std::fs::write(
        &path,
        format!("[[gesture]]\n{gesture}\nrun = 'touch {}'", made.display()),
    )
    .unwrap();
    path
}

#[test]
fn edge_swipe_runs_a_command_and_changes_apply_live() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let gesture = "fingers = 1\nswipe = 'right'\nedge = 'left'";
    rig.app
        .watch_config(config_file(dir.path(), "first", gesture));
    let swipe = |rig: &mut Rig| {
        rig.down(0, 5.0, 200.0);
        for x in 1..=20 {
            rig.motion(0, 5.0 + 10.0 * f64::from(x), 200.0);
        }
        rig.up(0);
    };
    swipe(&mut rig);
    rig.until("the command to run", |_| dir.path().join("first").exists());

    // Longer name, and time for the clock of a coarse file system to move on.
    std::thread::sleep(Duration::from_millis(20));
    config_file(dir.path(), "second", gesture);
    rig.until("the changed command to run", |rig| {
        swipe(rig);
        dir.path().join("second").exists()
    });
    assert_eq!(
        red.events(),
        Vec::<String>::new(),
        "gestures leaked to the app"
    );
}

#[test]
fn a_mistake_in_the_settings_shows_until_it_is_tapped_or_fixed() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("config.toml");
    let fine = "[colors]\nbackground = '#101112'\n";
    std::fs::write(&settings, format!("{fine}{fine}")).unwrap();
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.app.watch_config(settings.clone());
    let shows = |rig: &mut Rig| rig.pixels().contains(&0xffffff);
    rig.until("the message", shows);

    // A tap hides it, and is not for the window below.
    rig.tap((f64::from(WIDTH) / 2.0, 40.0));
    rig.until("the message to go", |rig| rig.all(RED));
    rig.settle();
    assert_eq!(red.events(), Vec::<String>::new());

    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&settings, format!("{fine}no-such-setting = 1\n")).unwrap();
    rig.until("the next message", shows);
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&settings, fine).unwrap();
    rig.until("the message to go again", |rig| rig.all(RED));
    rig.tap((f64::from(WIDTH) / 2.0, 40.0));
    rig.until("the tap", |_| !red.events().is_empty());
}

#[test]
fn a_color_file_changes_the_colors_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("config.toml");
    std::fs::write(&settings, "[colors]\nbackground = '#101112'").unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(settings.clone());
    rig.until("the color from the settings", |rig| rig.all(0x101112));

    let colors = dir.path().join("colors.toml");
    let all = "[colors]\nbackground = '#201112'\nline = '#301112'\nhandle = '#401112'\n\
               frame = '#501112'";
    std::fs::write(&colors, all).unwrap();
    rig.until("the color from the color file", |rig| rig.all(0x201112));

    let _red = rig.open(RED);
    let _green = rig.open(GREEN);
    rig.three_finger_swipe_up();
    let shows = |color| move |rig: &mut Rig| rig.pixels().contains(&color);
    rig.until("the line", shows(0x301112));
    rig.until("the handle", shows(0x401112));
    std::fs::write(&colors, all.replace("line = '#30", "line = '#36")).unwrap();
    rig.until("another line", |rig| {
        let pixels = rig.pixels();
        pixels.contains(&0x361112) && !pixels.contains(&0x301112)
    });

    open_overview(&mut rig);
    rig.until("the frame", shows(0x501112));
    std::fs::write(&colors, all.replace("frame = '#50", "frame = '#56")).unwrap();
    rig.until("another frame", |rig| {
        let pixels = rig.pixels();
        pixels.contains(&0x561112) && !pixels.contains(&0x501112)
    });
}

#[test]
fn events_are_reported_to_a_command() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let log = dir.path().join("log");
    let command = format!("echo \"$TAPWM_EVENT\" >> {}", log.display());
    std::fs::write(&path, format!("event-command = '{command}'")).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    let _red = rig.open(RED);
    rig.three_finger_swipe_up();
    let seen = |text: &str| {
        let log = std::fs::read_to_string(&log).unwrap_or_default();
        log.lines().any(|line| line == text)
    };
    rig.until("the reports", |_| {
        seen("Window opened: ff0000") && seen("3 fingers, swipe up: split")
    });
}

#[test]
fn launcher_draws_on_top_takes_the_keyboard_and_closes_when_tapping_outside() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let launcher = Client::start_as(&rig.app, BLUE, Kind::Launcher);
    rig.until("the launcher", |rig| {
        rig.color_at(300, 350) == BLUE && launcher.focused() && !red.focused()
    });
    assert_eq!(rig.color_at(300, 200), RED);

    rig.down(0, 300.0, 350.0);
    rig.up(0);
    rig.until("the tap", |_| {
        launcher.events() == ["down 0 300 50", "up 0"]
    });

    rig.down(0, 300.0, 100.0);
    rig.up(0);
    rig.until("the launcher to close", |rig| {
        rig.color_at(300, 350) == RED && red.focused()
    });
    assert_eq!(
        red.events(),
        Vec::<String>::new(),
        "the tap should only dismiss"
    );
}

#[test]
fn windows_make_room_for_a_panel() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let mut panel = Client::start_as(&rig.app, BLUE, Kind::Panel);
    rig.until("the window to shrink", |rig| {
        rig.color_at(300, 20) == BLUE && red.log.lock().unwrap().size == (WIDTH, HEIGHT - 40)
    });
    rig.down(0, 100.0, 140.0);
    rig.up(0);
    rig.until("the tap", |_| red.events() == ["down 0 100 100", "up 0"]);
    panel.kill();
    rig.until("the window to grow back", |rig| {
        rig.color_at(300, 20) == RED && red.log.lock().unwrap().size == (WIDTH, HEIGHT)
    });
}

#[test]
fn closed_window_slides_away_without_leaving_a_hole() {
    // The left neighbour comes in, or for the first window the right one.
    for first in [false, true] {
        let mut rig = Rig::new(1);
        rig.animate("[animations.slide]");
        let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
        let red = rig.open(RED);
        let green = rig.open(GREEN);
        rig.settle();
        let (mut closed, order) = if first {
            rig.app.move_focus(-1);
            rig.settle();
            (red, [RED, GREEN])
        } else {
            (green, [RED, GREEN])
        };
        // As abrupt as it gets: the app is gone at once.
        closed.kill();
        let mut both = 0;
        rig.until("the other window", |rig| {
            let mut colors = rig.colors();
            // The line between two windows shows what is behind it.
            colors.retain(|color| *color != BLUE);
            let half = rig.row().iter().filter(|c| **c == BLUE).count();
            assert!(half <= 4, "{half} pixels of wallpaper, first: {first}");
            both += usize::from(colors == order);
            rig.app.monitor.strip.items().count() == 1 && !rig.app.monitor.strip.is_moving()
        });
        assert!(both > 3, "only {both} frames with both windows");
    }
}

#[test]
fn app_crash_during_a_swipe_is_survived() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let mut green = rig.open(GREEN);
    let blue = rig.open(BLUE);

    // Kill the window being dragged into view, mid-swipe.
    rig.three_finger_drag(300.0);
    rig.settle();
    green.kill();
    rig.settle();
    rig.lift();
    rig.until("a surviving window", |rig| {
        let colors = rig.colors();
        !rig.app.monitor.strip.is_settling() && (colors == [RED] || colors == [BLUE])
    });
    assert_eq!(rig.app.monitor.strip.items().count(), 2);
    assert!(red.focused() || blue.focused());
}

#[test]
fn closing_every_window_leaves_an_empty_screen() {
    let mut rig = Rig::new(1);
    let mut red = rig.open(RED);
    red.kill();
    rig.until("the window to go", |rig| {
        rig.app.monitor.strip.items().next().is_none()
    });
    rig.settle();
    rig.until("it to slide away", |rig| !rig.colors().contains(&RED));
    rig.three_finger_drag(300.0);
    rig.lift();
    rig.open(GREEN);
}

#[test]
fn two_windows_share_the_screen_and_the_separator_resizes_them() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.three_finger_swipe_up();
    // A line of 2 pixels between them, and the handle in the middle of that.
    rig.until("half the screen each", |_| {
        red.size() == (299, HEIGHT) && green.size() == (299, HEIGHT)
    });
    rig.settle();
    assert_eq!((rig.color_at(298, 9), rig.color_at(301, 9)), (RED, GREEN));
    let gap = rig.color_at(300, 9);
    let handle = rig.color_at(300, 200);
    assert!(![RED, GREEN, handle].contains(&gap));
    assert!(![RED, GREEN].contains(&handle));

    // Grab it slightly off centre. It must not jump.
    rig.down(0, 310.0, 200.0);
    for step in 1..=10 {
        rig.motion(0, 310.0 + 10.0 * f64::from(step), 200.0);
    }
    rig.up(0);
    rig.settle();
    assert_eq!((rig.color_at(398, 9), rig.color_at(401, 9)), (RED, GREEN));
    assert_eq!((red.size().0, green.size().0), (399, 199));
    assert_eq!(red.events(), Vec::<String>::new(), "it saw the drag");

    // Away from the handle, touches this close belong to the app.
    rig.down(0, 385.0, 50.0);
    rig.up(0);
    rig.until("the tap", |_| red.events().len() == 2);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "separator-width = 20").unwrap();
    rig.app.watch_config(path);
    rig.until("a wider line", |_| red.size().0 + green.size().0 == 580);
}

#[test]
fn touching_a_shared_window_gives_it_focus() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.three_finger_swipe_up();
    rig.until("the split", |_| {
        red.size().0 == 299 && green.size().0 == 299
    });
    rig.settle();
    let before = red.events().len();
    rig.down(0, 100.0, 50.0);
    rig.up(0);
    rig.until("focus to move", |_| red.focused() && !green.focused());
    rig.until("the tap", |_| {
        red.events()[before..] == ["down 0 100 50", "up 0"]
    });

    // Swiping up again keeps that window on screen.
    rig.three_finger_swipe_up();
    rig.until("the whole screen", |rig| rig.colors() == [RED]);
    assert_eq!(red.size(), (WIDTH, HEIGHT));
}

#[test]
fn a_line_marks_the_active_one_of_two_windows() {
    const LINE: u32 = 0x401112;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let settings = format!("[colors]\nhandle = '#{LINE:06x}'");
    std::fs::write(&path, &settings).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path.clone());
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.settle();
    assert!(!rig.pixels().contains(&LINE), "one window needs no mark");

    rig.three_finger_swipe_up();
    rig.until("the split", |_| {
        red.size().0 == 299 && green.size().0 == 299
    });
    rig.settle();
    let marked = |rig: &mut Rig| {
        let (first, second) = (rig.row_at(0), rig.row_at(1));
        assert_eq!(first, second);
        assert!(!rig.row_at(2).contains(&LINE));
        let place = |x: &usize| first[*x] == LINE;
        (0..first.len()).filter(place).collect::<Vec<_>>()
    };
    assert!(green.focused());
    assert_eq!(marked(&mut rig), Vec::from_iter(301..600));
    rig.down(0, 100.0, 50.0);
    rig.up(0);
    rig.until("focus to move", |_| red.focused());
    rig.settle();
    assert_eq!(marked(&mut rig), Vec::from_iter(0..299));

    // A dialog in front has the keyboard instead.
    let dialog = open_dialog(&mut rig, BLUE, Dialog::Fixed);
    rig.settle();
    assert_eq!(marked(&mut rig), Vec::<usize>::new());
    drop(dialog);
    rig.until("the mark to come back", |rig| rig.row_at(0)[100] == LINE);

    std::fs::write(&path, format!("active-line-width = 0\n{settings}")).unwrap();
    rig.until("no line", |rig| !rig.row_at(0).contains(&LINE));
}

#[test]
fn a_portrait_screen_is_split_vertically() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.three_finger_swipe_up();
    rig.until("the split", |_| red.size() == (299, HEIGHT));
    let sizes = || (red.size(), green.size());
    rig.app.tablet_turned("left-up");
    rig.until("one above the other", |_| {
        sizes() == ((HEIGHT, 299), (HEIGHT, 299))
    });
    rig.settle();
    // From the top down, a little left of the middle. The line between them is above the one
    // that marks the active window.
    let column = rig.row_at(HEIGHT / 2 + 60);
    assert!(column[..299].iter().all(|color| *color == RED));
    assert!(column[303..].iter().all(|color| *color == GREEN));
    let (line, mark) = (column[300], column[301]);
    assert!(![RED, GREEN, mark].contains(&line) && ![RED, GREEN].contains(&mark));
    // The handle lies on its side.
    assert_eq!(rig.color_at(298, 200 - 30), mark);

    // It is dragged down, from slightly off its centre.
    rig.down(0, 170.0, 305.0);
    for step in 1..=10 {
        rig.motion(0, 170.0, 305.0 + 10.0 * f64::from(step));
    }
    rig.up(0);
    rig.until("the new sizes", |_| {
        sizes() == ((HEIGHT, 399), (HEIGHT, 199))
    });
    assert_eq!(red.events(), Vec::<String>::new(), "it saw the drag");
    rig.settle();
    rig.down(0, 100.0, 50.0);
    rig.up(0);
    rig.until("the tap", |_| red.events() == ["down 0 100 50", "up 0"]);
    assert!(red.focused());
    let before = green.events().len();
    rig.down(0, 100.0, 451.0);
    rig.up(0);
    rig.until("the other tap", |_| {
        green.events()[before..] == ["down 0 100 50", "up 0"]
    });
    assert!(green.focused());

    // An on-screen keyboard leaves a part that is wide, but the screen is not.
    rig.app.monitor.usable.size.h = 300;
    rig.app.resize_windows();
    assert!(rig.app.monitor.strip.is_stacked());

    rig.app.tablet_turned("normal");
    rig.until("side by side again", |_| {
        sizes() == ((399, HEIGHT), (199, HEIGHT))
    });
}

#[test]
fn panels_can_list_and_switch_windows() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let taskbar = Client::start_as(&rig.app, 0, Kind::Taskbar);
    let window = |color: u32, active| (format!("{color:06x}"), active);
    rig.until("the open window", |_| {
        taskbar.windows() == [window(RED, true)]
    });
    let mut green = rig.open(GREEN);
    rig.until("the new window", |_| {
        taskbar.windows() == [window(RED, false), window(GREEN, true)]
    });
    taskbar.log.lock().unwrap().switch_to = Some(format!("{RED:06x}"));
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.until("focus", |_| {
        red.focused() && taskbar.windows() == [window(RED, true), window(GREEN, false)]
    });
    green.kill();
    rig.until("the window to go", |_| {
        taskbar.windows() == [window(RED, true)]
    });
}

/// Have an app ask for a token to bring a window to the front, because of the last touch that
/// it got.
fn ask_for_token(rig: &mut Rig, client: &Client) -> String {
    let before = client.events().len();
    client.run(|state, qh| {
        let activation = state.activation.as_ref().unwrap();
        let request = activation.get_activation_token(qh, ());
        request.set_serial(state.touch_serial, state.seat.as_ref().unwrap());
        request.set_surface(state.surface.as_ref().unwrap());
        request.commit();
    });
    let mut token = None;
    rig.until("a token", |_| {
        let events = client.events();
        let mut new = events[before..].iter();
        token = new.find_map(|event| event.strip_prefix("token ").map(str::to_owned));
        token.is_some()
    });
    token.unwrap()
}

/// Have an app bring its window to the front with a token.
fn come_to_the_front(rig: &mut Rig, client: &Client, token: String) {
    client.run(|state, _| {
        let activation = state.activation.as_ref().unwrap();
        activation.activate(token, state.surface.as_ref().unwrap());
    });
    rig.settle();
}

fn tap_at(rig: &mut Rig, client: &Client, x: f64, y: f64) {
    let before = client.events().len();
    rig.down(0, x, y);
    rig.up(0);
    rig.until("the tap", |_| {
        client.events()[before..].contains(&"up 0".into())
    });
}

#[test]
fn a_window_cannot_come_back_with_a_touch_from_before_it_was_left() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    tap_at(&mut rig, &green, 300.0, 200.0);
    rig.command(Command::Action(ActionKind::FocusLeft));
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.until("focus", |_| red.focused());
    // Like the console of Proxmox in Firefox, it does not give up.
    for _ in 0..2 {
        let token = ask_for_token(&mut rig, &green);
        come_to_the_front(&mut rig, &green, token);
        assert_eq!(rig.colors(), [RED]);
        assert!(red.focused());
    }

    // Nor does it close the overview, where no window has the keyboard.
    rig.command(Command::Action(ActionKind::FocusRight));
    rig.until("the green window", |rig| rig.colors() == [GREEN]);
    tap_at(&mut rig, &green, 300.0, 200.0);
    open_overview(&mut rig);
    let token = ask_for_token(&mut rig, &green);
    come_to_the_front(&mut rig, &green, token);
    assert!(rig.app.monitor.overview.is_open());
}

#[test]
fn a_touch_can_bring_another_window_to_the_front() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let blue = rig.open(BLUE);

    // A panel, which does not take the keyboard.
    let panel = Client::start_as(&rig.app, 0x00ff_ffff, Kind::Panel);
    rig.until("the panel", |_| blue.size() == (WIDTH, HEIGHT - 40));
    tap_at(&mut rig, &panel, 300.0, 20.0);
    let token = ask_for_token(&mut rig, &panel);
    come_to_the_front(&mut rig, &red, token);
    assert_eq!(rig.colors(), [RED]);

    // The touch that gives a window the keyboard counts as well.
    rig.three_finger_swipe_up();
    rig.until("the split", |_| red.size().0 == 299);
    rig.settle();
    let (other, x) = if red.focused() {
        (&green, 500.0)
    } else {
        (&red, 100.0)
    };
    tap_at(&mut rig, other, x, 200.0);
    rig.until("focus to move", |_| other.focused());
    let token = ask_for_token(&mut rig, other);
    // The keyboard may go elsewhere before the token is used.
    rig.command(Command::Action(ActionKind::FocusLeft));
    rig.settle();
    come_to_the_front(&mut rig, &blue, token);
    assert!(blue.focused());
}

#[test]
fn launcher_may_leave_its_layer_and_come_back() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let launcher = Client::start_as(&rig.app, BLUE, Kind::Launcher);
    rig.until("the launcher", |rig| rig.color_at(300, 350) == BLUE);
    launcher.run(|state, _| {
        state.layer.take().unwrap().destroy();
        let surface = state.surface.as_ref().unwrap();
        surface.attach(None, 0, 0);
        surface.commit();
    });
    rig.until("the launcher to go", |rig| rig.all(RED));
    launcher.run(|state, qh| {
        let surface = state.surface.as_ref().unwrap();
        let shell = state.layer_shell.as_ref().unwrap();
        let layer = shell.get_layer_surface(surface, None, Layer::Top, "test".into(), qh, ());
        // No size, so it has to come out as large as the screen.
        layer.set_anchor(Anchor::all());
        surface.commit();
    });
    rig.until("the launcher to return", |rig| rig.all(BLUE));
    assert_eq!(launcher.events(), Vec::<String>::new());
}

#[test]
fn windows_open_and_close_gently() {
    let mut rig = Rig::new(1);
    let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
    rig.until("the wallpaper", |rig| rig.all(BLUE));
    rig.animate(
        "[animations.window-open]
        style = 'fade'
        duration = 400
        curve = 'linear'
        [animations.window-close]
        style = 'zoom'
        duration = 400",
    );
    let mut red = Client::start(&rig.app, RED);
    let mut steps = Vec::new();
    rig.until("the window", |rig| {
        let [red, _, blue] = mix(rig.color_at(300, 200));
        assert!((99..=101).contains(&(red + blue)), "{red} and {blue}");
        steps.push(red);
        red == 100
    });
    assert!(steps.is_sorted());
    assert!(steps.iter().any(|part| (30..70).contains(part)));

    // It gets smaller and fades, around its middle.
    red.kill();
    let mut smaller = false;
    rig.until("the window to go", |rig| {
        let [edge, middle] = [10, 300].map(|x| mix(rig.color_at(x, 200))[0]);
        smaller |= edge == 0 && middle > 20;
        !rig.app.is_moving() && rig.all(BLUE)
    });
    assert!(smaller);
}

#[test]
fn split_windows_slide_apart_without_a_hole() {
    let mut rig = Rig::new(1);
    rig.animate("[animations.split]\nduration = 400");
    let _wallpaper = Client::start_as(&rig.app, BLUE, Kind::Wallpaper);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    for wanted in [299, WIDTH] {
        rig.command(Command::Action(ActionKind::Split));
        let mut places = Vec::new();
        rig.until("the new places", |rig| {
            let row = rig.row_at(9);
            let hole = row.iter().filter(|c| mix(**c)[2] > 25).count();
            assert!(hole <= 2, "{hole} pixels of wallpaper");
            places.push(row.iter().filter(|c| **c == RED).count());
            let sizes = (red.size().0, green.size().0) == (wanted, wanted);
            sizes && !rig.app.is_moving()
        });
        let between = |red: &usize| (50..250).contains(red);
        assert!(places.iter().filter(|p| between(p)).count() > 3);
        assert_eq!(*places.last().unwrap(), if wanted == 299 { 299 } else { 0 });
    }
}

#[test]
fn what_is_behind_glass_is_blurred() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let mut green = rig.open(GREEN);
    rig.command(Command::Action(ActionKind::Split));
    let is_split = |rig: &mut Rig, y: i32| {
        let row = rig.row_at(y);
        row[..290].iter().all(|c| *c == RED) && row[310..].iter().all(|c| *c == GREEN)
    };
    rig.until("two windows", |rig| is_split(rig, 50));
    rig.settle();
    let sharp = rig.pixels();

    let mut glass = Client::start_as(&rig.app, 0, Kind::Glass);
    let is_mixed = |color: u32| {
        let [red, green, _] = mix(color);
        red > 20 && green > 20
    };
    rig.until("a blur", |rig| is_mixed(rig.color_at(285, 50)));
    let row = rig.row_at(50);
    assert!(is_mixed(row[315]));
    // One color goes over into the other. The renderer for tests darkens the edges.
    let greens: Vec<_> = row[180..420].iter().map(|c| mix(*c)[1]).collect();
    assert!(greens.is_sorted(), "{greens:?}");
    // It is only blurred where it is meant to be.
    let blurred = rig.pixels();
    let is_glass = |x: i32, y: i32| (100..500).contains(&x) && y < 100;
    for y in 0..HEIGHT {
        for x in (0..WIDTH).filter(|x| !is_glass(*x, y)) {
            let at = (y * WIDTH + x) as usize;
            assert_eq!(blurred[at], sharp[at], "{x} {y}");
        }
    }

    // It follows what is behind it.
    green.kill();
    rig.until("one window", |rig| {
        mix(rig.color_at(400, 50))[0] > 98 && !rig.app.is_moving()
    });
    assert!(mix(rig.color_at(400, 50))[1] < 2);
    glass.kill();
    rig.until("nothing", |rig| rig.all(RED));
}

#[test]
fn panels_come_and_go_gently_but_are_not_in_the_way_of_screenshots() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    rig.animate(
        "[animations.panel-open]
        style = 'slide'
        duration = 400
        [animations.panel-close]
        style = 'fade'
        duration = 1000
        curve = 'linear'",
    );
    let mut launcher = Client::start_as(&rig.app, BLUE, Kind::Launcher);
    let height = |rig: &mut Rig| {
        let pixels = rig.pixels();
        (0..HEIGHT)
            .filter(|y| pixels[(y * WIDTH + 300) as usize] == BLUE)
            .count()
    };
    let mut heights = Vec::new();
    rig.until("the launcher", |rig| {
        heights.push(height(rig));
        // It comes from below.
        assert!(heights.last() == Some(&0) || rig.color_at(300, HEIGHT - 1) == BLUE);
        heights.last() == Some(&100)
    });
    assert!(heights.is_sorted());
    assert!(heights.iter().any(|h| (20..80).contains(h)));

    launcher.kill();
    rig.until("it to fade", |rig| {
        let [red, _, blue] = mix(rig.color_at(300, 350));
        red > 10 && blue > 10
    });
    let before = shell.events().len();
    shell.run(|state, qh| {
        let screenshots = state.shell.screenshots.as_ref().unwrap();
        let output = &state.outputs[0];
        screenshots.capture_output_region(0, output, 300, 350, 10, 10, qh, ());
    });
    rig.until("the picture", |_| shell.events().len() > before);
    assert_eq!(shell.events().last().unwrap(), "picture ff0000");
    assert!(rig.app.is_moving(), "too slow to tell");
    rig.until("it to be gone", |rig| rig.all(RED));
}

#[test]
fn apps_open_on_the_empty_screen_after_the_last_window() {
    let mut rig = Rig::new(1);
    let panel = Client::start_as(&rig.app, 0, Kind::Indicators);
    let red = rig.open(RED);
    rig.until("focus", |_| red.focused());
    rig.three_finger_drag(-200.0);
    rig.lift();
    rig.until("the empty screen", |rig| rig.all(BACKGROUND));
    rig.until("the keyboard to be free", |_| !red.focused());
    rig.until("the indicator", |_| {
        panel.events().last().is_some_and(|e| e == "1 2*")
    });
    // There is nothing to close or to split.
    rig.command(Command::Action(ActionKind::CloseWindow));
    rig.command(Command::Action(ActionKind::Split));

    let green = rig.open(GREEN);
    rig.until("focus", |_| green.focused());
    rig.three_finger_drag(200.0);
    rig.lift();
    rig.until("the first window", |rig| rig.all(RED));
    assert_eq!(rig.app.monitor.strip.items().count(), 2);
}

#[test]
fn dialogs_float_over_the_window_they_opened_from() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let dialog = open_dialog(&mut rig, GREEN, Dialog::Fixed);
    assert_eq!(place_of(&mut rig, GREEN), [200, 399, 150, 249]);
    assert_eq!(rig.color_at(100, 200), RED);
    assert_eq!(red.size(), (WIDTH, HEIGHT));
    assert!(!red.focused());

    // Touches go to what they land on, and take the keyboard along.
    rig.down(0, 210.0, 170.0);
    rig.up(0);
    rig.settle();
    assert_eq!(dialog.events(), ["down 0 10 20", "up 0"]);
    rig.down(0, 100.0, 200.0);
    rig.up(0);
    rig.until("the window below", |_| red.focused());
    rig.settle();
    assert_eq!(red.events(), ["down 0 100 200", "up 0"]);
    assert_eq!(rig.color_at(300, 200), GREEN);
    rig.down(0, 300.0, 200.0);
    rig.up(0);
    rig.until("the dialog again", |_| dialog.focused());

    // It stays with its window.
    rig.three_finger_drag(-100.0);
    let right_edge = |rig: &mut Rig, color| place_of(rig, color)[1];
    assert!(right_edge(&mut rig, RED) < WIDTH - 50);
    assert_eq!(right_edge(&mut rig, GREEN), right_edge(&mut rig, RED) - 200);
    rig.lift();
    rig.until("the empty screen", |rig| rig.all(BACKGROUND));
    let blue = rig.open(BLUE);
    assert!(blue.focused());
    rig.command(Command::Action(ActionKind::FocusLeft));
    rig.until("the dialog to come back", |rig| {
        dialog.focused() && rig.color_at(300, 200) == GREEN
    });
    rig.settle();
    assert_eq!(rig.app.monitor.strip.items().count(), 2);

    rig.command(Command::Action(ActionKind::CloseWindow));
    rig.until("the dialog to be asked", |_| {
        dialog.events().contains(&"close".to_string())
    });
    drop(dialog);
    rig.until("the window without it", |rig| rig.all(RED) && red.focused());
}

#[test]
fn a_dialog_can_belong_to_a_window_of_another_program() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    red.run(|client, qh| {
        let surface = client.surface.as_ref().unwrap();
        let exporter = client.exporter.as_ref().unwrap();
        exporter.export_toplevel(surface, qh, ());
    });
    rig.until("the handle", |_| !EXPORTED.lock().unwrap().is_empty());
    let _blue = rig.open(BLUE);

    // It takes us to its window.
    let dialog = open_dialog(&mut rig, GREEN, Dialog::Portal);
    assert_eq!(place_of(&mut rig, GREEN), [50, 549, 10, 399]);
    assert_eq!(rig.color_at(10, 200), RED);

    // It makes room for a panel, or an on-screen keyboard, and grows back.
    let panel = Client::start_as(&rig.app, 0x0012_3456, Kind::Panel);
    rig.until("less room", |rig| {
        dialog.size() == (500, 324) && place_of(rig, GREEN) == [50, 549, 58, 381]
    });
    drop(panel);
    rig.until("more room", |rig| {
        dialog.size() == (500, 390) && place_of(rig, GREEN) == [50, 549, 10, 399]
    });

    // Without its window, it is over the next one.
    drop(red);
    rig.until("the other window", |rig| rig.color_at(10, 200) == BLUE);
    assert_eq!(rig.color_at(300, 200), GREEN);
}

#[test]
fn windows_float_if_they_say_so_or_the_user_does() {
    let mut rig = Rig::new(1);
    // On the empty screen as well, and then over what opens there.
    let modal = open_dialog(&mut rig, GREEN, Dialog::Modal);
    assert_eq!(rig.color_at(100, 200), BACKGROUND);
    let red = Client::start(&rig.app, RED);
    rig.until("a window below", |rig| {
        rig.color_at(100, 200) == RED && !rig.app.is_moving()
    });
    assert_eq!(rig.color_at(300, 200), GREEN);
    drop(modal);
    rig.until("only the window", |rig| rig.all(RED) && red.focused());

    // This one says nothing, so it goes on the strip.
    let mut plain = Client::start_as(&rig.app, BLUE, Kind::Dialog(Dialog::Named));
    rig.until("a normal window", |rig| rig.all(BLUE));
    for _ in 0..2 {
        rig.command(Command::Action(ActionKind::Float));
        rig.until("it to float", |rig| {
            rig.color_at(100, 200) == RED && place_of(rig, BLUE) == [200, 399, 150, 249]
        });
        rig.settle();
        assert!(plain.focused());
        rig.command(Command::Action(ActionKind::Float));
        rig.until("it to stop", |rig| rig.all(BLUE) && plain.focused());
        rig.settle();
    }
    plain.kill();
    rig.until("only the window again", |rig| rig.all(RED));

    rig.app.config.floating_apps = vec!["org.example.app".into()];
    open_dialog(&mut rig, BLUE, Dialog::Named);
}

#[test]
fn dialogs_open_and_close_gently() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    rig.animate(
        "[animations.window-open]
        style = 'fade'
        duration = 400
        [animations.window-close]
        style = 'fade'
        duration = 400",
    );
    let mut dialog = Client::start_as(&rig.app, BLUE, Kind::Dialog(Dialog::Fixed));
    let mut steps = Vec::new();
    rig.until("the dialog", |rig| {
        steps.push(mix(rig.color_at(300, 200))[2]);
        steps.last() == Some(&100)
    });
    assert!(steps.is_sorted());
    assert!(steps.iter().any(|part| (30..70).contains(part)));
    dialog.kill();
    steps.clear();
    rig.until("it to go", |rig| {
        steps.push(mix(rig.color_at(300, 200))[2]);
        rig.all(RED) && !rig.app.is_moving()
    });
    assert!(steps.is_sorted_by(|a, b| a >= b));
    assert!(steps.iter().any(|part| (30..70).contains(part)));
}

fn dialog_at(rig: &mut Rig, wanted: [i32; 4]) {
    rig.until("the dialog to be there", |rig| {
        place_of(rig, GREEN) == wanted
    });
}

#[test]
fn floating_windows_can_be_dragged_by_their_handle() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let dialog = open_dialog(&mut rig, GREEN, Dialog::Fixed);
    rig.down(0, 100.0, 200.0);
    rig.up(0);
    rig.until("the window below", |_| red.focused());

    // Just above the dialog, which gets the keyboard but not the touch.
    rig.down(0, 310.0, 141.0);
    rig.motion(0, 340.0, 161.0);
    dialog_at(&mut rig, [230, 429, 170, 269]);
    rig.until("the dialog", |_| dialog.focused());
    // It stops at the edges and leaves room for its handle.
    rig.motion(0, 600.0, 0.0);
    dialog_at(&mut rig, [400, 599, 16, 115]);
    rig.motion(0, 300.0, 391.0);
    rig.up(0);
    dialog_at(&mut rig, [190, 389, 300, 399]);
    rig.motion(0, 100.0, 100.0);
    rig.settle();
    dialog_at(&mut rig, [190, 389, 300, 399]);
    rig.settle();
    assert_eq!(dialog.events(), Vec::<String>::new());
    assert_eq!(red.events(), ["down 0 100 200", "up 0"]);

    // It moves out of the way of an on-screen keyboard, and back.
    start_tapboard(&mut rig);
    rig.until("room for the keyboard", |rig| {
        let bottom = place_of(rig, GREEN)[3];
        rig.app.monitor.usable.size.h < HEIGHT && bottom == rig.app.monitor.usable.size.h - 1
    });

    // Three fingers take over.
    let y = f64::from(place_of(&mut rig, GREEN)[2]) - 9.0;
    rig.down(0, 290.0, y);
    rig.motion(0, 300.0, y);
    rig.down(1, 350.0, y);
    rig.down(2, 400.0, y);
    rig.settle();
    let before = place_of(&mut rig, GREEN);
    assert_eq!(before[0], 200);
    rig.lift();
    rig.settle();
    dialog_at(&mut rig, before);
}

#[test]
fn apps_can_have_their_dialogs_dragged_by_the_title_bar() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let dialog = open_dialog(&mut rig, GREEN, Dialog::TitleBar);
    rig.down(0, 250.0, 160.0);
    rig.motion(0, 255.0, 160.0);
    rig.until("the app to let go", |_| {
        dialog.events().contains(&"cancel".to_string())
    });
    // It catches up with the finger.
    dialog_at(&mut rig, [205, 404, 150, 249]);
    rig.motion(0, 200.0, 210.0);
    dialog_at(&mut rig, [150, 349, 200, 299]);
    rig.up(0);
    rig.settle();
    assert_eq!(dialog.events().last().unwrap(), "cancel");

    // A request without a touch does nothing, and the next touch is the app's again.
    dialog.run(|client, _| {
        let toplevel = client.toplevel.as_ref().unwrap();
        toplevel._move(client.seat.as_ref().unwrap(), client.touch_serial);
    });
    rig.settle();
    rig.down(0, 160.0, 210.0);
    rig.up(0);
    rig.settle();
    assert!(dialog
        .events()
        .ends_with(&["down 0 10 10".into(), "up 0".into()]));
    dialog_at(&mut rig, [150, 349, 200, 299]);
}
