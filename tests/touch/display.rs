use super::*;

#[test]
fn first_touch_only_turns_the_screen_on() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    shell.run(|state, qh| {
        let power = state.shell.power.as_ref().unwrap();
        let switch = power.get_output_power(&state.outputs[0], qh, ());
        switch.set_mode(zwlr_output_power_v1::Mode::Off);
    });
    rig.until("the screen to go off", |rig| {
        shell
            .events()
            .ends_with(&["screen On".into(), "screen Off".into()])
            && rig.all(BACKGROUND)
    });
    rig.down(0, 300.0, 200.0);
    rig.up(0);
    rig.until("the screen to go on", |rig| {
        shell.events().last().unwrap() == "screen On" && rig.all(RED)
    });
    rig.down(0, 100.0, 100.0);
    rig.up(0);
    rig.until("the second touch", |_| red.events().len() >= 2);
    assert_eq!(red.events(), ["down 0 100 100", "up 0"]);
}

#[test]
fn display_settings_can_change_scale_and_rotation() {
    use wl_output::Transform;
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    rig.until("the scale", |_| shell.events() == ["scale 1", "Normal"]);
    let configure = |scale: f64, transform: Transform| {
        shell.run(move |state, qh| {
            let settings = state.shell.settings.as_ref().unwrap();
            let configuration = settings.create_configuration(state.shell.serial, qh, ());
            let head = configuration.enable_head(state.shell.head.as_ref().unwrap(), qh, ());
            head.set_scale(scale);
            head.set_transform(transform);
            configuration.apply();
        });
    };
    configure(2.0, Transform::Normal);
    rig.until("the new scale", |rig| {
        // Drawing without a graphics chip blurs the edges of enlarged windows.
        red.size() == (WIDTH / 2, HEIGHT / 2)
            && rig.color_at(300, 200) == RED
            && shell.events().len() == 5
    });
    assert!(shell.events().contains(&"scale 2".into()));
    assert!(shell.events().contains(&"Succeeded".into()));
    for (scale, transform) in [(1.0, Transform::Flipped), (100.0, Transform::Normal)] {
        let before = shell.events().len();
        configure(scale, transform);
        rig.until("the refusal", |_| shell.events().len() > before);
        assert_eq!(shell.events().last().unwrap(), "Failed");
    }
    assert_eq!(red.size(), (WIDTH / 2, HEIGHT / 2));
    configure(2.0, Transform::_90);
    rig.until("the turned window", |rig| {
        red.size() == (HEIGHT / 2, WIDTH / 2)
            && rig.color_at(300, 200) == RED
            && shell.events().contains(&"_90".into())
    });
}

#[test]
fn screen_turns_with_the_tablet() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let panel = Client::start_as(&rig.app, GREEN, Kind::Panel);
    rig.until("the panel", |rig| rig.color_at(300, 0) == GREEN);

    // The left side is up now, so the panel goes there.
    rig.app.tablet_turned("left-up");
    rig.until("the turned screen", |rig| {
        rig.colors() == [GREEN, RED] && red.size() == (HEIGHT, WIDTH - 40)
    });
    assert_eq!(panel.size().0, HEIGHT);
    assert_eq!(rig.row().iter().filter(|c| **c == GREEN).count(), 40);
    // What is the top left corner now was the bottom left one.
    let corner = |rig: &Rig| rig.app.from_panel(|size| (0.0, f64::from(size.h)).into());
    assert_eq!(corner(&rig), (0.0, 0.0).into());

    rig.app.tablet_turned("undefined");
    rig.settle();
    assert_eq!(rig.colors(), [GREEN, RED]);
    rig.app.tablet_turned("right-up");
    rig.until("the other way round", |rig| rig.colors() == [RED, GREEN]);
    rig.app.tablet_turned("bottom-up");
    rig.until("upside down", |rig| {
        rig.color_at(300, HEIGHT - 1) == GREEN && rig.colors() == [RED]
    });
    assert_eq!(corner(&rig), (f64::from(WIDTH), 0.0).into());
    assert_eq!(red.size(), (WIDTH, HEIGHT - 40));
}

#[test]
fn screen_turns_only_without_a_keyboard_and_unless_it_is_locked() {
    let turned = |rig: &Rig| rig.app.output_size() == (HEIGHT, WIDTH).into();
    let mut rig = Rig::new(1);
    rig.app.config.on_screen_keyboard.clear();
    rig.app.keyboard_added("cover".into());
    rig.app.check_keyboards();
    rig.app.tablet_turned("left-up");
    assert!(!turned(&rig));
    rig.app.keyboard_removed("cover");
    rig.until("the keyboard to be gone", |rig| turned(rig));
    rig.app.keyboard_added("cover".into());
    rig.until("the keyboard to be back", |rig| !turned(rig));

    // Turned by hand, it stays that way.
    rig.command(Command::Action(ActionKind::Rotate));
    assert!(turned(&rig));
    rig.app.keyboard_removed("cover");
    rig.settle();
    rig.app.tablet_turned("normal");
    assert!(turned(&rig));
    rig.command(Command::Action(ActionKind::RotationLock));
    assert!(!turned(&rig));
    rig.command(Command::Action(ActionKind::RotationLock));
    rig.app.tablet_turned("left-up");
    assert!(!turned(&rig));
}

#[test]
fn everything_fits_a_screen_that_turns_meanwhile() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    // In the middle of a swipe.
    rig.three_finger_drag(200.0);
    rig.app.tablet_turned("left-up");
    rig.until("the swipe to be over", |rig| rig.all(GREEN));
    rig.lift();
    assert_eq!(green.size(), (HEIGHT, WIDTH));

    // In the overview.
    rig.command(Command::Action(ActionKind::Overview));
    rig.until("both small windows", |rig| {
        let pixels = rig.pixels();
        [RED, GREEN].iter().all(|c| pixels.contains(c))
    });
    rig.app.tablet_turned("normal");
    rig.command(Command::Action(ActionKind::Overview));
    rig.until("the window to fill the screen", |rig| rig.all(GREEN));
    assert_eq!(
        (red.size(), green.size()),
        ((WIDTH, HEIGHT), (WIDTH, HEIGHT))
    );

    // On the lock screen.
    let locker = lock(&mut rig);
    rig.app.tablet_turned("right-up");
    rig.until("the lock screen to fit", |rig| {
        locker.size() == (HEIGHT, WIDTH) && rig.all(BLUE)
    });
}

#[test]
fn screenshots_show_what_is_on_the_screen() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    let take = |rig: &mut Rig| {
        let before = shell.events().len();
        shell.run(|state, qh| {
            let screenshots = state.shell.screenshots.as_ref().unwrap();
            screenshots.capture_output(0, &state.outputs[0], qh, ());
        });
        rig.until("the picture", |_| shell.events().len() > before);
        shell.events().last().unwrap().clone()
    };
    rig.settle();
    assert_eq!(take(&mut rig), "picture ff0000");
    let locker = lock(&mut rig);
    assert_eq!(take(&mut rig), "no picture");
    unlock(&locker);
    rig.until("the window", |rig| {
        !rig.app.lock.is_locked() && rig.all(RED)
    });
    assert_eq!(take(&mut rig), "picture ff0000");
}

/// Give a client another color.
fn repaint(client: &Client, color: u32) {
    client.run(move |state, qh| {
        state.color = color;
        state.draw(qh);
    });
}

/// What a client noted about pictures. It also hears about the display settings.
fn picture_events(client: &Client) -> Vec<String> {
    let kinds = ["asked", "changed", "picture", "record", "failed"];
    let about_pictures = |event: &String| kinds.iter().any(|kind| event.starts_with(kind));
    client.events().into_iter().filter(about_pictures).collect()
}

/// A program that records the screen into one buffer.
struct Recorder(Client);

impl Recorder {
    /// Bigger than any color.
    const UNTOUCHED: u32 = 0x7700_0000;

    fn start(rig: &mut Rig) -> Self {
        Self::start_on(rig, 0)
    }

    /// Record a screen, which has to be as large as the tablet's.
    fn start_on(rig: &mut Rig, screen: usize) -> Self {
        let client = Client::start_as(&rig.app, 0, Kind::Shell);
        client.run(move |state, qh| {
            let sources = state.shell.sources.as_ref().unwrap();
            let source = sources.create_source(&state.outputs[screen], qh, ());
            let recorder = state.shell.recorder.as_ref().unwrap();
            let session = recorder.create_session(&source, Recording::empty(), qh, ());
            state.shell.recording = Some(session);
        });
        rig.until("the size of the recording", |_| {
            !picture_events(&client).is_empty()
        });
        assert_eq!(
            picture_events(&client),
            [format!("recording {WIDTH}x{HEIGHT}")]
        );
        Self(client)
    }

    /// Ask for the next picture, in a buffer that is out of date in one place.
    fn ask(&self, (x, y, w, h): (i32, i32, i32, i32)) {
        self.0.log.lock().unwrap().events.clear();
        self.0.run(move |state, qh| {
            let (buffer, file) = state.shell.buffer.as_ref().unwrap();
            let pixels = Self::UNTOUCHED
                .to_le_bytes()
                .repeat((WIDTH * HEIGHT) as usize);
            std::os::unix::fs::FileExt::write_all_at(file, &pixels, 0).unwrap();
            let session = state.shell.recording.as_ref().unwrap();
            let frame = session.create_frame(qh, ());
            frame.attach_buffer(buffer);
            if w > 0 {
                frame.damage_buffer(x, y, w, h);
            }
            frame.capture();
            state.note("asked".into());
        });
    }

    /// What changed in the picture, once it is there.
    fn changed(&self, rig: &mut Rig) -> Vec<String> {
        let mut events = Vec::new();
        rig.until("the next picture", |_| {
            events = picture_events(&self.0);
            events.last().is_some_and(|last| last == "recorded")
        });
        events[1..events.len() - 1].to_vec()
    }

    fn pixels(&self, rig: &mut Rig) -> Vec<u32> {
        let pixels = Arc::new(Mutex::new(Vec::new()));
        let result = pixels.clone();
        self.0.run(move |state, _| {
            let (_, file) = state.shell.buffer.as_ref().unwrap();
            let mut bytes = vec![0; (WIDTH * HEIGHT * 4) as usize];
            std::os::unix::fs::FileExt::read_exact_at(file, &mut bytes, 0).unwrap();
            *result.lock().unwrap() = bytes
                .chunks_exact(4)
                .map(|p| u32::from_le_bytes(p.try_into().unwrap()))
                .map(|p| {
                    if p == Self::UNTOUCHED {
                        p
                    } else {
                        p & 0x00ff_ffff
                    }
                })
                .collect();
        });
        rig.until("the recorder", |_| !pixels.lock().unwrap().is_empty());
        let pixels = pixels.lock().unwrap().clone();
        pixels
    }
}

const ALL: (i32, i32, i32, i32) = (0, 0, WIDTH, HEIGHT);

const UP_TO_DATE: (i32, i32, i32, i32) = (0, 0, 0, 0);

#[test]
fn recordings_only_get_what_changed() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let panel = Client::start_as(&rig.app, GREEN, Kind::Panel);
    rig.until("the panel", |rig| rig.color_at(300, 20) == GREEN);
    rig.settle();

    // The first picture comes at once.
    let recorder = Recorder::start(&mut rig);
    recorder.ask(ALL);
    assert_eq!(recorder.changed(&mut rig), ["changed 0,0 600x400"]);
    assert_eq!(recorder.pixels(&mut rig), rig.pixels());

    // The next one waits for a change, not just for another frame.
    recorder.ask(UP_TO_DATE);
    rig.settle();
    rig.app.monitor.needs_redraw = true;
    rig.settle();
    assert_eq!(picture_events(&recorder.0), ["asked"]);
    repaint(&panel, BLUE);
    assert_eq!(recorder.changed(&mut rig), ["changed 0,0 600x40"]);
    let pixels = recorder.pixels(&mut rig);
    let (top, rest) = pixels.split_at((WIDTH * 40) as usize);
    assert!(top.iter().all(|color| *color == BLUE));
    assert!(rest.iter().all(|color| *color == Recorder::UNTOUCHED));

    // A program with several buffers says what the next one has missed.
    repaint(&panel, GREEN);
    rig.settle();
    recorder.ask((10, 100, 20, 30));
    assert_eq!(recorder.changed(&mut rig), ["changed 0,0 600x40"]);
    let pixels = recorder.pixels(&mut rig);
    let at = |x: i32, y: i32| pixels[(y * WIDTH + x) as usize];
    assert_eq!((at(0, 0), at(599, 39)), (GREEN, GREEN));
    assert_eq!((at(10, 100), at(29, 129)), (RED, RED));
    for (x, y) in [(9, 100), (10, 99), (30, 129), (29, 130)] {
        assert_eq!(at(x, y), Recorder::UNTOUCHED);
    }
}

#[test]
fn recordings_of_two_screens_are_kept_apart() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let monitor = backend::headless::connect(&mut rig.app, "A", (WIDTH, HEIGHT)).unwrap();
    rig.command(Command::Action(ActionKind::NextMonitor));
    let green = Client::start(&rig.app, GREEN);
    let has_only = |pixels: Vec<u32>, color: u32| pixels.iter().all(|c| *c == color);
    rig.until("the window on the monitor", |rig| {
        has_only(rig.pixels_of(monitor), GREEN)
    });
    rig.settle();

    let (tablet, other) = (Recorder::start(&mut rig), Recorder::start_on(&mut rig, 1));
    for (recorder, color) in [(&tablet, RED), (&other, GREEN)] {
        recorder.ask(ALL);
        assert_eq!(recorder.changed(&mut rig), ["changed 0,0 600x400"]);
        assert!(has_only(recorder.pixels(&mut rig), color));
        recorder.ask(UP_TO_DATE);
    }
    // A change on one is nothing new for the other.
    repaint(&green, BLUE);
    assert_eq!(other.changed(&mut rig), ["changed 0,0 600x400"]);
    assert!(has_only(other.pixels(&mut rig), BLUE));
    rig.settle();
    assert_eq!(picture_events(&tablet.0), ["asked"]);
    repaint(&red, GREEN);
    assert_eq!(tablet.changed(&mut rig), ["changed 0,0 600x400"]);
    assert!(has_only(tablet.pixels(&mut rig), GREEN));

    // Older programs ask for both in the same way.
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    let ask = |screen: usize| {
        shell.log.lock().unwrap().events.clear();
        shell.run(move |state, qh| {
            state.shell.wait = true;
            let screenshots = state.shell.screenshots.as_ref().unwrap();
            screenshots.capture_output(0, &state.outputs[screen], qh, ());
            state.note("asked".into());
        });
    };
    for (screen, picture) in [(0, "picture 00ff00"), (1, "picture 0000ff")] {
        ask(screen);
        rig.until("the picture", |_| {
            picture_events(&shell).last().is_some_and(|e| e == picture)
        });
    }
    ask(0);
    rig.settle();
    assert_eq!(picture_events(&shell), ["asked"]);

    // One of a screen that is unplugged ends.
    other.ask(UP_TO_DATE);
    backend::headless::disconnect(&mut rig.app, monitor);
    rig.until("the end", |_| picture_events(&other.0).len() > 1);
    assert!(!picture_events(&other.0).contains(&"recorded".to_string()));
}

#[test]
fn recordings_follow_a_turned_screen() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let panel = Client::start_as(&rig.app, GREEN, Kind::Panel);
    rig.until("the panel", |rig| rig.color_at(300, 20) == GREEN);
    rig.settle();
    let recorder = Recorder::start(&mut rig);
    for side_up in ["right-up", "bottom-up", "left-up"] {
        rig.app.tablet_turned(side_up);
        repaint(&panel, GREEN);
        rig.settle();
        recorder.ask(ALL);
        assert_eq!(recorder.changed(&mut rig), ["changed 0,0 600x400"]);
        assert_eq!(recorder.pixels(&mut rig), rig.pixels(), "{side_up}");

        recorder.ask(UP_TO_DATE);
        repaint(&panel, BLUE);
        let area = match side_up {
            "bottom-up" => "changed 0,360 600x40",
            "right-up" => "changed 560,0 40x400",
            _ => "changed 0,0 40x400",
        };
        assert_eq!(recorder.changed(&mut rig), [area], "{side_up}");
        // Only what changed is there, and that is where the screen has it.
        for (recorded, shown) in recorder.pixels(&mut rig).into_iter().zip(rig.pixels()) {
            let expected = if shown == BLUE {
                BLUE
            } else {
                Recorder::UNTOUCHED
            };
            assert_eq!(recorded, expected, "{side_up}");
        }
    }
}

#[test]
fn older_recorders_also_wait_for_changes() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let panel = Client::start_as(&rig.app, GREEN, Kind::Panel);
    rig.until("the panel", |rig| rig.color_at(300, 20) == GREEN);
    rig.settle();
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    let ask = || {
        shell.log.lock().unwrap().events.clear();
        shell.run(|state, qh| {
            state.shell.wait = true;
            let screenshots = state.shell.screenshots.as_ref().unwrap();
            screenshots.capture_output(0, &state.outputs[0], qh, ());
            state.note("asked".into());
        });
    };
    let done = |shell: &Client| {
        picture_events(shell)
            .iter()
            .any(|e| e.starts_with("picture"))
    };
    ask();
    rig.until("the first picture", |_| done(&shell));
    let first = ["asked", "changed 0,0 600x400", "picture 00ff00"];
    assert_eq!(picture_events(&shell), first);

    ask();
    rig.settle();
    rig.app.monitor.needs_redraw = true;
    rig.settle();
    assert_eq!(picture_events(&shell), ["asked"]);
    repaint(&panel, BLUE);
    rig.until("the second picture", |_| done(&shell));
    let second = ["asked", "changed 0,0 600x40", "picture 0000ff"];
    assert_eq!(picture_events(&shell), second);
}

#[test]
fn a_part_of_a_turned_screen_can_be_captured() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let _panel = Client::start_as(&rig.app, GREEN, Kind::Panel);
    rig.until("the panel", |rig| rig.color_at(300, 20) == GREEN);
    let shell = Client::start_as(&rig.app, 0, Kind::Shell);
    for side_up in ["normal", "right-up", "bottom-up", "left-up"] {
        rig.app.tablet_turned(side_up);
        rig.settle();
        for (y, picture) in [(10, "picture 00ff00"), (60, "picture ff0000")] {
            shell.log.lock().unwrap().events.clear();
            shell.run(move |state, qh| {
                let screenshots = state.shell.screenshots.as_ref().unwrap();
                let output = &state.outputs[0];
                screenshots.capture_output_region(0, output, 5, y, 25, 25, qh, ());
                state.note("asked".into());
            });
            rig.until("the picture", |_| picture_events(&shell).len() > 1);
            assert_eq!(picture_events(&shell), ["asked", picture], "{side_up}");
        }
    }
}

#[test]
fn clipboard_managers_see_what_is_copied() {
    let mut rig = Rig::new(1);
    let manager = Client::start_as(&rig.app, 0, Kind::Shell);
    let copier = Client::start_as(&rig.app, 0, Kind::Shell);
    let get_device = |state: &ClientState, qh: &QueueHandle<ClientState>| {
        let clipboard = state.shell.clipboard.as_ref().unwrap();
        clipboard.get_data_device(state.seat.as_ref().unwrap(), qh, ())
    };
    manager.run(move |state, qh| {
        get_device(state, qh);
        state.note("listening".into());
    });
    rig.until("the clipboard manager", |_| {
        manager.events().contains(&"listening".into())
    });
    copier.run(move |state, qh| {
        let clipboard = state.shell.clipboard.as_ref().unwrap();
        let source = clipboard.create_data_source(qh, ());
        source.offer("text/plain".into());
        get_device(state, qh).set_selection(Some(&source));
    });
    rig.until("the copy", |_| {
        manager.events().contains(&"copied text/plain".into())
    });
}

#[test]
fn old_picture_fades_when_the_screen_turns() {
    for scale in [1.0, 1.5, 2.0] {
        let mut rig = Rig::new(1);
        let _red = rig.open(RED);
        let output = rig.app.monitor.output.clone().unwrap();
        output.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
        rig.app.output_resized();
        let _panel = Client::start_as(&rig.app, GREEN, Kind::Panel);
        rig.until("the panel", |rig| rig.color_at(300, 10) == GREEN);
        rig.settle();
        rig.animate("[animations.rotation]\nduration = 400\ncurve = 'linear'");
        let before = rig.pixels();
        rig.app.tablet_turned("left-up");
        rig.step();
        // It has not turned along.
        assert!(rig.pixels() == before);
        rig.until("the new picture to shine through", |rig| {
            let [red, green, _] = mix(rig.color_at(20, 200));
            red > 10 && green > 10
        });
        rig.until("the new picture", |rig| {
            (rig.color_at(20, 200), rig.color_at(300, 200)) == (GREEN, RED)
        });

        // Nothing of it may be left on the lock screen.
        rig.app.tablet_turned("normal");
        rig.step();
        let _locker = lock(&mut rig);
        assert_eq!(rig.color_at(300, 200), BLUE);
    }
}

/// Whether a dot is around this point. Its middle is see-through and its rim is not.
fn dot_at(rig: &mut Rig, x: i32, y: i32, color: u32) -> bool {
    let middle = rig.color_at(x, y);
    let ring = rig.color_at(x + 19, y);
    let outside = rig.color_at(x + 26, y);
    middle != color && ring == 0xe5e5e5 && outside == color
}

#[test]
fn touches_show_only_if_the_user_wants_it() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.down(0, 120.0, 80.0);
    rig.settle();
    assert!(rig.all(RED));
    rig.up(0);

    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("config.toml");
    std::fs::write(&settings, "show-touches = true").unwrap();
    rig.app.watch_config(settings.clone());
    rig.down(0, 120.0, 80.0);
    rig.down(1, 300.0, 200.0);
    rig.until("two dots", |rig| {
        dot_at(rig, 120, 80, RED) && dot_at(rig, 300, 200, RED)
    });
    // They follow, and leave nothing behind.
    rig.motion(0, 200.0, 90.0);
    rig.until("the dot to move", |rig| dot_at(rig, 200, 90, RED));
    assert_eq!(rig.color_at(101, 80), RED);

    // A dot fades, so that a quick tap can be seen, and the other one stays.
    rig.up(0);
    rig.until("the dot to fade", |rig| {
        let ring = rig.color_at(219, 90);
        ring != RED && ring != 0xe5e5e5
    });
    rig.settle();
    assert_eq!(rig.color_at(200, 90), RED);
    assert!(dot_at(&mut rig, 300, 200, RED));

    // The app gets its touches as always.
    let events = red.events();
    assert!(events.contains(&"motion 0 200 90".into()), "{events:?}");

    std::fs::write(&settings, "").unwrap();
    rig.until("no dots", |rig| rig.all(RED));
}

#[test]
fn touches_show_during_gestures_and_on_mirrors() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    rig.app.config.show_touches = true;
    let monitor = rig.plug("A");
    rig.settle();
    rig.down(0, 200.0, 200.0);
    rig.settle();
    assert_eq!(rig.colors_of(monitor), [BACKGROUND]);
    rig.command(Command::Action(ActionKind::Mirror));
    rig.until("the dot on the mirror", |rig| {
        // It is a little larger there, so the colors are not quite the same.
        let mut pixels = rig.pixels_of(monitor).into_iter();
        pixels.any(|pixel| mix(pixel).iter().all(|part| *part > 85))
    });
    for finger in 1..3 {
        rig.down(finger, 200.0 + 80.0 * f64::from(finger), 200.0);
    }
    rig.settle();
    for x in [200, 280, 360] {
        assert!(dot_at(&mut rig, x, 200, RED), "{x}");
    }
    rig.lift();
    rig.settle();
    assert!(rig.all(RED));
}

#[test]
fn touches_do_not_show_what_is_typed() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    rig.app.config.show_touches = true;
    let config = start_tapboard(&mut rig);
    rig.settle();
    let at_rest = rig.pixels();
    let (x, y) = key(&config, "g");
    // Letters have the color of the ring as well, so compare with how a key normally looks.
    let press = |rig: &mut Rig, show| {
        rig.app.config.show_touches = show;
        rig.until("the keys at rest", |rig| rig.pixels() == at_rest);
        rig.down(0, x, y);
        rig.settle();
        let pressed = rig.pixels();
        // It must not appear once the finger slides off the keys either.
        rig.motion(0, x, 80.0);
        rig.settle();
        let moved = rig.pixels();
        rig.up(0);
        rig.step();
        let lifted = rig.pixels();
        rig.settle();
        [pressed, moved, lifted]
    };
    let normal = press(&mut rig, false);
    assert!(press(&mut rig, true) == normal);

    // And one that comes from elsewhere loses its dot there.
    rig.until("the light on the key to fade", |rig| {
        rig.pixels() == at_rest
    });
    rig.down(0, 300.0, 80.0);
    rig.until("the dot", |rig| dot_at(rig, 300, 80, RED));
    rig.motion(0, x, y);
    rig.until("the dot to go", |rig| rig.pixels() == at_rest);
    rig.up(0);
}

#[test]
fn touches_do_not_show_on_the_lock_screen() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    rig.app.config.show_touches = true;
    // One finger is still down when the screen locks.
    rig.down(0, 120.0, 80.0);
    rig.until("the dot", |rig| dot_at(rig, 120, 80, RED));
    let locker = lock(&mut rig);
    rig.motion(0, 140.0, 80.0);
    rig.down(1, 300.0, 200.0);
    rig.settle();
    assert!(rig.all(BLUE));
    unlock(&locker);
    rig.until("the window", |rig| rig.all(RED));
    rig.motion(1, 310.0, 200.0);
    rig.up(0);
    rig.up(1);
    rig.settle();
    assert!(rig.all(RED));
}

#[test]
fn the_power_button_does_what_the_settings_say() {
    use tapwm::config::PowerButton;
    let bus = pretend::Bus::new();
    let (calls, logind) = Logind::start(&bus);
    let announce = |sleeps: bool| {
        let path = "/org/freedesktop/login1";
        let manager = "org.freedesktop.login1.Manager";
        logind
            .emit_signal(None::<&str>, path, manager, "PrepareForSleep", &sleeps)
            .unwrap();
    };
    let last = || calls.lock().unwrap().last().cloned().unwrap_or_default();

    let mut rig = Rig::new(1);
    rig.app.config.lock_on_sleep = false;
    let _red = rig.open(RED);
    // Without logind, this is up to others.
    assert_eq!(rig.app.config.power_button, PowerButton::Sleep);
    rig.press_power_button();
    tapwm::sleep::watch(&rig.app, Some(bus.address.clone()));
    rig.until("the button", |_| last() == "block handle-power-key");
    rig.settle();
    rig.press_power_button();
    rig.until("sleep", |_| last() == "suspend false");

    // The press that wakes the tablet does nothing else, no matter when it arrives.
    announce(true);
    rig.until("sleep to begin", |rig| rig.app.sleep.is_asleep());
    rig.app.config.power_button = PowerButton::ScreenOff;
    rig.press_power_button();
    announce(false);
    rig.until("it to wake", |rig| !rig.app.sleep.is_asleep());
    rig.press_power_button();
    assert!(!rig.app.screen.is_off());
    std::thread::sleep(Duration::from_millis(2100));

    rig.press_power_button();
    assert!(rig.app.screen.is_off());
    rig.press_power_button();
    assert!(!rig.app.screen.is_off());

    // Whoever holds it wants something else.
    rig.app.power_button(true);
    std::thread::sleep(Duration::from_millis(2100));
    rig.app.power_button(false);
    assert!(!rig.app.screen.is_off());

    let count = calls.lock().unwrap().len();
    rig.app.config.power_button = PowerButton::Nothing;
    rig.press_power_button();
    assert_eq!(calls.lock().unwrap().len(), count);
    rig.app.config.power_button = PowerButton::PowerOff;
    rig.press_power_button();
    rig.until("it to power off", |_| last() == "power off false");

    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    rig.app.config.lock_command = format!("touch {}", locked.display());
    rig.app.config.power_button = PowerButton::Lock;
    rig.press_power_button();
    rig.until("the lock program", |_| locked.exists());
}

#[test]
fn the_tablet_locks_and_turns_off_by_itself() {
    let bus = pretend::Bus::new();
    let (calls, _logind) = Logind::start(&bus);
    let has = |what: &str| calls.lock().unwrap().iter().any(|call| call == what);
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    tapwm::sleep::watch(&rig.app, Some(bus.address.clone()));
    rig.until("the button", |_| has("block handle-power-key"));
    rig.settle();
    rig.app.config.lock_command = format!("touch {}", locked.display());
    let after = |millis| Some(Duration::from_millis(millis));
    rig.app.config.when_unused.lock = after(600);
    rig.app.config.when_unused.screen_off = after(1200);
    rig.app.config.when_unused.sleep = after(1800);
    rig.app.notify_activity();

    // Using it puts that off.
    for _ in 0..4 {
        rig.wait(Duration::from_millis(300));
        rig.app.notify_activity();
    }
    assert!(!locked.exists() && !rig.app.screen.is_off());
    rig.until("the lock program", |_| locked.exists());
    assert!(!rig.app.screen.is_off());
    rig.until("a dark screen", |rig| rig.app.screen.is_off());
    assert!(!has("suspend false"));
    rig.until("sleep", |_| has("suspend false"));

    // That was it, until someone uses it again.
    std::fs::remove_file(&locked).unwrap();
    rig.app.switch_screen(true);
    rig.wait(Duration::from_millis(800));
    assert!(!locked.exists() && !rig.app.screen.is_off());
    rig.app.config.when_unused.lock = None;
    rig.app.notify_activity();
    rig.until("a dark screen", |rig| rig.app.screen.is_off());
    assert!(!locked.exists());
}
