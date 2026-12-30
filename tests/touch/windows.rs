use super::*;

#[test]
fn three_fingers_on_a_touchpad_go_through_the_overview() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let _green = rig.open(GREEN);
    let _blue = rig.open(BLUE);
    let swipe = |rig: &mut Rig, (x, y): (f64, f64)| {
        for _ in 0..20 {
            rig.time += Duration::from_millis(5);
            let step = (x / 20.0, y / 20.0);
            rig.app.touchpad_motion(step.into(), rig.time);
        }
    };
    let rest = |rig: &mut Rig| {
        rig.time += Duration::from_millis(200);
        rig.app.touchpad_end(false, rig.time);
        rig.until("the overview", |rig| !rig.app.monitor.overview.is_moving());
    };

    // Down and on to the side, past two windows.
    rig.app.touchpad_begin(3, true, rig.time);
    swipe(&mut rig, (0.0, 100.0));
    assert!(rig.app.monitor.overview.is_open());
    swipe(&mut rig, (430.0, 0.0));
    rest(&mut rig);
    assert!(rig.app.monitor.overview.is_open());
    assert_eq!(rig.app.monitor.overview.position(), Some(0.0));
    assert_eq!(middle_of(&mut rig, RED).0.round(), 300.0);
    assert!(!red.focused());

    // A swipe of its own does the same.
    rig.app.touchpad_begin(3, true, rig.time);
    swipe(&mut rig, (-430.0, 0.0));
    rest(&mut rig);
    assert_eq!(rig.app.monitor.overview.position(), Some(2.0));
    rig.app.touchpad_begin(3, true, rig.time);
    swipe(&mut rig, (430.0, 0.0));
    rest(&mut rig);

    // On the screen, the row stays below the fingers.
    for i in 0..3 {
        rig.down(i, 300.0 + 40.0 * f64::from(i), 200.0);
    }
    for step in 1..=20 {
        for i in 0..3 {
            let x = 300.0 + 40.0 * f64::from(i) - 5.0 * f64::from(step);
            rig.motion(i, x, 200.0);
        }
    }
    let way = rig.app.monitor.overview.position().unwrap() * rig.app.monitor.overview.pitch();
    assert!((85.0..=100.0).contains(&way), "{way}");
    (0..3).for_each(|i| rig.up(i));
    rig.until("the overview", |rig| !rig.app.monitor.overview.is_moving());
    assert_eq!(rig.app.monitor.overview.position(), Some(1.0));
    rig.app.touchpad_begin(3, true, rig.time);
    swipe(&mut rig, (200.0, 0.0));
    rest(&mut rig);

    // Swiping down again goes to the window in the middle.
    rig.app.touchpad_begin(3, true, rig.time);
    swipe(&mut rig, (0.0, 100.0));
    rig.app.touchpad_end(false, rig.time);
    rig.until("the red window", |rig| rig.all(RED) && red.focused());
}

#[test]
fn four_finger_pinches_open_the_overview_and_go_to_a_window() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    // Fingers this far from a place, as a hand would be.
    let hand = |rig: &mut Rig, (x, y): (f64, f64), reach: f64, land: bool| {
        for (i, (dx, dy)) in (0..).zip([(-0.7, 0.7), (-0.5, -0.8), (0.3, -0.9), (0.9, -0.2)]) {
            let at = (x + dx * reach, y + dy * reach);
            if land {
                rig.down(i, at.0, at.1);
            } else {
                rig.motion(i, at.0, at.1);
            }
        }
    };
    let pinch = |rig: &mut Rig, at: (f64, f64), from: f64, to: f64| {
        hand(rig, at, from, true);
        for step in 1..=20 {
            let reach = from + (to - from) * f64::from(step) / 20.0;
            hand(rig, at, reach, false);
        }
    };
    let lift = |rig: &mut Rig| (0..4).for_each(|i| rig.up(i));
    let middle = (300.0, 200.0);

    // Not far enough: the window gets smaller, and goes back.
    pinch(&mut rig, middle, 160.0, 125.0);
    rig.until("a smaller window", |rig| rig.color_at(2, 200) != GREEN);
    assert_eq!(rig.color_at(300, 200), GREEN);
    lift(&mut rig);
    assert!(!rig.app.monitor.overview.is_open());
    rig.until("the window", |rig| rig.all(GREEN) && green.focused());

    pinch(&mut rig, middle, 160.0, 50.0);
    lift(&mut rig);
    assert!(rig.app.monitor.overview.is_open());
    rig.until("the overview", |rig| !rig.app.monitor.overview.is_moving());
    // Pinching in once more changes nothing.
    pinch(&mut rig, middle, 160.0, 50.0);
    lift(&mut rig);
    assert!(rig.app.monitor.overview.is_open());

    // Spreading goes to the window under the fingers.
    let at = middle_of(&mut rig, RED);
    pinch(&mut rig, at, 40.0, 130.0);
    lift(&mut rig);
    rig.until("the red window", |rig| {
        rig.all(RED) && red.focused() && !rig.app.monitor.overview.is_showing()
    });
    // Without the overview, it does nothing.
    pinch(&mut rig, middle, 40.0, 150.0);
    lift(&mut rig);
    rig.settle();
    assert!(rig.all(RED));

    // The same on a touchpad.
    for (zoom, open) in [(0.4, true), (2.5, false)] {
        rig.app.touchpad_begin(4, true, rig.time);
        rig.app.touchpad_pinch((1.0 + zoom) / 2.0, rig.time);
        rig.app.touchpad_pinch(zoom, rig.time);
        rig.app.touchpad_end(false, rig.time);
        assert_eq!(rig.app.monitor.overview.is_open(), open);
        rig.settle();
    }
    rig.until("the red window", |rig| rig.all(RED));
    let events = [red.events(), green.events()].concat();
    assert!(!events.contains(&"close".to_string()));
}

#[test]
fn four_finger_swipes_move_the_window_to_the_monitor() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    // Nothing happens without one.
    rig.swipe(4, (200.0, 0.0));
    rig.settle();
    assert_eq!(rig.colors(), [GREEN]);

    let monitor = rig.plug("A");
    rig.until("the monitor", |rig| rig.colors_of(monitor) == [BACKGROUND]);
    rig.swipe(4, (200.0, 0.0));
    rig.until("the window to move", |rig| {
        rig.colors_of(monitor) == [GREEN] && rig.colors() == [RED] && green.focused()
    });
    // On the touchscreen, it is always the window on the tablet that goes.
    rig.swipe(4, (-200.0, 0.0));
    rig.until("the other to move", |rig| {
        rig.colors_of(monitor) == [RED] && rig.colors() == [BACKGROUND] && red.focused()
    });
    // On a touchpad, it is the one in use.
    rig.app.touchpad_begin(4, true, rig.time);
    rig.app.touchpad_motion((-100.0, 0.0).into(), rig.time);
    rig.app.touchpad_end(false, rig.time);
    rig.until("the window to come back", |rig| {
        rig.colors() == [RED] && rig.colors_of(monitor) == [GREEN] && red.focused()
    });
}

/// Distinct colours along a row that belong to windows.
fn windows_on(rig: &mut Rig, y: i32, colors: &[u32]) -> Vec<u32> {
    let mut row = rig.row_at(y);
    row.retain(|color| colors.contains(color));
    row.dedup();
    row
}

#[test]
fn overview_shows_all_windows_and_goes_to_the_one_tapped() {
    let colors = [RED, GREEN, BLUE];
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let blue = rig.open(BLUE);
    open_overview(&mut rig);
    // One row, with the current window in the middle and a part of the one before.
    let middle = f64::from(HEIGHT) / 2.0;
    assert_eq!(windows_on(&mut rig, HEIGHT / 2, &colors), [GREEN, BLUE]);
    assert_eq!(middle_of(&mut rig, BLUE).0.round(), 300.0);
    assert!(!blue.focused());

    // It slides, and stops with a window in the middle.
    rig.down(0, 200.0, middle);
    drag(&mut rig, (200.0, middle), (500.0, middle));
    rig.wait(Duration::from_millis(120));
    rig.up(0);
    rig.settle();
    assert_eq!(
        windows_on(&mut rig, HEIGHT / 2, &colors),
        [RED, GREEN, BLUE]
    );
    rig.tap((30.0, middle));
    rig.until("the red window", |rig| {
        rig.all(RED) && red.focused() && !rig.app.monitor.overview.is_showing()
    });
    // The app does not notice any of this.
    assert_eq!(red.events(), Vec::<String>::new());

    // A tap beside the windows goes back.
    open_overview(&mut rig);
    rig.down(0, 2.0, 60.0);
    rig.up(0);
    rig.until("the red window again", |rig| rig.all(RED));

    // So does the swipe that opened it.
    open_overview(&mut rig);
    swipe_from_the_left(&mut rig);
    assert!(!rig.app.monitor.overview.is_open());
    rig.until("the red window once more", |rig| rig.all(RED));

    // After sliding, both go to the window in the middle.
    open_overview(&mut rig);
    rig.down(0, 500.0, middle);
    drag(&mut rig, (500.0, middle), (200.0, middle));
    rig.wait(Duration::from_millis(120));
    rig.up(0);
    rig.settle();
    swipe_from_the_left(&mut rig);
    rig.until("the green window", |rig| rig.all(GREEN) && green.focused());
    rig.app.move_focus(-1);
    rig.until("the red window yet again", |rig| rig.all(RED));

    // Three fingers are a gesture here as well.
    open_overview(&mut rig);
    rig.app.move_focus(1);
    rig.app.leave_overview();
    rig.until("the green window", |rig| rig.all(GREEN) && green.focused());
}

#[test]
fn overview_closes_windows_and_makes_way_for_new_ones() {
    let colors = [RED, GREEN, BLUE];
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let _green = rig.open(GREEN);
    open_overview(&mut rig);
    let middle = f64::from(HEIGHT) / 2.0;
    let x = rig.row().iter().position(|c| *c == RED).unwrap() as f64;
    rig.down(0, x + 20.0, middle);
    for step in 1..=10 {
        rig.motion(0, x + 20.0, middle - 10.0 * f64::from(step));
    }
    rig.up(0);
    rig.until("the red window to be asked", |_| red.events() == ["close"]);
    rig.until("it to go", |rig| {
        windows_on(rig, HEIGHT / 2, &colors) == [GREEN]
    });
    // This one stays open, as if it asked whether to save.
    rig.until("it to come back", |rig| {
        windows_on(rig, HEIGHT / 2, &colors) == [RED, GREEN]
    });
    drop(red);
    rig.until("it to close", |rig| {
        windows_on(rig, HEIGHT / 2, &colors) == [GREEN]
    });
    assert!(rig.app.monitor.overview.is_open());

    let _blue = Client::start(&rig.app, BLUE);
    rig.until("the new window", |rig| rig.all(BLUE));

    // Nothing of it is left on the lock screen or after it.
    open_overview(&mut rig);
    let locker = lock(&mut rig);
    assert!(!rig.app.monitor.overview.is_showing());
    unlock(&locker);
    rig.until("the window", |rig| rig.all(BLUE));
}

/// The middle of what shows of a window in the overview.
fn middle_of(rig: &mut Rig, color: u32) -> (f64, f64) {
    let [left, right, top, bottom] = place_of(rig, color);
    (f64::from(left + right) / 2.0, f64::from(top + bottom) / 2.0)
}

/// Move a finger in small steps.
fn drag(rig: &mut Rig, from: (f64, f64), to: (f64, f64)) {
    for step in 1..=20 {
        let part = f64::from(step) / 20.0;
        let between = |a: f64, b: f64| a + (b - a) * part;
        rig.motion(0, between(from.0, to.0), between(from.1, to.1));
    }
}

#[test]
fn windows_can_be_rearranged_in_the_overview() {
    let colors = [RED, GREEN, BLUE];
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let _green = rig.open(GREEN);
    let blue = rig.open(BLUE);
    let order = |rig: &mut Rig| windows_on(rig, HEIGHT / 2, &colors);
    open_overview(&mut rig);
    rig.app.monitor.overview.step(-1.0);
    rig.app.monitor.needs_redraw = true;
    rig.settle();
    assert_eq!(order(&mut rig), [RED, GREEN, BLUE]);

    // Down picks it up at once, and the others make room while it is held.
    let middle = f64::from(HEIGHT) / 2.0;
    let from = middle_of(&mut rig, GREEN);
    rig.down(0, from.0, from.1);
    drag(&mut rig, from, (from.0, from.1 + 40.0));
    drag(&mut rig, (from.0, from.1 + 40.0), (70.0, middle));
    rig.settle();
    assert_eq!(middle_of(&mut rig, RED).0.round(), 300.0);
    rig.up(0);
    rig.settle();
    assert_eq!(order(&mut rig), [GREEN, RED, BLUE]);
    assert!(rig.app.monitor.overview.is_open());

    // Otherwise it needs a moment first, because a swipe up closes a window.
    let from = middle_of(&mut rig, RED);
    rig.down(0, from.0, from.1);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(450) {
        rig.step();
    }
    drag(&mut rig, from, (530.0, middle - 60.0));
    rig.up(0);
    rig.settle();
    assert_eq!(order(&mut rig), [GREEN, BLUE, RED]);
    assert_eq!(blue.events(), Vec::<String>::new());

    // A gesture with more fingers puts it back.
    let from = middle_of(&mut rig, BLUE);
    rig.down(0, from.0, from.1);
    drag(&mut rig, from, (from.0, from.1 + 40.0));
    drag(&mut rig, (from.0, from.1 + 40.0), (70.0, middle));
    rig.down(1, 300.0, 200.0);
    rig.down(2, 350.0, 200.0);
    for finger in 0..3 {
        rig.up(finger);
    }
    rig.settle();
    assert_eq!(order(&mut rig), [GREEN, BLUE, RED]);

    // The strip has the new order, and focus is still on the window that had it.
    rig.app.leave_overview();
    rig.until("the blue window", |rig| rig.all(BLUE) && blue.focused());
    rig.app.move_focus(1);
    rig.until("the red window", |rig| rig.all(RED) && red.focused());
}

#[test]
fn names_show_below_windows_in_the_overview() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    open_overview(&mut rig);
    // Some of the letters below the window are white.
    let has_name = |rig: &mut Rig| {
        let [_, _, _, bottom] = place_of(rig, RED);
        let below = ((bottom + 1) * WIDTH) as usize;
        rig.pixels()[below..].contains(&0xffffff)
    };
    rig.until("the name", has_name);
    let place = place_of(&mut rig, RED);

    rig.app.config.overview.names = tapwm::labels::Names::None;
    rig.app.config.overview.icons = false;
    rig.app.monitor.needs_redraw = true;
    rig.until("no name", |rig| !has_name(rig));
    rig.settle();
    assert!(place_of(&mut rig, RED)[3] > place[3]);
}

#[test]
fn buttons_in_the_overview_pair_windows_and_split_them_apart() {
    let colors = [RED, GREEN, BLUE];
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let _blue = rig.open(BLUE);
    let order = |rig: &mut Rig| windows_on(rig, HEIGHT / 2, &colors);
    let buttons = |rig: &mut Rig| {
        let shown = rig.app.overview_buttons().into_iter();
        shown.map(|shown| shown.button).collect::<Vec<_>>()
    };
    open_overview(&mut rig);
    rig.app.monitor.overview.step(-2.0);
    rig.app.monitor.needs_redraw = true;
    rig.settle();
    assert_eq!(order(&mut rig), [RED, GREEN]);

    tap_button(&mut rig, Button::PairWithNext);
    assert!(rig.app.monitor.overview.is_open());
    assert_eq!(rig.app.monitor.strip.pages().len(), 2);
    assert_eq!(order(&mut rig), [RED, GREEN, BLUE]);
    rig.until("the apps to notice", |_| {
        red.size().0 < WIDTH / 2 && green.size().0 < WIDTH / 2
    });
    // The pair is in the middle. There is nothing to pin it to, and nothing to pair the last with.
    let (left, right) = (middle_of(&mut rig, RED).0, middle_of(&mut rig, GREEN).0);
    assert!((left + right - f64::from(WIDTH)).abs() < 3.0);
    assert_eq!(buttons(&mut rig), [Button::SplitApart]);

    tap_button(&mut rig, Button::SplitApart);
    assert_eq!(rig.app.monitor.strip.pages().len(), 3);
    assert_eq!(order(&mut rig), [RED, GREEN]);
    assert_eq!(middle_of(&mut rig, RED).0.round(), 300.0);

    // While a window is moved, the order is not certain.
    let from = middle_of(&mut rig, RED);
    rig.down(0, from.0, from.1);
    drag(&mut rig, from, (from.0, from.1 + 40.0));
    assert_eq!(buttons(&mut rig), []);
    rig.up(0);
    rig.settle();
    assert_eq!(
        buttons(&mut rig),
        [Button::PairWithNext, Button::PairWithNext]
    );

    // A slide that begins on a button is only a slide.
    let place = rig.app.overview_buttons()[0].place;
    let from = (place.loc.x + 20.0, place.loc.y + 20.0);
    rig.down(0, from.0, from.1);
    drag(&mut rig, from, (from.0 - 200.0, from.1));
    rig.up(0);
    rig.settle();
    assert_eq!(rig.app.monitor.strip.pages().len(), 3);
    assert!(rig.app.monitor.overview.is_open());

    let room = place_of(&mut rig, GREEN)[3];
    rig.app.config.overview.buttons = false;
    rig.app.monitor.needs_redraw = true;
    rig.settle();
    assert_eq!(buttons(&mut rig), []);
    assert!(place_of(&mut rig, GREEN)[3] > room);
}

#[test]
fn panels_show_one_workspace_for_each_screenful() {
    let mut rig = Rig::new(1);
    let panel = Client::start_as(&rig.app, 0, Kind::Indicators);
    let shows = |rig: &mut Rig, wanted: &str| {
        rig.until(wanted, |_| {
            panel.events().last().is_some_and(|e| e == wanted)
        });
    };
    shows(&mut rig, "1*");
    let _red = rig.open(RED);
    let _green = rig.open(GREEN);
    let blue = rig.open(BLUE);
    shows(&mut rig, "1 2 3*");

    open_overview(&mut rig);
    panel.run(|state, _| {
        state.shell.indicators[0].0.activate();
        state.shell.workspaces.as_ref().unwrap().commit();
    });
    shows(&mut rig, "1* 2 3");
    rig.until("the red window", |rig| rig.all(RED));

    // Two windows side by side are one screenful.
    rig.app.monitor.strip.toggle_split(rig.app.now());
    shows(&mut rig, "1* 2");
    rig.app.monitor.strip.toggle_split(rig.app.now());
    drop(blue);
    shows(&mut rig, "1* 2");
    // One that starts later gets the same.
    let late = Client::start_as(&rig.app, 0, Kind::Indicators);
    rig.until("the late panel", |_| late.events().contains(&"1* 2".into()));
}

#[test]
fn overview_shows_dialogs_over_their_window() {
    let colors = [RED, GREEN, BLUE];
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let dialog = open_dialog(&mut rig, GREEN, Dialog::Fixed);
    let blue = rig.open(BLUE);
    open_overview(&mut rig);
    // There is room for buttons below, so the middle of the windows is above that of the screen.
    let row = HEIGHT / 2 - 30;
    // Go back by one, so that the whole dialog shows.
    rig.app.monitor.overview.step(-1.0);
    rig.app.monitor.needs_redraw = true;
    rig.settle();
    assert_eq!(windows_on(&mut rig, row, &colors), [RED, GREEN, RED, BLUE]);
    let [left, right, top, bottom] = place_of(&mut rig, GREEN);
    let (width, height) = (right - left, bottom - top);
    assert!(
        width < 130 && (width - 2 * height).abs() < 4,
        "{width} {height}"
    );
    assert!(!blue.focused());

    rig.down(0, f64::from(left + 5), f64::from(top + 5));
    rig.up(0);
    rig.until("the dialog", |rig| {
        dialog.focused() && !rig.app.monitor.overview.is_showing()
    });
    rig.settle();
    assert_eq!(place_of(&mut rig, GREEN), [200, 399, 150, 249]);
}

#[test]
fn each_monitor_has_its_own_windows() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let monitor = rig.plug("A");
    rig.until("the monitor", |rig| rig.colors_of(monitor) == [BACKGROUND]);
    assert_eq!(rig.colors(), [GREEN]);

    // With the keyboard, a window goes there and takes the focus along.
    rig.command(Command::Action(ActionKind::MoveToMonitor));
    rig.until("the window to move", |rig| {
        rig.colors_of(monitor) == [GREEN] && rig.colors() == [RED] && green.focused()
    });
    assert_eq!(green.size(), MONITOR);
    // New windows open where the focus is.
    let blue = Client::start(&rig.app, BLUE);
    rig.until("the new window", |rig| rig.colors_of(monitor) == [BLUE]);
    rig.until("focus", |_| blue.focused());
    assert_eq!(rig.colors(), [RED]);
    // Each strip moves by itself.
    rig.command(Command::Action(ActionKind::FocusLeft));
    rig.until("the one before", |rig| rig.colors_of(monitor) == [GREEN]);
    assert_eq!(rig.colors(), [RED]);

    // The focus follows a touch, or a key.
    rig.tap((100.0, 100.0));
    rig.until("focus", |_| red.focused() && !green.focused());
    rig.command(Command::Action(ActionKind::NextMonitor));
    rig.until("focus", |_| green.focused() && !red.focused());
    rig.command(Command::Action(ActionKind::NextMonitor));
    rig.until("focus", |_| red.focused());

    // Taskbars know all windows, and can go to any of them.
    let taskbar = Client::start_as(&rig.app, 0, Kind::Taskbar);
    rig.until("the list", |_| taskbar.windows().len() == 3);
    taskbar.log.lock().unwrap().switch_to = Some(format!("{BLUE:06x}"));
    rig.until("the chosen window", |rig| {
        rig.colors_of(monitor) == [BLUE] && blue.focused()
    });
    assert_eq!(rig.colors(), [RED]);

    // One of two windows that share a screen can go alone.
    rig.command(Command::Action(ActionKind::Split));
    rig.until("both", |rig| rig.colors_of(monitor).len() >= 2);
    rig.command(Command::Action(ActionKind::MoveToMonitor));
    rig.until("the window to move", |rig| {
        rig.colors() == [BLUE] && rig.colors_of(monitor) == [GREEN] && blue.focused()
    });
}

#[test]
fn windows_can_be_dragged_to_a_monitor_and_back() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    let monitor = rig.plug("A");
    rig.settle();
    open_overview(&mut rig);
    // The monitor has a part at the right, where it is.
    let zone = (f64::from(WIDTH) * 0.88, f64::from(HEIGHT) / 2.0);
    let from = middle_of(&mut rig, GREEN);
    rig.down(0, from.0, from.1);
    // Sideways would slide the row, so down at first.
    drag(&mut rig, from, (from.0, from.1 + 40.0));
    drag(&mut rig, (from.0, from.1 + 40.0), zone);
    rig.settle();
    // Nothing happens before the finger lets go.
    assert_eq!(rig.colors_of(monitor), [BACKGROUND]);
    rig.up(0);
    rig.until("the window to move", |rig| {
        rig.colors_of(monitor) == [GREEN]
    });
    rig.settle();
    assert_eq!(green.size(), MONITOR);
    assert!(rig.app.monitor.overview.is_open());
    // It shows there now, in the shape that it has on the monitor.
    let [left, right, top, bottom] = place_of(&mut rig, GREEN);
    assert!(left > WIDTH * 3 / 4, "{left}");
    assert!((right - left) > 2 * (bottom - top));

    // It can be pulled back the same way.
    let (from, to) = (middle_of(&mut rig, GREEN), middle_of(&mut rig, RED));
    rig.down(0, from.0, from.1);
    drag(&mut rig, from, to);
    rig.up(0);
    rig.until("the window to come back", |rig| {
        rig.colors_of(monitor) == [BACKGROUND]
    });
    rig.settle();
    assert!(place_of(&mut rig, GREEN)[1] < WIDTH * 3 / 4);

    // A tap on one that is there goes to it.
    let from = middle_of(&mut rig, RED);
    rig.down(0, from.0, from.1);
    // Sideways would slide the row, so down at first.
    drag(&mut rig, from, (from.0, from.1 + 40.0));
    drag(&mut rig, (from.0, from.1 + 40.0), zone);
    rig.up(0);
    rig.settle();
    let at = middle_of(&mut rig, RED);
    rig.tap(at);
    rig.until("the window on the monitor", |rig| {
        red.focused() && !rig.app.monitor.overview.is_showing()
    });
    assert_eq!(rig.colors_of(monitor), [RED]);
    rig.until("the tablet", |rig| rig.all(GREEN));

    // So does one beside them.
    open_overview(&mut rig);
    rig.until("the tablet", |_| !red.focused());
    rig.tap((zone.0, f64::from(HEIGHT) - 30.0));
    rig.until("the monitor", |_| red.focused());
}

#[test]
fn the_mouse_goes_from_one_monitor_to_the_other() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.settle();
    rig.command(Command::Action(ActionKind::NextMonitor));
    let green = Client::start(&rig.app, GREEN);
    rig.until("the second window", |rig| {
        rig.colors_of(monitor) == [GREEN] && green.focused()
    });

    // It stops at the outer edges.
    rig.mouse_to(300.0, 200.0);
    rig.mouse_by(-1000.0, 0.0);
    assert_eq!(rig.app.pointer.current_location().x, 0.0);
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("the first window", |_| red.focused());
    // Moving over does not change the focus yet, but a click does.
    rig.mouse_to(700.0, 200.0);
    rig.settle();
    assert!(red.focused());
    let under = rig.app.pointer.current_focus();
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_button(ButtonState::Released);
    rig.until("the second window", |_| green.focused());
    let window = rig.app.monitor.strip.focused().and_then(|w| w.wl_surface());
    assert_eq!(under, window.map(|surface| surface.into_owned()));
    rig.mouse_by(5000.0, 0.0);
    assert_eq!(rig.app.pointer.current_location().x, 1499.0);

    // In the overview, a window can be dragged across the edge.
    rig.mouse_to(300.0, 200.0);
    open_overview(&mut rig);
    let (x, y) = middle_of(&mut rig, RED);
    rig.mouse_to(x, y);
    rig.mouse_button(ButtonState::Pressed);
    rig.mouse_to(x, y + 30.0);
    rig.mouse_to(900.0, 200.0);
    rig.mouse_button(ButtonState::Released);
    rig.until("the window to move", |rig| {
        let monitor = rig.app.monitor_ids()[1];
        rig.app.on(monitor, |app| app.monitor.strip.items().count()) == Some(2)
    });
}

#[test]
fn windows_return_when_a_monitor_does() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.command(Command::Action(ActionKind::NextMonitor));
    let green = Client::start(&rig.app, GREEN);
    rig.until("the first window", |rig| rig.colors_of(monitor) == [GREEN]);
    let blue = Client::start(&rig.app, BLUE);
    rig.until("the second window", |rig| {
        rig.colors_of(monitor) == [BLUE] && blue.focused()
    });
    let dialog = Client::start_as(&rig.app, 0x123456, Kind::Dialog(Dialog::Fixed));
    rig.until("the dialog", |rig| {
        rig.colors_of(monitor).contains(&0x123456) && dialog.focused()
    });

    // Without it, nothing is lost, and the same window has the focus.
    rig.mouse_to(700.0, 200.0);
    backend::headless::disconnect(&mut rig.app, monitor);
    rig.until("the windows on the tablet", |rig| {
        rig.colors().contains(&0x123456) && dialog.focused()
    });
    assert_eq!(blue.size(), (WIDTH, HEIGHT));
    assert_eq!(rig.app.monitor.strip.items().count(), 3);
    assert_eq!(rig.app.pointer.current_location(), (300.0, 200.0).into());

    // Another monitor gets none of them.
    let other = rig.plug("B");
    rig.settle();
    assert_eq!(rig.colors_of(other), [BACKGROUND]);
    backend::headless::disconnect(&mut rig.app, other);
    // One of them closes meanwhile.
    drop(green);
    rig.until("it to close", |rig| {
        rig.app.monitor.strip.items().count() == 2
    });
    let monitor = rig.plug("A");
    // This hides the mouse pointer, which would be in the middle.
    rig.tap((100.0, 100.0));
    rig.until("the windows to return", |rig| {
        rig.colors_of(monitor).contains(&0x123456) && rig.colors() == [RED]
    });
    assert_eq!(blue.size(), MONITOR);
    rig.until("focus", |_| red.focused());

    // The last screen stays, even if it says that it is gone.
    backend::headless::disconnect(&mut rig.app, monitor);
    let tablet = rig.app.tablet;
    backend::headless::disconnect(&mut rig.app, tablet);
    rig.settle();
    assert_eq!(rig.app.monitor_ids(), [tablet]);
}

#[test]
fn monitors_can_mirror_the_tablet() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.settle();
    rig.command(Command::Action(ActionKind::MoveToMonitor));
    rig.until("the window to move", |rig| rig.colors_of(monitor) == [RED]);

    rig.command(Command::Action(ActionKind::Mirror));
    // The tablet has another shape, so there is black at the sides.
    let mirrored = |color| [0, color, 0];
    rig.until("the picture on both", |rig| {
        rig.colors() == [RED] && rig.colors_of(monitor) == mirrored(RED)
    });
    assert_eq!(red.size(), (WIDTH, HEIGHT));
    // It is as high as the monitor and in the middle.
    let row = &rig.pixels_of(monitor)[..MONITOR.0 as usize];
    let red_ones = row.iter().filter(|c| **c == RED).count();
    assert!((448..=450).contains(&red_ones), "{red_ones}");
    assert_eq!((row[224], row[226]), (0, RED));

    // It follows, and there is nowhere to move windows to.
    let green = rig.open(GREEN);
    rig.until("the new window", |rig| {
        rig.colors_of(monitor) == mirrored(GREEN)
    });
    rig.command(Command::Action(ActionKind::MoveToMonitor));
    rig.command(Command::Action(ActionKind::NextMonitor));
    rig.settle();
    assert_eq!(rig.colors(), [GREEN]);
    assert!(green.focused());
    let locker = lock(&mut rig);
    rig.until("the lock screen on both", |rig| {
        rig.colors_of(monitor) == mirrored(BLUE)
    });
    unlock(&locker);
    rig.until("the window", |rig| rig.all(GREEN));

    // The window that was there goes back.
    rig.command(Command::Action(ActionKind::Mirror));
    rig.until("the monitor's own window", |rig| {
        rig.colors_of(monitor) == [RED] && rig.colors() == [GREEN]
    });
    assert_eq!(red.size(), MONITOR);

    rig.command(Command::Action(ActionKind::Mirror));
    backend::headless::disconnect(&mut rig.app, monitor);
    let monitor = rig.plug("A");
    rig.until("the mirror after plugging it in again", |rig| {
        rig.colors_of(monitor) == mirrored(GREEN)
    });
}

#[test]
fn monitor_settings_apply_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut rig = Rig::new(1);
    std::fs::write(&path, "[monitors]\nscale = 1.5\nposition = 'left'").unwrap();
    rig.app.watch_config(path.clone());
    let _red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.command(Command::Action(ActionKind::NextMonitor));
    let green = Client::start(&rig.app, GREEN);
    rig.until("the window", |_| green.size() == (600, 200));
    rig.mouse_to(-100.0, 200.0);
    assert_eq!(rig.app.pointer_on, monitor);

    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&path, "[monitors]\nscale = 1.0\nposition = 'above'").unwrap();
    rig.until("the new size", |_| green.size() == MONITOR);
    // It is still on the monitor.
    let at = rig.app.pointer.current_location();
    assert!(at.y < 0.0, "{at:?}");

    std::fs::write(&path, "[monitors]\nmode = 'mirror'").unwrap();
    // This also hides the mouse pointer.
    rig.until("the setting", |rig| !rig.app.mirrors.is_empty());
    rig.tap((100.0, 100.0));
    rig.until("the mirror", |rig| {
        rig.colors_of(monitor) == [0, GREEN, 0] && green.size() == (WIDTH, HEIGHT)
    });
}

#[test]
fn the_lock_screen_covers_every_monitor() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.command(Command::Action(ActionKind::NextMonitor));
    let green = Client::start(&rig.app, GREEN);
    rig.until("the windows", |rig| rig.colors_of(monitor) == [GREEN]);

    let locker = Client::start_as(&rig.app, BLUE, Kind::Locker);
    rig.until("the lock", |_| locker.events() == ["locked"]);
    // Nothing may show anywhere once the program was told so.
    assert!(rig.all(BLUE));
    assert_eq!(rig.colors_of(monitor), [BLUE]);
    rig.until("focus", |_| locker.focused() && !green.focused());
    rig.command(Command::Action(ActionKind::MoveToMonitor));
    rig.command(Command::Action(ActionKind::Mirror));
    rig.tap((100.0, 100.0));
    rig.settle();
    assert_eq!(rig.colors_of(monitor), [BLUE]);

    // The lock program does not know about this one yet.
    let other = rig.plug("B");
    rig.settle();
    assert_eq!(rig.colors_of(other), [BACKGROUND]);
    // Taking a monitor away does not unlock the rest.
    backend::headless::disconnect(&mut rig.app, monitor);
    rig.settle();
    assert!(rig.all(BLUE));
    assert_eq!(rig.colors_of(other), [BACKGROUND]);

    unlock(&locker);
    rig.until("the windows", |rig| rig.all(GREEN));
    rig.until("the monitor", |rig| rig.colors_of(other) == [BACKGROUND]);
}

#[test]
fn the_on_screen_keyboard_types_into_windows_on_a_monitor() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, own_tapboard()).unwrap();
    let mut rig = Rig::new(1);
    rig.app.watch_config(path);
    let red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.settle();
    rig.command(Command::Action(ActionKind::NextMonitor));
    let green = Client::start(&rig.app, GREEN);
    rig.until("the window", |rig| {
        rig.colors_of(monitor) == [GREEN] && green.focused()
    });
    // The one in use is the monitor, but the keyboard is where it can be touched.
    let before = green.size();
    rig.app.toggle_on_screen_keyboard();
    rig.until("the keyboard", shows_tapboard);
    let at = key(&tapboard::config::Config::default(), "a");
    rig.tap(at);
    rig.until("the typing", |_| {
        green.log.lock().unwrap().keys == ["0 +30", "0 -30"]
    });
    assert!(green.focused() && !red.focused());
    assert_eq!(green.size(), before);
    assert_eq!(red.log.lock().unwrap().keys, Vec::<String>::new());
}

#[test]
fn panels_and_dialogs_open_on_the_right_monitor() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let monitor = rig.plug("A");
    rig.settle();
    rig.command(Command::Action(ActionKind::NextMonitor));
    let _green = Client::start(&rig.app, GREEN);
    rig.until("the window", |rig| rig.colors_of(monitor) == [GREEN]);

    // One that does not say where it belongs goes to the screen in use.
    let panel = Client::start_as(&rig.app, BLUE, Kind::Panel);
    rig.until("the panel", |rig| rig.pixels_of(monitor)[0] == BLUE);
    assert!(rig.all(RED));
    assert_eq!(panel.size(), (MONITOR.0, 40));
    // It is closed together with the monitor.
    let indicators = Client::start_as(&rig.app, 0, Kind::Indicators);
    rig.until("the workspaces of both", |_| {
        indicators.events().last().is_some_and(|e| e == "1* 1*")
    });
    backend::headless::disconnect(&mut rig.app, monitor);
    rig.until("the panel to go", |_| panel.events() == ["closed"]);
    rig.until("the workspaces of the tablet", |_| {
        indicators.events().last().is_some_and(|e| e == "1 2*")
    });
    assert_eq!(red.size(), (WIDTH, HEIGHT));
}
