use super::*;
use crate::animation::{Kind, Style};

const SCREEN: (f64, f64) = (1000.0, 500.0);

fn find(text: &str, fingers: usize, trigger: Trigger, at: (f64, f64)) -> Option<Command> {
    let (config, problems) = Config::parse(text);
    assert_eq!(problems, Vec::<String>::new());
    let places = config.gestures.places(at, SCREEN);
    config.gestures.find(fingers, trigger, &places).cloned()
}

#[test]
fn on_screen_keyboard_has_four_modes() {
    let auto = |text: &str| {
        let text = format!("on-screen-keyboard-auto = {text}");
        let (config, problems) = Config::parse(&text);
        (config.on_screen_keyboard_auto, problems.len())
    };
    assert_eq!(auto("'tap'"), (ShowKeys::Tap, 0));
    assert_eq!(auto("'focus'"), (ShowKeys::Focus, 0));
    assert_eq!(auto("'auto'"), (ShowKeys::Auto, 0));
    assert_eq!(auto("'never'"), (ShowKeys::Never, 0));
    // From older files.
    assert_eq!(auto("true"), (ShowKeys::Auto, 0));
    assert_eq!(auto("false"), (ShowKeys::Never, 0));
    assert_eq!(auto("'text-fields'"), (ShowKeys::Tap, 0));
    assert_eq!(auto("'x'"), (Config::default().on_screen_keyboard_auto, 1));
    let (_, problems) = Config::parse("on-screen-keyboard-auto = 'x'");
    assert!(problems[0].contains("focus"), "{problems:?}");
}

#[test]
fn settings_for_mirroring_do_nothing() {
    let old = "[monitors]\nmode = 'mirror'\n[[key]]\nkeys = 'Super+P'\naction = 'mirror'";
    let (config, problems) = Config::parse(old);
    assert_eq!(problems, Vec::<String>::new());
    assert_eq!(config.keys, Config::default().keys);
}

#[test]
fn defaults_apply_and_can_be_replaced_or_turned_off() {
    let down = Trigger::Swipe(Direction::Down);
    let middle = (500.0, 250.0);
    assert_eq!(
        find("", 3, down, middle),
        Some(Command::Action(ActionKind::Overview))
    );
    let changed = "[[gesture]]\nfingers = 3\nswipe = 'down'\nrun = 'grim'";
    assert_eq!(
        find(changed, 3, down, middle),
        Some(Command::Run("grim".into()))
    );
    let off = "[[gesture]]\nfingers = 3\nswipe = 'down'\naction = 'none'";
    assert_eq!(find(off, 3, down, middle), None);
    // Apps get touchpad gestures with as many fingers as have none left here.
    let uses = |text: &str| [2, 3, 4, 5].map(|n| Config::parse(text).0.gestures.uses_touchpad(n));
    assert_eq!(uses(""), [false, true, true, false]);
    assert_eq!(uses(off), [false, true, true, false]);
    let triggers = [
        "swipe = 'up'",
        "swipe = 'down'",
        "swipe = 'left'",
        "swipe = 'right'",
        "pinch = 'in'",
        "pinch = 'out'",
        "tap = true",
        "hold = true",
    ];
    let all_off = triggers.map(|by| format!("[[gesture]]\nfingers = 3\n{by}\naction = 'none'\n"));
    assert_eq!(uses(&all_off.concat()), [false, false, true, false]);
    let pinch = Trigger::Pinch(Pinch::In);
    assert_eq!(
        find("", 4, pinch, middle),
        Some(Command::Action(ActionKind::Overview))
    );
    assert_eq!(find("", 3, pinch, middle), None);
    assert_eq!(
        find(off, 4, Trigger::Tap, middle),
        Some(Command::Action(ActionKind::Terminal))
    );
}

#[test]
fn places_are_matched_by_position() {
    let up = Trigger::Swipe(Direction::Up);
    assert_eq!(
        find("", 1, up, (500.0, 495.0)),
        Some(Command::Action(ActionKind::Launcher))
    );
    assert_eq!(find("", 1, up, (500.0, 470.0)), None);
    let down = Trigger::Swipe(Direction::Down);
    assert_eq!(
        find("", 4, down, (500.0, 5.0)),
        Some(Command::Action(ActionKind::Lock))
    );
    assert_eq!(find("", 4, down, (500.0, 100.0)), None);
    let right = Trigger::Swipe(Direction::Right);
    assert_eq!(
        find("", 1, right, (5.0, 300.0)),
        Some(Command::Action(ActionKind::Overview))
    );

    let region = "
        [[region]]
        name = 'corner'
        x = 90
        y = 0
        width = 10
        height = 10
        [[gesture]]
        fingers = 1
        tap = true
        region = 'corner'
        action = 'quit'";
    assert_eq!(
        find(region, 1, Trigger::Tap, (950.0, 40.0)),
        Some(Command::Action(ActionKind::Quit))
    );
    assert_eq!(find(region, 1, Trigger::Tap, (950.0, 60.0)), None);
}

#[test]
fn waiting_times_are_in_minutes() {
    let text = "lock-after = 5\nscreen-off-after = 0\nsleep-after = 2000";
    let (config, problems) = Config::parse(text);
    let lock = Some(Duration::from_secs(300));
    let wanted = WhenUnused {
        lock,
        ..WhenUnused::default()
    };
    assert_eq!(config.when_unused, wanted);
    assert_eq!(problems, ["sleep-after must be from 0 to 1440, not 2000"]);
}

#[test]
fn mistakes_are_explained_and_the_rest_still_works() {
    let cases = [
        (
            "[[gesture]]\nfingers = 1\ntap = true\naction = 'quit'",
            "need an edge or a region",
        ),
        (
            "[[gesture]]\nfingers = 5\ntap = true\naction = 'quit'",
            "from 1 to 4",
        ),
        (
            "[[gesture]]\nfingers = 3\naction = 'quit'",
            "a pinch, tap = true or hold",
        ),
        (
            "[[gesture]]\nfingers = 1\npinch = 'in'\nedge = 'left'\naction = 'quit'",
            "two fingers or more",
        ),
        (
            "[[gesture]]\nfingers = 2\npinch = 'in'\naction = 'quit'",
            "need an edge or a region",
        ),
        (
            "[[gesture]]\nfingers = 3\ntap = true",
            "a shortcut or a command",
        ),
        (
            "[[gesture]]\nfingers = 3\nswipe = 'up'\naction = 'scroll'",
            "left or right",
        ),
        (
            "[[gesture]]\nfingers = 2\nhold = true\naction = 'overview'",
            "three or four fingers",
        ),
        (
            "[[gesture]]\nfingers = 3\nswipe = 'up'\naction = 'previews'",
            "hold = true",
        ),
        (
            "[[gesture]]\nfingers = 1\ntap = true\nregion = 'x'\nrun = 'y'",
            "called \"x\"",
        ),
        (
            "[[region]]\nname='r'\nx=50\ny=0\nwidth=60\nheight=5",
            "does not fit",
        ),
        ("separator-width = -1", "from 0 to 100"),
        ("active-line-width = 101", "from 0 to 100"),
        ("scale = 0", "from 1 to 8"),
        ("edge-size = 0", "from 1 to 200"),
        ("[touchpad]\npointer-speed = 2", "from -1 to 1"),
        ("[touchpad]\nswipe-speed = 0", "swipe-speed must be"),
        ("[touchpad]\nnatural = true", "unknown field"),
        ("[animations]\nspeed = 0", "from 0.1 to 10"),
        ("[animations.slide]\nduration = 9000", "from 0 to 5000"),
        ("[animations.split]\nstyle = 'fade'", "no style"),
        ("[animations.slide]\ncurve = 'wild'", "unknown variant"),
        ("[colors]\nline = 'red'", "not a color"),
        ("teminal = 'foot'", "unknown field"),
        (
            "[[gesture]]\nfingers = 3\nswipe = 'sideways'\nrun = 'y'",
            "line 3",
        ),
        (
            "[[gesture]]\nfingers = 3\ntap = true\nshortcut = 'Cpoy'",
            "no key called",
        ),
        (
            "[[shortcut]]\nname = 'A'\nkeys = 'B+C'",
            "shortcut 1: \"B+C\" is not",
        ),
        ("[[shortcut]]\nname = 'A'\nkeys = ''", "no key called"),
        ("[[shortcut]]\nname = ''\nkeys = 'A'", "needs a name"),
        ("not toml", "line 1"),
    ];
    for (text, expected) in cases {
        let (config, problems) = Config::parse(text);
        assert_eq!(problems.len(), 1, "{text}");
        assert!(problems[0].contains(expected), "{text}: {}", problems[0]);
        assert_eq!(config, Config::default(), "{text}");
    }
}

#[test]
fn touchpad_settings_left_out_keep_their_defaults() {
    // Config::default() reads the built-in file, so this compares the two.
    assert_eq!(Config::default().touchpad, Touchpad::default());
    let (config, problems) = Config::parse(
        "[touchpad]\nnatural-scrolling = false\nright-click = 'two-fingers'\nscroll-speed = 2",
    );
    assert_eq!(problems, Vec::<String>::new());
    let expected = Touchpad {
        natural_scrolling: false,
        right_click: RightClick::TwoFingers,
        scroll_speed: 2.0,
        ..Touchpad::default()
    };
    assert_eq!(config.touchpad, expected);
}

#[test]
fn animations_can_be_changed_one_setting_at_a_time() {
    let defaults = Config::default().animations;
    assert_eq!(defaults.style(Kind::WindowOpen), Style::Zoom);
    let (config, problems) = Config::parse(
        "[animations]\nspeed = 2\n[animations.window-open]\nstyle = 'fade'\n\
         [animations.split]\nenabled = false\n[animations.panel-open]\nstyle = 'none'",
    );
    assert_eq!(problems, Vec::<String>::new());
    let changed = config.animations;
    assert_eq!(changed.style(Kind::WindowOpen), Style::Fade);
    let (before, now) = (
        defaults.timing(Kind::WindowOpen),
        changed.timing(Kind::WindowOpen),
    );
    assert_eq!(
        (before.duration, before.curve),
        (now.duration * 2, now.curve)
    );
    assert!(changed.timing(Kind::Split).is_instant());
    assert!(changed.timing(Kind::PanelOpen).is_instant());
    assert!(!changed.timing(Kind::PanelClose).is_instant());

    let off = Config::parse("[animations]\nenabled = false").0.animations;
    assert!(off.timing(Kind::Slide).is_instant());
    assert_eq!(off.style(Kind::WindowClose), Style::None);
}

#[test]
fn file_changes_are_noticed_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut file = ConfigFile::new(path.clone());
    assert!(file.poll().is_none());
    std::fs::write(&path, "scale = 2").unwrap();
    assert_eq!(file.poll().unwrap().unwrap(), "scale = 2");
    assert!(file.poll().is_none());
    std::fs::remove_file(&path).unwrap();
    assert_eq!(file.poll().unwrap().unwrap(), "");
}

#[test]
fn keys_can_be_changed_or_disabled() {
    let defaults = Config::default();
    let vol_up = "Volume up".parse().unwrap();
    let power = "Power".parse().unwrap();
    let super_q = "Super+Q".parse().unwrap();
    assert!(defaults.keys.get(vol_up).is_some_and(|b| b.when_locked));
    assert!(defaults.keys.get(super_q).is_some_and(|b| !b.when_locked));

    let text = "
        [[key]]
        keys = 'Super+Q'
        action = 'none'
        [[key]]
        keys = 'Power'
        run = 'notify-send power'
        [[key]]
        keys = 'Super+X'
        action = 'sleep'
    ";
    let (config, problems) = Config::parse(text);
    assert_eq!(problems, Vec::<String>::new());
    assert_eq!(config.keys.get(super_q), None);
    assert_eq!(
        config.keys.get(power),
        Some(&KeyBinding {
            keys: power,
            command: Command::Run("notify-send power".into()),
            when_locked: true,
        })
    );
    assert!(config
        .keys
        .get("Super+X".parse().unwrap())
        .is_some_and(|b| b.command == Command::Action(ActionKind::Sleep) && b.when_locked));

    let (off, problems) = Config::parse("[[key]]\nkeys = 'Power'\naction = 'none'");
    assert_eq!(problems, Vec::<String>::new());
    assert_eq!(off.keys.power(), None);
    assert_eq!(off.power_button, PowerButton::Nothing);
}

#[test]
fn bad_keys_are_reported() {
    let cases = [
        (
            "[[key]]\nkeys = 'NopeKey'\naction = 'quit'",
            "no key called",
        ),
        (
            "[[key]]\nkeys = 'Super+Z'\naction = 'scroll'",
            "only works with a gesture",
        ),
        (
            "[[key]]\nkeys = 'Super+Z'\naction = 'previews'",
            "hold = true",
        ),
        (
            "[[key]]\nkeys = 'Super+Z'",
            "an action, a shortcut or a command",
        ),
    ];
    for (text, expected) in cases {
        let (config, problems) = Config::parse(text);
        assert_eq!(problems.len(), 1, "{text}");
        assert!(problems[0].contains(expected), "{text}: {}", problems[0]);
        assert_eq!(config, Config::default(), "{text}");
    }
}
