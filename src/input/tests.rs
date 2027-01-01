use smithay::input::keyboard::{keysyms, Keysym, ModifiersState};

use super::*;
use crate::{
    config::{ActionKind, Command, Config},
    gesture::GestureEvent,
};

const NONE: ModifiersState = ModifiersState {
    ctrl: false,
    alt: false,
    shift: false,
    caps_lock: false,
    logo: false,
    num_lock: false,
    iso_level3_shift: false,
    iso_level5_shift: false,
    serialized: smithay::input::keyboard::SerializedMods {
        depressed: 0,
        latched: 0,
        locked: 0,
        layout_effective: 0,
    },
};

#[test]
fn super_drives_shortcuts_on_the_tablet_and_alt_when_nested() {
    let bindings = Config::default().keys;
    let logo = ModifiersState { logo: true, ..NONE };
    let alt = ModifiersState { alt: true, ..NONE };
    let left = |m: &ModifiersState, nested| {
        shortcut(
            &bindings,
            m,
            Keysym::Left,
            Some(Keysym::Left),
            nested,
            false,
        )
    };
    assert_eq!(
        left(&logo, false),
        Some(Shortcut::Bound(
            Command::Action(ActionKind::FocusLeft),
            false
        ))
    );
    assert_eq!(left(&alt, false), None);
    assert_eq!(
        left(&alt, true),
        Some(Shortcut::Bound(
            Command::Action(ActionKind::FocusLeft),
            false
        ))
    );
    assert_eq!(left(&NONE, false), None);
}

#[test]
fn vt_switch_keys_are_recognised() {
    let bindings = Config::default().keys;
    let key = Keysym::new(keysyms::KEY_XF86Switch_VT_3);
    assert_eq!(
        shortcut(&bindings, &NONE, key, None, false, false),
        Some(Shortcut::SwitchVt(3))
    );
    assert_eq!(
        shortcut(&bindings, &NONE, Keysym::a, Some(Keysym::a), false, false),
        None
    );
}

#[test]
fn volume_keys_match_and_work_while_locked() {
    let bindings = Config::default().keys;
    let up = shortcut(
        &bindings,
        &NONE,
        Keysym::XF86_AudioRaiseVolume,
        Some(Keysym::XF86_AudioRaiseVolume),
        false,
        false,
    );
    assert!(matches!(up, Some(Shortcut::Bound(Command::Run(_), true))));
}

#[test]
fn an_app_gets_all_shortcuts_but_the_kept_ones() {
    let bindings = Config::default().keys;
    let logo = ModifiersState { logo: true, ..NONE };
    let get = |m: &ModifiersState, key| shortcut(&bindings, m, key, Some(key), false, true);
    assert_eq!(get(&logo, Keysym::Left), None);
    assert_eq!(get(&logo, Keysym::l), None);
    let toggle = Command::Action(ActionKind::ToggleAppShortcuts);
    assert_eq!(
        get(&logo, Keysym::Escape),
        Some(Shortcut::Bound(toggle, false))
    );
    assert!(get(&NONE, Keysym::XF86_AudioMute).is_some());
    let vt = Keysym::new(keysyms::KEY_XF86Switch_VT_3);
    assert_eq!(get(&NONE, vt), Some(Shortcut::SwitchVt(3)));
}

#[test]
fn custom_bindings_override_defaults() {
    let (config, problems) = Config::parse(
        "[[key]]\nkeys = 'Super+Left'\naction = 'none'\n\
         [[key]]\nkeys = 'Super+Shift+Left'\naction = 'focus-left'\n\
         [[key]]\nkeys = 'Volume up'\nrun = 'echo up'\nwhen-locked = false",
    );
    assert_eq!(problems, Vec::<String>::new());
    let logo = ModifiersState { logo: true, ..NONE };
    let logo_shift = ModifiersState {
        logo: true,
        shift: true,
        ..NONE
    };
    assert_eq!(
        shortcut(
            &config.keys,
            &logo,
            Keysym::Left,
            Some(Keysym::Left),
            false,
            false
        ),
        None
    );
    assert_eq!(
        shortcut(
            &config.keys,
            &logo_shift,
            Keysym::Left,
            Some(Keysym::Left),
            false,
            false
        ),
        Some(Shortcut::Bound(
            Command::Action(ActionKind::FocusLeft),
            false
        ))
    );
    assert_eq!(
        shortcut(
            &config.keys,
            &NONE,
            Keysym::XF86_AudioRaiseVolume,
            None,
            false,
            false
        ),
        Some(Shortcut::Bound(Command::Run("echo up".into()), false))
    );
}

fn test_app() -> (smithay::reexports::calloop::EventLoop<'static, App>, App) {
    use std::sync::OnceLock;
    static RUNTIME_DIR: OnceLock<std::path::PathBuf> = OnceLock::new();
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        let dir = RUNTIME_DIR
            .get_or_init(|| {
                let dir = tempfile::tempdir().unwrap().keep();
                std::env::set_var("XDG_RUNTIME_DIR", &dir);
                dir
            })
            .clone();
        let _ = dir;
    }
    let event_loop = smithay::reexports::calloop::EventLoop::try_new().unwrap();
    let app = App::new(&event_loop, crate::settings::Options::default()).unwrap();
    (event_loop, app)
}

#[test]
fn hold_timers_are_independent_per_source() {
    let (_event_loop, mut app) = test_app();
    app.input.touchpad.set_has_panel(true);
    app.input.recognizer.set_has_panel(true);

    app.input.touchpad.touchpad_begin(3, false, Duration::ZERO);
    assert!(app.input.touchpad.may_hold());
    app.start_long_hold_timer(true);
    assert!(app.input.touchpad_hold_timer.is_some());
    assert!(app.input.touchscreen_hold_timer.is_none());

    for i in 0..3 {
        app.input.recognizer.down(
            TouchSlot::from(Some(i)),
            (100.0 * f64::from(i), 100.0),
            Duration::ZERO,
        );
    }
    assert!(app.input.recognizer.may_hold());
    app.start_long_hold_timer(false);
    assert!(app.input.touchscreen_hold_timer.is_some());
    assert!(app.input.touchpad_hold_timer.is_some());

    // Clearing one source's timer leaves the other running.
    app.input.recognizer.reset();
    app.start_long_hold_timer(false);
    assert!(app.input.touchscreen_hold_timer.is_none());
    assert!(app.input.touchpad_hold_timer.is_some());

    app.input.touchpad.reset();
    app.start_long_hold_timer(true);
    assert!(app.input.touchpad_hold_timer.is_none());
}

#[test]
fn cancel_app_touches_marks_shell_slots_cancelled_and_ignores_motion() {
    let (_event_loop, mut app) = test_app();
    app.monitors.tablet_mut().usable = smithay::utils::Rectangle::from_size((1000, 600).into());
    app.monitors.tablet_mut().strip.resize((1000, 600), false);
    app.input.recognizer.set_screen(1000.0, 600.0);
    for owner in [TouchOwner::Keyboard, TouchOwner::Bar] {
        app.input.slots.clear();
        app.input.recognizer.reset();
        let shell = TouchSlot::from(Some(0));
        let newest = TouchSlot::from(Some(3));

        app.input.slots.insert(
            shell,
            TrackedTouch {
                pos: Point::from((10.0, 10.0)),
                owner,
            },
        );
        app.monitors.tablet_mut().separator_drag = Some((Holder::Finger(shell), 0.0));
        app.cancel_app_touches(newest, Duration::from_millis(10));
        assert_eq!(
            app.input.slots.get(&shell).map(|t| t.owner),
            Some(TouchOwner::Cancelled)
        );
        assert!(app.monitors.tablet().separator_drag.is_none());

        // Subsequent motion on a cancelled bar/keyboard slot must not forward to
        // the app (separator drag stays untouched) or into the recognizer.
        app.monitors.tablet_mut().separator_drag = Some((Holder::Finger(shell), 0.0));
        let before_pos = app.monitors.tablet().strip.position();
        app.touch_motion(
            shell,
            Point::from((500.0, 100.0)),
            Duration::from_millis(15),
        );
        assert_eq!(app.monitors.tablet().strip.position(), before_pos);
        assert!(!app.input.recognizer.is_captured());
        assert_eq!(
            app.monitors.tablet().separator_drag,
            Some((Holder::Finger(shell), 0.0))
        );
        app.monitors.tablet_mut().separator_drag = None;

        // Even with a 3-finger scroll active, moving the cancelled slot does not
        // enter recognizer.motion or record velocity samples.
        for i in 1..=3 {
            let slot = TouchSlot::from(Some(i));
            app.touch_down(
                slot,
                Point::from((100.0 * f64::from(i), 200.0)),
                Duration::from_millis(20),
            );
        }
        for i in 1..=3 {
            let slot = TouchSlot::from(Some(i));
            app.touch_motion(
                slot,
                Point::from((100.0 * f64::from(i) + 40.0, 200.0)),
                Duration::from_millis(30),
            );
        }
        let scroll_pos = app.monitors.tablet().strip.position();
        app.touch_motion(
            shell,
            Point::from((900.0, 200.0)),
            Duration::from_millis(40),
        );
        assert_eq!(app.monitors.tablet().strip.position(), scroll_pos);
        assert!(app.input.recognizer.is_captured());

        app.touch_up(shell, Duration::from_millis(50));
        assert!(!app.input.slots.contains_key(&shell));
        assert!(app.input.recognizer.is_captured());
        assert_eq!(
            app.input.recognizer.up(shell, Duration::from_millis(55)),
            GestureEvent::Swallow
        );

        // Even if a bar/keyboard slot equals `except`, it is marked Cancelled without nudging.
        app.input.slots.insert(
            newest,
            TrackedTouch {
                pos: Point::from((20.0, 20.0)),
                owner,
            },
        );
        app.monitors.tablet_mut().separator_drag = Some((Holder::Finger(newest), 0.0));
        app.cancel_app_touches(newest, Duration::from_millis(60));
        assert_eq!(
            app.input.slots.get(&newest).map(|t| t.owner),
            Some(TouchOwner::Cancelled)
        );
        assert_eq!(
            app.monitors.tablet().separator_drag,
            Some((Holder::Finger(newest), 0.0))
        );
        app.monitors.tablet_mut().separator_drag = None;
    }
}

#[test]
fn touch_owner_helpers_filter_non_app_and_cancelled_slots() {
    let (_event_loop, mut app) = test_app();
    let app_slot = TouchSlot::from(Some(0));
    let cancelled_slot = TouchSlot::from(Some(3));

    app.input.slots.insert(
        app_slot,
        TrackedTouch {
            pos: Point::from((50.0, 60.0)),
            owner: TouchOwner::App,
        },
    );
    app.input.slots.insert(
        cancelled_slot,
        TrackedTouch {
            pos: Point::from((30.0, 30.0)),
            owner: TouchOwner::Cancelled,
        },
    );

    assert_eq!(
        app.input.active_touch_pos(app_slot),
        Some(Point::from((50.0, 60.0)))
    );
    assert_eq!(app.input.active_touch_pos(cancelled_slot), None);

    app.input.set_touch_owner(app_slot, TouchOwner::Float);
    assert_eq!(
        app.input.slots.get(&app_slot).map(|t| t.owner),
        Some(TouchOwner::Float)
    );
}

#[test]
fn app_slot_taken_over_by_three_fingers_keeps_driving_recognizer_only() {
    let (_event_loop, mut app) = test_app();
    app.input.recognizer.set_screen(1000.0, 600.0);
    let slots = [
        TouchSlot::from(Some(0)),
        TouchSlot::from(Some(1)),
        TouchSlot::from(Some(2)),
    ];
    app.touch_down(
        slots[0],
        Point::from((100.0, 100.0)),
        Duration::from_millis(0),
    );
    app.touch_down(
        slots[1],
        Point::from((200.0, 100.0)),
        Duration::from_millis(0),
    );
    assert_eq!(
        app.input.slots.get(&slots[0]).map(|t| t.owner),
        Some(TouchOwner::App)
    );
    app.touch_down(
        slots[2],
        Point::from((300.0, 100.0)),
        Duration::from_millis(0),
    );
    for slot in slots {
        assert_eq!(
            app.input.slots.get(&slot).map(|t| t.owner),
            Some(TouchOwner::Recognizer)
        );
    }
    // Motion still flows through recognizer without calling forward_motion.
    app.monitors.tablet_mut().separator_drag = Some((Holder::Finger(slots[0]), 0.0));
    for slot in slots {
        app.touch_motion(slot, Point::from((140.0, 100.0)), Duration::from_millis(10));
    }
    assert!(app.input.recognizer.is_captured());
    assert_eq!(
        app.monitors.tablet().separator_drag,
        Some((Holder::Finger(slots[0]), 0.0))
    );
}

#[test]
fn bar_slot_takeover_promotes_tracked_bar_slots_only() {
    let (_event_loop, mut app) = test_app();
    app.monitors.tablet_mut().usable = smithay::utils::Rectangle::from_size((1000, 556).into());
    app.input.recognizer.set_screen(1000.0, 600.0);

    let bar_slot = TouchSlot::from(Some(0));
    let kbd_slot = TouchSlot::from(Some(1));
    let untracked_bar = TouchSlot::from(Some(2));
    app.input.slots.insert(
        bar_slot,
        TrackedTouch {
            pos: Point::from((500.0, 570.0)),
            owner: TouchOwner::Bar,
        },
    );
    app.input.slots.insert(
        kbd_slot,
        TrackedTouch {
            pos: Point::from((200.0, 500.0)),
            owner: TouchOwner::Keyboard,
        },
    );
    app.input.slots.insert(
        untracked_bar,
        TrackedTouch {
            pos: Point::from((700.0, 570.0)),
            owner: TouchOwner::Bar,
        },
    );
    assert_eq!(
        app.input
            .recognizer
            .down_on_bar(bar_slot, (500.0, 570.0), Duration::from_millis(0), true),
        GestureEvent::Forward
    );
    assert!(!app.input.recognizer.is_captured());

    // Swiping up past HOLD_SLOP captures the bar slot and promotes only tracked Bar slots.
    app.touch_motion(
        bar_slot,
        Point::from((500.0, 540.0)),
        Duration::from_millis(10),
    );
    assert!(app.input.recognizer.is_captured());
    assert_eq!(
        app.input.slots.get(&bar_slot).map(|t| t.owner),
        Some(TouchOwner::Recognizer)
    );
    assert_eq!(
        app.input.slots.get(&kbd_slot).map(|t| t.owner),
        Some(TouchOwner::Cancelled)
    );
    assert_eq!(
        app.input.slots.get(&untracked_bar).map(|t| t.owner),
        Some(TouchOwner::Cancelled)
    );

    app.touch_motion(
        bar_slot,
        Point::from((500.0, 480.0)),
        Duration::from_millis(20),
    );
    app.touch_up(bar_slot, Duration::from_millis(30));
    assert!(!app.input.slots.contains_key(&bar_slot));
    assert!(!app.input.recognizer.is_captured());
}
