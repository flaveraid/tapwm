use super::*;
use crate::config::Config;

fn recognizer() -> Recognizer<u32> {
    with("")
}

/// A 1000 by 600 screen with the default gestures and some more.
fn with(config: &str) -> Recognizer<u32> {
    with_source(config, Source::Touchscreen)
}

fn touchpad() -> Recognizer<u32> {
    with_source("", Source::Touchpad)
}

fn with_source(config: &str, source: Source) -> Recognizer<u32> {
    let (config, problems) = Config::parse(config);
    assert!(problems.is_empty(), "{problems:?}");
    let mut r = Recognizer::with_source(config.gestures, source);
    r.set_screen(1000.0, 600.0);
    r
}

fn ms(t: u64) -> Duration {
    Duration::from_millis(t)
}

fn begin(kind: ContinuousKind, anchor: Option<f64>) -> GestureEvent {
    GestureEvent::Continuous(kind, GesturePhase::Begin { anchor })
}

fn update(kind: ContinuousKind, value: f64) -> GestureEvent {
    GestureEvent::Continuous(kind, GesturePhase::Update(value))
}

fn end(kind: ContinuousKind, velocity: f64, commit: bool) -> GestureEvent {
    GestureEvent::Continuous(kind, GesturePhase::End { velocity, commit })
}

fn cancel(kind: ContinuousKind) -> GestureEvent {
    GestureEvent::Continuous(kind, GesturePhase::Cancel)
}

fn three_down() -> Recognizer<u32> {
    let mut r = recognizer();
    assert_eq!(r.down(0, (100.0, 100.0), ms(0)), GestureEvent::Forward);
    assert_eq!(r.down(1, (200.0, 100.0), ms(0)), GestureEvent::Forward);
    assert_eq!(r.down(2, (300.0, 100.0), ms(0)), GestureEvent::TakeOver);
    r
}

/// Move all three fingers by the same amount from where they landed.
fn drag(r: &mut Recognizer<u32>, dx: f64, dy: f64, t: u64) -> GestureEvent {
    let mut last = GestureEvent::Swallow;
    for i in 0..3 {
        let x = 100.0 * f64::from(i + 1);
        last = r.motion(i, (x + dx, 100.0 + dy), ms(t));
    }
    last
}

#[test]
fn one_and_two_fingers_belong_to_the_app() {
    let mut r = recognizer();
    assert_eq!(r.down(0, (100.0, 100.0), ms(0)), GestureEvent::Forward);
    assert_eq!(r.down(1, (150.0, 100.0), ms(0)), GestureEvent::Forward);
    assert_eq!(r.motion(0, (400.0, 100.0), ms(5)), GestureEvent::Forward);
    assert_eq!(r.up(0, ms(9)), GestureEvent::Forward);
    assert_eq!(r.up(1, ms(9)), GestureEvent::Forward);
}

#[test]
fn the_control_panel_follows_a_finger_from_the_top() {
    let mut r = recognizer();
    // Without one, the app gets the finger.
    assert_eq!(r.down(0, (300.0, 3.0), ms(0)), GestureEvent::Forward);
    r.up(0, ms(5));
    r.set_has_panel(true);
    assert_eq!(r.down(0, (300.0, 3.0), ms(100)), GestureEvent::Hold);
    let began = r.motion(0, (300.0, 23.0), ms(110));
    assert_eq!(began, begin(ContinuousKind::PullPanel, Some(300.0)));
    let moved = r.motion(0, (310.0, 123.0), ms(120));
    assert_eq!(moved, update(ContinuousKind::PullPanel, 100.0));
    assert!(matches!(
        r.up(0, ms(125)),
        GestureEvent::Continuous(
            ContinuousKind::PullPanel,
            GesturePhase::End { velocity, commit: true }
        ) if velocity > 0.0
    ));
    // Taps and other swipes are still for the app.
    r.down(0, (300.0, 3.0), ms(1000));
    assert_eq!(r.up(0, ms(1050)), GestureEvent::ReleaseTap);
    r.down(0, (300.0, 3.0), ms(2000));
    assert_eq!(r.motion(0, (400.0, 8.0), ms(2010)), GestureEvent::Release);
}

#[test]
fn three_fingers_that_stay_bring_the_previews_along() {
    let mut r = three_down();
    // Without a bar, there are none.
    assert!(!r.may_hold());
    assert_eq!(r.held_still(), GestureEvent::Swallow);
    for i in 0..3 {
        r.up(i, ms(900));
    }

    let down = |r: &mut Recognizer<u32>| {
        r.set_has_panel(true);
        for i in 0..3 {
            r.down(i, (100.0 * f64::from(i + 1), 100.0), ms(1000));
        }
        assert!(r.may_hold());
    };
    down(&mut r);
    // Fingers are never quite still.
    drag(&mut r, 6.0, 3.0, 1100);
    assert_eq!(r.held_still(), begin(ContinuousKind::Previews, Some(206.0)));
    // It counts from there, and they can go up and down as they like.
    assert_eq!(
        drag(&mut r, 96.0, 80.0, 1500),
        update(ContinuousKind::Previews, 90.0)
    );
    assert_eq!(r.up(0, ms(1600)), GestureEvent::Swallow);
    assert_eq!(r.up(1, ms(1600)), GestureEvent::Swallow);
    assert_eq!(r.up(2, ms(1600)), end(ContinuousKind::Previews, 0.0, true));

    // A swipe that takes long is still a swipe.
    down(&mut r);
    let moved = drag(&mut r, 30.0, 0.0, 1200);
    assert!(matches!(
        moved,
        GestureEvent::Continuous(ContinuousKind::Scroll, GesturePhase::Update(_))
    ));
    assert_eq!(r.held_still(), GestureEvent::Swallow);
    for i in 0..3 {
        r.up(i, ms(1700));
    }

    // Fingers that lift are a slow tap at most.
    let mut r = three_down();
    r.set_has_panel(true);
    r.up(0, ms(350));
    r.up(1, ms(360));
    assert_eq!(r.held_still(), GestureEvent::Swallow);
}

#[test]
fn a_hold_can_do_other_things_too() {
    let mut r = with("[[gesture]]\nfingers = 4\nhold = true\naction = \"lock\"");
    for i in 0..4 {
        r.down(i, (100.0 * f64::from(i), 100.0), ms(0));
    }
    assert_eq!(
        r.held_still(),
        GestureEvent::Trigger(Command::Action(ActionKind::Lock))
    );
    // Once is enough.
    assert_eq!(r.held_still(), GestureEvent::Swallow);
    for i in 0..4 {
        assert_eq!(r.up(i, ms(500)), GestureEvent::Swallow);
    }
}

#[test]
fn a_hold_on_a_touchpad_goes_on_when_the_fingers_move() {
    let mut r = touchpad();
    r.set_has_panel(true);
    r.touchpad_begin(3, false, ms(0));
    assert_eq!(r.held_still(), begin(ContinuousKind::Previews, None));
    // libinput ends the hold as soon as they move, and starts a swipe.
    assert_eq!(
        r.touchpad_end(true, ms(900)),
        end(ContinuousKind::Previews, 0.0, true)
    );
    let again = r.touchpad_begin(3, true, ms(900));
    assert_eq!(again, begin(ContinuousKind::Previews, None));
    let moved = r.touchpad_motion((50.0, 0.0), ms(910));
    assert_eq!(moved, update(ContinuousKind::Previews, 50.0));
    assert_eq!(
        r.touchpad_end(false, ms(1000)),
        end(ContinuousKind::Previews, 0.0, true)
    );
    // The next swipe is one again.
    assert_eq!(r.touchpad_begin(3, true, ms(1100)), GestureEvent::Swallow);
    assert_eq!(
        r.touchpad_motion((50.0, 0.0), ms(1110)),
        begin(ContinuousKind::Scroll, None)
    );
}

#[test]
fn touchpad_paused_state_clears_on_reset_and_non_preview_end() {
    let mut r = touchpad();
    r.set_has_panel(true);
    r.touchpad_begin(3, false, ms(0));
    assert_eq!(r.held_still(), begin(ContinuousKind::Previews, None));
    assert_eq!(
        r.touchpad_end(true, ms(100)),
        end(ContinuousKind::Previews, 0.0, true)
    );
    // A non-preview end before the resume window expires clears paused state.
    assert_eq!(r.touchpad_end(false, ms(120)), GestureEvent::Swallow);
    assert_eq!(r.touchpad_begin(3, true, ms(130)), GestureEvent::Swallow);
    assert_eq!(
        r.touchpad_motion((50.0, 0.0), ms(140)),
        begin(ContinuousKind::Scroll, None)
    );
    r.touchpad_end(false, ms(150));

    // Reset during previews emits Cancel and clears paused state.
    r.touchpad_begin(3, false, ms(200));
    assert_eq!(r.held_still(), begin(ContinuousKind::Previews, None));
    assert_eq!(r.reset(), cancel(ContinuousKind::Previews));
    assert_eq!(r.touchpad_begin(3, true, ms(210)), GestureEvent::Swallow);
    assert_eq!(
        r.touchpad_motion((50.0, 0.0), ms(220)),
        begin(ContinuousKind::Scroll, None)
    );
    assert_eq!(r.place(), None);
}

#[test]
fn touchpad_swipes_do_the_same_as_on_the_screen() {
    let mut r = touchpad();
    r.touchpad_begin(3, true, ms(0));
    assert_eq!(r.touchpad_motion((5.0, 0.0), ms(5)), GestureEvent::Swallow);
    assert_eq!(
        r.touchpad_motion((15.0, 0.0), ms(10)),
        begin(ContinuousKind::Scroll, None)
    );
    let moved = r.touchpad_motion((30.0, 2.0), ms(20));
    assert_eq!(moved, update(ContinuousKind::Scroll, 30.0));
    // One finger lifted before the others.
    assert!(matches!(
        r.touchpad_end(true, ms(21)),
        GestureEvent::Continuous(
            ContinuousKind::Scroll,
            GesturePhase::End { velocity, commit: true }
        ) if velocity > 0.0
    ));

    let swipe_up = |r: &mut Recognizer<u32>, distance: f64, cancelled| {
        r.touchpad_begin(3, true, ms(0));
        r.touchpad_motion((0.0, -distance), ms(50));
        r.touchpad_end(cancelled, ms(60))
    };
    let done = GestureEvent::Trigger(Command::Action(ActionKind::Split));
    assert_eq!(swipe_up(&mut r, 80.0, false), done);
    assert_eq!(swipe_up(&mut r, 80.0, true), GestureEvent::Swallow);
    assert_eq!(swipe_up(&mut r, 5.0, false), GestureEvent::Swallow);
}

#[test]
fn fingers_on_a_touchpad_go_on_after_opening_the_overview() {
    let mut r = touchpad();
    r.touchpad_begin(3, true, ms(0));
    assert_eq!(
        r.touchpad_motion((0.0, 40.0), ms(10)),
        GestureEvent::Swallow
    );
    let opened = r.touchpad_motion((0.0, 40.0), ms(20));
    assert_eq!(
        opened,
        GestureEvent::Trigger(Command::Action(ActionKind::Overview))
    );
    // Once is enough, and a swipe down is never quite straight.
    for step in 0..20 {
        let moved = r.touchpad_motion((6.0, 20.0), ms(30 + step));
        assert_eq!(moved, GestureEvent::Swallow);
    }
    // Then they turn.
    assert_eq!(
        r.touchpad_motion((-15.0, 2.0), ms(60)),
        GestureEvent::Swallow
    );
    let turned = r.touchpad_motion((-15.0, 2.0), ms(70));
    assert_eq!(turned, begin(ContinuousKind::Scroll, None));
    let moved = r.touchpad_motion((-50.0, 0.0), ms(80));
    assert_eq!(moved, update(ContinuousKind::Scroll, -50.0));
    assert!(matches!(
        r.touchpad_end(false, ms(90)),
        GestureEvent::Continuous(
            ContinuousKind::Scroll,
            GesturePhase::End { velocity, commit: true }
        ) if velocity < 0.0
    ));

    // Without a turn, lifting does nothing more.
    r.touchpad_begin(3, true, ms(200));
    r.touchpad_motion((0.0, 80.0), ms(210));
    assert_eq!(r.touchpad_end(false, ms(220)), GestureEvent::Swallow);
}

#[test]
fn touchscreen_swipe_down_opens_overview_mid_swipe_and_turns_to_scroll() {
    let drag_events = |r: &mut Recognizer<u32>, dx: f64, dy: f64, t: u64| {
        let mut events = Vec::new();
        for i in 0..3 {
            let x = 100.0 * f64::from(i + 1);
            let event = r.motion(i, (x + dx, 100.0 + dy), ms(t));
            if event != GestureEvent::Swallow {
                events.push(event);
            }
        }
        events
    };

    let mut r = three_down();
    assert_eq!(drag_events(&mut r, 0.0, 40.0, 10), []);
    // Triggers mid-swipe as soon as average travel crosses SWIPE_DISTANCE (on finger 1).
    assert_eq!(
        drag_events(&mut r, 0.0, 80.0, 20),
        [GestureEvent::Trigger(Command::Action(ActionKind::Overview))]
    );
    // Continuing down does nothing more.
    assert_eq!(drag_events(&mut r, 6.0, 110.0, 30), []);
    // Turning sideways scrolls the overview without lifting.
    let turned = drag_events(&mut r, -40.0, 112.0, 50);
    assert_eq!(turned[0], begin(ContinuousKind::Scroll, None));
    let moved = drag_events(&mut r, -90.0, 112.0, 60);
    assert!(matches!(
        moved.last(),
        Some(GestureEvent::Continuous(ContinuousKind::Scroll, GesturePhase::Update(dx)))
            if *dx < -30.0
    ));
    assert!(matches!(
        lift(&mut r, 70),
        GestureEvent::Continuous(
            ContinuousKind::Scroll,
            GesturePhase::End { velocity, commit: true }
        ) if velocity < 0.0
    ));

    // Without turning, lifting does not trigger Overview a second time.
    let mut r = three_down();
    assert_eq!(
        drag_events(&mut r, 0.0, 80.0, 20),
        [GestureEvent::Trigger(Command::Action(ActionKind::Overview))]
    );
    assert_eq!(lift(&mut r, 30), GestureEvent::Swallow);
}

#[test]
fn briefly_resting_four_fingers_on_the_touchpad_is_a_tap() {
    let mut r = touchpad();
    r.touchpad_begin(4, false, ms(0));
    let tap = GestureEvent::Trigger(Command::Action(ActionKind::Terminal));
    assert_eq!(r.touchpad_end(false, ms(100)), tap);
    r.touchpad_begin(4, false, ms(0));
    assert_eq!(r.touchpad_end(false, ms(900)), GestureEvent::Swallow);
    r.touchpad_begin(4, false, ms(0));
    assert_eq!(r.touchpad_end(true, ms(100)), GestureEvent::Swallow);
}

fn lift(r: &mut Recognizer<u32>, t: u64) -> GestureEvent {
    r.up(0, ms(t));
    r.up(1, ms(t));
    r.up(2, ms(t))
}

fn distance(action: GestureEvent) -> f64 {
    match action {
        GestureEvent::Continuous(ContinuousKind::Scroll, GesturePhase::Update(dx)) => dx,
        other => panic!("expected the swipe to continue, got {other:?}"),
    }
}

#[test]
fn horizontal_swipe_tracks_without_a_jump() {
    let mut r = three_down();
    assert_eq!(r.motion(0, (105.0, 100.0), ms(1)), GestureEvent::Swallow);
    drag(&mut r, 20.0, 0.0, 10);
    let before = distance(drag(&mut r, 21.0, 0.0, 15));
    assert!(before < 15.0, "strip jumped by {before}");
    let after = distance(drag(&mut r, 121.0, 0.0, 20));
    assert!((after - before - 100.0).abs() < 0.01);
}

#[test]
fn everything_stays_captured_until_all_fingers_lift() {
    let mut r = three_down();
    drag(&mut r, 40.0, 0.0, 10);
    assert_eq!(r.up(0, ms(20)), GestureEvent::Swallow);
    assert_eq!(r.up(1, ms(21)), GestureEvent::Swallow);
    assert!(r.is_captured());
    assert!(matches!(
        r.up(2, ms(22)),
        GestureEvent::Continuous(ContinuousKind::Scroll, GesturePhase::End { .. })
    ));
    assert!(!r.is_captured());
    assert_eq!(r.down(0, (100.0, 100.0), ms(0)), GestureEvent::Forward);
}

#[test]
fn losing_a_finger_mid_swipe_keeps_hold() {
    let mut r = three_down();
    let before = distance(drag(&mut r, 60.0, 0.0, 10));
    // Finger 1 drops out and comes back under a new number.
    assert_eq!(r.up(1, ms(20)), GestureEvent::Swallow);
    assert_eq!(distance(r.motion(0, (160.0, 100.0), ms(30))), before);
    assert_eq!(r.down(7, (275.0, 100.0), ms(0)), GestureEvent::Swallow);
    assert_eq!(distance(r.motion(0, (160.0, 100.0), ms(40))), before);
    r.motion(0, (190.0, 100.0), ms(50));
    r.motion(2, (390.0, 100.0), ms(50));
    let after = distance(r.motion(7, (305.0, 100.0), ms(50)));
    assert!((after - before - 30.0).abs() < 0.01);
}

#[test]
fn losing_a_finger_before_the_swipe_starts_is_forgiven() {
    let mut r = three_down();
    r.up(1, ms(5));
    r.motion(0, (130.0, 100.0), ms(10));
    assert!(matches!(
        r.motion(2, (330.0, 100.0), ms(10)),
        GestureEvent::Continuous(ContinuousKind::Scroll, GesturePhase::Update(_))
    ));
}

#[test]
fn wobbly_start_still_becomes_a_swipe() {
    let mut r = three_down();
    assert_eq!(drag(&mut r, 3.0, 20.0, 10), GestureEvent::Swallow);
    assert!(distance(drag(&mut r, 60.0, 22.0, 900)) > 0.0);
}

#[test]
fn swipe_down_counts_unless_taken_back() {
    let lift_down = || {
        let mut r = with("[[gesture]]\nfingers = 3\nswipe = 'down'\naction = 'launcher'");
        assert_eq!(r.down(0, (100.0, 100.0), ms(0)), GestureEvent::Forward);
        assert_eq!(r.down(1, (200.0, 100.0), ms(0)), GestureEvent::Forward);
        assert_eq!(r.down(2, (300.0, 100.0), ms(0)), GestureEvent::TakeOver);
        r
    };
    let mut r = lift_down();
    assert_eq!(drag(&mut r, 5.0, 60.0, 10), GestureEvent::Swallow);
    assert_eq!(drag(&mut r, 40.0, 300.0, 400), GestureEvent::Swallow);
    assert_eq!(
        lift(&mut r, 410),
        GestureEvent::Trigger(Command::Action(ActionKind::Launcher))
    );

    let mut r = lift_down();
    drag(&mut r, 5.0, 200.0, 10);
    drag(&mut r, 5.0, 20.0, 400);
    assert_eq!(lift(&mut r, 410), GestureEvent::Swallow);
}

#[test]
fn swipes_without_a_gesture_do_nothing() {
    let mut r = with("[[gesture]]\nfingers = 3\nswipe = 'up'\naction = 'none'");
    for i in 0..3 {
        r.down(i, (100.0 * f64::from(i + 1), 100.0), ms(0));
    }
    drag(&mut r, 0.0, -80.0, 10);
    assert_eq!(lift(&mut r, 400), GestureEvent::Swallow);
}

fn four_down() -> Recognizer<u32> {
    let mut r = three_down();
    assert_eq!(r.down(3, (400.0, 100.0), ms(30)), GestureEvent::Swallow);
    r
}

#[test]
fn four_fingers_do_not_scroll() {
    let mut r = four_down();
    assert_eq!(drag(&mut r, 200.0, 0.0, 20), GestureEvent::Swallow);
    assert_eq!(r.motion(3, (600.0, 100.0), ms(20)), GestureEvent::Swallow);
    lift(&mut r, 400);
    let done = GestureEvent::Trigger(Command::Action(ActionKind::MoveToMonitor));
    assert_eq!(r.up(3, ms(400)), done);
}

#[test]
fn four_finger_tap_has_to_be_quick_and_still() {
    let tap = |r: &mut Recognizer<u32>, t| {
        lift(r, t);
        r.up(3, ms(t))
    };
    assert_eq!(
        tap(&mut four_down(), 120),
        GestureEvent::Trigger(Command::Action(ActionKind::Terminal))
    );
    assert_eq!(tap(&mut four_down(), 900), GestureEvent::Swallow);
    let mut r = four_down();
    r.motion(0, (100.0, 140.0), ms(50));
    assert_eq!(tap(&mut r, 120), GestureEvent::Swallow);
}

#[test]
fn swipe_up_from_the_bottom_edge() {
    let mut r = recognizer();
    assert_eq!(r.down(0, (500.0, 595.0), ms(0)), GestureEvent::Hold);
    for y in (400..590).rev().step_by(10) {
        assert_eq!(
            r.motion(0, (500.0, y.into()), ms(20)),
            GestureEvent::Swallow
        );
    }
    assert_eq!(r.give_up(), GestureEvent::Swallow, "too late to give up");
    assert_eq!(
        r.up(0, ms(400)),
        GestureEvent::Trigger(Command::Action(ActionKind::Launcher))
    );
}

#[test]
fn other_touches_at_the_edge_still_reach_the_app() {
    // A tap.
    let mut r = recognizer();
    r.down(0, (500.0, 595.0), ms(0));
    assert_eq!(r.up(0, ms(50)), GestureEvent::ReleaseTap);
    let landed = (500.0, 595.0);
    let finger = HeldFinger {
        slot: 0,
        landed,
        current: landed,
    };
    assert_eq!(r.held(), [finger]);

    // Dragging a scrollbar sideways.
    r.down(0, landed, ms(100));
    let current = (530.0, 595.0);
    assert_eq!(r.motion(0, current, ms(110)), GestureEvent::Release);
    assert_eq!(r.held(), [HeldFinger { current, ..finger }]);
    assert_eq!(r.motion(0, (560.0, 590.0), ms(120)), GestureEvent::Forward);
    assert_eq!(r.up(0, ms(130)), GestureEvent::Forward);

    // Press and hold.
    r.down(0, landed, ms(200));
    assert_eq!(r.give_up(), GestureEvent::Release);
    assert_eq!(r.up(0, ms(900)), GestureEvent::Forward);

    // Two fingers, when only one-finger gestures start there.
    let mut r = one_finger_edge();
    r.down(0, landed, ms(1000));
    assert_eq!(r.down(1, (600.0, 500.0), ms(1010)), GestureEvent::Release);
    assert_eq!(r.held().len(), 2);
}

/// The bottom edge without its two-finger gesture.
fn one_finger_edge() -> Recognizer<u32> {
    with("[[gesture]]\nfingers = 2\nswipe = 'up'\nedge = 'bottom'\naction = 'none'")
}

#[test]
fn two_fingers_up_from_the_bottom_edge() {
    let mut r = recognizer();
    assert_eq!(r.down(0, (500.0, 595.0), ms(0)), GestureEvent::Hold);
    assert_eq!(r.down(1, (600.0, 595.0), ms(20)), GestureEvent::Swallow);
    for y in (400..590).rev().step_by(10) {
        r.motion(0, (500.0, y.into()), ms(30));
        r.motion(1, (600.0, y.into()), ms(30));
    }
    assert_eq!(r.up(0, ms(400)), GestureEvent::Swallow);
    let done = GestureEvent::Trigger(Command::Action(ActionKind::OnScreenKeyboard));
    assert_eq!(r.up(1, ms(410)), done);
}

#[test]
fn three_finger_scroll_can_start_at_an_edge() {
    let mut r = one_finger_edge();
    assert_eq!(r.down(0, (100.0, 595.0), ms(0)), GestureEvent::Hold);
    assert_eq!(r.down(1, (200.0, 500.0), ms(5)), GestureEvent::Release);
    assert_eq!(r.down(2, (300.0, 500.0), ms(9)), GestureEvent::TakeOver);
    r.motion(0, (150.0, 595.0), ms(20));
    assert!(matches!(
        r.motion(1, (250.0, 500.0), ms(20)),
        GestureEvent::Continuous(ContinuousKind::Scroll, GesturePhase::Update(_))
    ));
}

/// Four fingers around the middle of the screen, with the first as the thumb.
const HAND: [Position; 4] = [
    (400.0, 400.0),
    (450.0, 200.0),
    (520.0, 190.0),
    (590.0, 220.0),
];

fn hand(config: &str) -> Recognizer<u32> {
    let mut r = with(config);
    for (i, at) in (0..).zip(HAND) {
        r.down(i, at, ms(0));
    }
    r
}

/// Move each finger this far from where it landed, in steps. Returns all that came of it.
fn spread(r: &mut Recognizer<u32>, by: [Position; 4]) -> Vec<GestureEvent> {
    let mut actions = Vec::new();
    for step in 1..=20 {
        let part = f64::from(step) / 20.0;
        for (i, (at, by)) in (0..).zip(HAND.into_iter().zip(by)) {
            let pos = (at.0 + by.0 * part, at.1 + by.1 * part);
            actions.push(r.motion(i, pos, ms(20 * step as u64)));
        }
    }
    actions.retain(|action| *action != GestureEvent::Swallow);
    actions
}

fn lift_hand(r: &mut Recognizer<u32>) -> GestureEvent {
    (0..4).map(|i| r.up(i, ms(500))).last().unwrap()
}

const PINCH_IN: [Position; 4] = [(60.0, -70.0), (20.0, 70.0), (-20.0, 75.0), (-50.0, 60.0)];

#[test]
fn four_finger_pinches_follow_the_fingers() {
    let mut r = hand("");
    let actions = spread(&mut r, PINCH_IN);
    assert_eq!(actions[0], begin(ContinuousKind::Pinch(Pinch::In), None));
    let parts: Vec<_> = actions[1..]
        .iter()
        .map(|action| match action {
            GestureEvent::Continuous(
                ContinuousKind::Pinch(Pinch::In),
                GesturePhase::Update(part),
            ) => *part,
            other => panic!("{other:?}"),
        })
        .collect();
    assert!(parts[0] < 0.1, "it jumped to {}", parts[0]);
    assert!(*parts.last().unwrap() > 0.9);
    assert_eq!(
        lift_hand(&mut r),
        end(ContinuousKind::Pinch(Pinch::In), 0.0, true)
    );

    // A thumb that stays where it is does not make it a swipe.
    let mut r = hand("");
    let still = [(0.0, 0.0), (-30.0, 130.0), (-60.0, 135.0), (-90.0, 120.0)];
    assert_eq!(
        spread(&mut r, still)[0],
        begin(ContinuousKind::Pinch(Pinch::In), None)
    );
    assert_eq!(
        lift_hand(&mut r),
        end(ContinuousKind::Pinch(Pinch::In), 0.0, true)
    );

    let mut r = hand("");
    let out = PINCH_IN.map(|(x, y)| (-x, -y));
    assert_eq!(
        spread(&mut r, out)[0],
        begin(ContinuousKind::Pinch(Pinch::Out), None)
    );
    // Taken back.
    spread(&mut r, [(0.0, 0.0); 4]);
    r.motion(0, HAND[0], ms(450));
    assert_eq!(
        lift_hand(&mut r),
        end(ContinuousKind::Pinch(Pinch::Out), 0.0, false)
    );
}

#[test]
fn uneven_swipes_are_not_pinches() {
    let launcher = GestureEvent::Trigger(Command::Action(ActionKind::Launcher));
    // Fingers curl on the way, and the thumb does not go as far.
    let mut r = hand("");
    let up = [
        (20.0, -90.0),
        (10.0, -180.0),
        (0.0, -190.0),
        (-20.0, -170.0),
    ];
    assert_eq!(spread(&mut r, up), []);
    assert_eq!(lift_hand(&mut r), launcher);

    // Very fast, with one finger reported after the other.
    let mut r = hand("");
    for step in 1..=3 {
        for (i, at) in (0..).zip(HAND) {
            let pos = (at.0, at.1 - 100.0 * f64::from(step));
            assert_eq!(r.motion(i, pos, ms(8 * step as u64)), GestureEvent::Swallow);
        }
    }
    assert_eq!(lift_hand(&mut r), launcher);
    let mut r = recognizer();
    r.down(0, (500.0, 595.0), ms(0));
    r.down(1, (520.0, 595.0), ms(0));
    for step in 1..=3 {
        for i in 0..2 {
            let pos = (500.0 + 20.0 * f64::from(i), 595.0 - 100.0 * f64::from(step));
            assert_eq!(r.motion(i, pos, ms(8 * step as u64)), GestureEvent::Swallow);
        }
    }
    r.up(0, ms(40));
    let keyboard = GestureEvent::Trigger(Command::Action(ActionKind::OnScreenKeyboard));
    assert_eq!(r.up(1, ms(40)), keyboard);

    // One finger drops out and comes back.
    let mut r = hand("");
    for i in 0..4 {
        let at = HAND[i as usize];
        r.motion(i, (at.0, at.1 - 60.0), ms(50));
    }
    r.up(1, ms(60));
    for i in [0, 2, 3] {
        let at = HAND[i as usize];
        r.motion(i, (at.0, at.1 - 100.0), ms(70));
    }
    assert_eq!(r.down(1, (450.0, 100.0), ms(80)), GestureEvent::Swallow);
    for i in 0..4 {
        let at = HAND[i as usize];
        assert_eq!(
            r.motion(i, (at.0, at.1 - 150.0), ms(90)),
            GestureEvent::Swallow
        );
    }
    assert_eq!(lift_hand(&mut r), launcher);
}

#[test]
fn pinches_can_do_other_things_or_nothing() {
    let quit = "[[gesture]]\nfingers = 4\npinch = 'in'\naction = 'quit'";
    let mut r = hand(quit);
    assert_eq!(spread(&mut r, PINCH_IN), []);
    assert_eq!(
        lift_hand(&mut r),
        GestureEvent::Trigger(Command::Action(ActionKind::Quit))
    );
    let mut r = hand(quit);
    spread(&mut r, PINCH_IN);
    for (i, at) in (0..).zip(HAND) {
        r.motion(i, at, ms(450));
    }
    assert_eq!(lift_hand(&mut r), GestureEvent::Swallow);

    let mut r = hand("[[gesture]]\nfingers = 4\npinch = 'in'\naction = 'none'");
    assert_eq!(spread(&mut r, PINCH_IN), []);
    assert_eq!(lift_hand(&mut r), GestureEvent::Swallow);
    assert_eq!(r.take_report().unwrap(), "4 fingers, pinch in: no action");
}

#[test]
fn two_finger_pinches_need_a_region_and_go_to_the_app_otherwise() {
    let region = "[[region]]\nname = 'r'\nx = 0\ny = 0\nwidth = 50\nheight = 100
        [[gesture]]\nfingers = 2\npinch = 'out'\nregion = 'r'\naction = 'float'";
    let pinch = |r: &mut Recognizer<u32>, y: f64, by: f64| {
        r.down(0, (200.0, y), ms(0));
        r.down(1, (300.0, y), ms(10));
        r.motion(0, (200.0 - by, y), ms(20));
        r.motion(1, (300.0 + by, y), ms(30))
    };
    let mut r = with(region);
    assert_eq!(pinch(&mut r, 300.0, 40.0), GestureEvent::Swallow);
    r.up(0, ms(40));
    assert_eq!(
        r.up(1, ms(50)),
        GestureEvent::Trigger(Command::Action(ActionKind::Float))
    );
    assert_eq!(
        pinch(&mut with(region), 300.0, -40.0),
        GestureEvent::Release
    );
    // At an edge with other gestures, the app gets it as soon as it is a pinch.
    assert_eq!(pinch(&mut with(""), 595.0, 40.0), GestureEvent::Release);
    assert_eq!(pinch(&mut with(""), 300.0, 40.0), GestureEvent::Forward);
}

#[test]
fn touchpad_pinches() {
    let mut r = touchpad();
    r.touchpad_begin(4, true, ms(0));
    assert_eq!(r.touchpad_pinch(0.9, ms(10)), GestureEvent::Swallow);
    assert_eq!(
        r.touchpad_pinch(0.75, ms(20)),
        begin(ContinuousKind::Pinch(Pinch::In), None)
    );
    assert_eq!(
        r.touchpad_pinch(0.3, ms(30)),
        update(ContinuousKind::Pinch(Pinch::In), 1.0)
    );
    assert_eq!(
        r.touchpad_end(false, ms(40)),
        end(ContinuousKind::Pinch(Pinch::In), 0.0, true)
    );

    r.touchpad_begin(4, true, ms(100));
    r.touchpad_pinch(1.5, ms(110));
    assert_eq!(r.reset(), cancel(ContinuousKind::Pinch(Pinch::Out)));
    // Three fingers have no pinch.
    r.touchpad_begin(3, true, ms(200));
    assert_eq!(r.touchpad_pinch(0.5, ms(210)), GestureEvent::Swallow);
    assert_eq!(r.touchpad_end(false, ms(220)), GestureEvent::Swallow);
}

#[test]
fn region_gestures() {
    let mut r = with(
        "[[region]]
        name = 'corner'
        x = 80
        y = 0
        width = 20
        height = 20
        [[gesture]]
        fingers = 2
        tap = true
        region = 'corner'
        run = 'grim'
        [[gesture]]
        fingers = 1
        swipe = 'left'
        region = 'corner'
        action = 'scroll'",
    );
    assert_eq!(r.down(0, (900.0, 50.0), ms(0)), GestureEvent::Hold);
    assert_eq!(r.down(1, (950.0, 50.0), ms(10)), GestureEvent::Swallow);
    assert_eq!(r.up(0, ms(90)), GestureEvent::Swallow);
    assert_eq!(
        r.up(1, ms(95)),
        GestureEvent::Trigger(Command::Run("grim".into()))
    );

    assert_eq!(r.down(0, (900.0, 50.0), ms(200)), GestureEvent::Hold);
    assert_eq!(
        r.motion(0, (880.0, 50.0), ms(210)),
        begin(ContinuousKind::Scroll, None)
    );
    assert_eq!(
        r.motion(0, (780.0, 50.0), ms(220)),
        update(ContinuousKind::Scroll, -100.0)
    );

    r.reset();
    assert_eq!(r.down(0, (500.0, 50.0), ms(300)), GestureEvent::Forward);
}

#[test]
fn extra_touch_during_a_swipe_does_not_stop_it() {
    let mut r = three_down();
    let before = distance(drag(&mut r, 40.0, 0.0, 10));
    assert_eq!(r.down(3, (900.0, 700.0), ms(0)), GestureEvent::Swallow);
    assert!(distance(drag(&mut r, 200.0, 0.0, 20)) > before);
}

#[test]
fn release_velocity_reflects_the_end_of_the_swipe() {
    let mut r = three_down();
    for step in 1..=20 {
        drag(&mut r, 20.0 * step as f64, 0.0, 10 * step);
    }
    let GestureEvent::Continuous(ContinuousKind::Scroll, GesturePhase::End { velocity: v, .. }) =
        lift(&mut r, 200)
    else {
        panic!("swipe did not end");
    };
    assert!((v - 2000.0).abs() < 200.0, "velocity was {v}");
}

#[test]
fn holding_still_before_lifting_means_no_velocity() {
    let mut r = three_down();
    for step in 1..=20 {
        drag(&mut r, 20.0 * step as f64, 0.0, 10 * step);
    }
    assert_eq!(lift(&mut r, 900), end(ContinuousKind::Scroll, 0.0, true));
}

#[test]
fn pausing_within_velocity_window_damps_velocity() {
    let swipe = |lift_at| {
        let mut r = three_down();
        for step in 1..=20 {
            drag(&mut r, 20.0 * step as f64, 0.0, 10 * step);
        }
        let GestureEvent::Continuous(ContinuousKind::Scroll, GesturePhase::End { velocity: v, .. }) =
            lift(&mut r, lift_at)
        else {
            panic!("swipe did not end");
        };
        v
    };
    let fast = swipe(200);
    let paused = swipe(260);
    assert!(fast > 1800.0, "expected fast velocity, got {fast}");
    assert!(
        paused < fast * 0.35,
        "pause should damp velocity: paused={paused}, fast={fast}"
    );

    // Non-monotonic lift timestamp returns zero velocity instead of panicking.
    let mut r = three_down();
    drag(&mut r, 40.0, 0.0, 50);
    assert_eq!(lift(&mut r, 10), end(ContinuousKind::Scroll, 0.0, true));
}

#[test]
fn touchpad_control_panel_pull_has_no_x() {
    let mut r = with_source(
        "[[gesture]]\nfingers = 3\nswipe = 'down'\naction = 'control-panel'",
        Source::Touchpad,
    );
    r.set_has_panel(true);
    assert_eq!(r.touchpad_begin(3, true, ms(0)), GestureEvent::Swallow);
    assert_eq!(
        r.touchpad_motion((0.0, 20.0), ms(10)),
        begin(ContinuousKind::PullPanel, None)
    );
    assert_eq!(
        r.touchpad_motion((0.0, 50.0), ms(20)),
        update(ContinuousKind::PullPanel, 50.0)
    );
}

#[test]
fn single_finger_swipe_releases_when_only_two_finger_swipe_is_bound() {
    let mut r = with("[[gesture]]\nfingers = 1\nswipe = 'up'\nedge = 'bottom'\naction = 'none'");
    assert_eq!(r.down(0, (500.0, 595.0), ms(0)), GestureEvent::Hold);
    assert_eq!(r.motion(0, (500.0, 570.0), ms(10)), GestureEvent::Release);
    assert_eq!(r.held().len(), 1);
    assert_eq!(r.motion(0, (500.0, 490.0), ms(20)), GestureEvent::Forward);
    assert_eq!(r.up(0, ms(30)), GestureEvent::Forward);

    // A two-finger swipe from the same edge still triggers its command.
    assert_eq!(r.down(0, (500.0, 595.0), ms(100)), GestureEvent::Hold);
    assert_eq!(r.down(1, (600.0, 595.0), ms(110)), GestureEvent::Swallow);
    assert_eq!(r.motion(0, (500.0, 570.0), ms(120)), GestureEvent::Swallow);
    assert_eq!(r.motion(1, (600.0, 570.0), ms(120)), GestureEvent::Swallow);
    assert_eq!(r.motion(0, (500.0, 490.0), ms(130)), GestureEvent::Swallow);
    assert_eq!(r.motion(1, (600.0, 490.0), ms(130)), GestureEvent::Swallow);
    assert_eq!(r.up(0, ms(140)), GestureEvent::Swallow);
    assert_eq!(
        r.up(1, ms(150)),
        GestureEvent::Trigger(Command::Action(ActionKind::OnScreenKeyboard))
    );
}

#[test]
fn stray_lift_is_not_sent_to_the_app() {
    let mut r: Recognizer<u32> = recognizer();
    assert_eq!(r.up(4, ms(0)), GestureEvent::Swallow);
}

#[test]
fn reset_cancels_all_continuous_gestures() {
    let mut r = three_down();
    drag(&mut r, 40.0, 0.0, 10);
    assert_eq!(r.reset(), cancel(ContinuousKind::Scroll));
    assert_eq!(r.place(), None);
    assert_eq!(r.down(0, (100.0, 100.0), ms(0)), GestureEvent::Forward);

    let mut r = recognizer();
    r.set_has_panel(true);
    assert_eq!(r.down(0, (300.0, 3.0), ms(0)), GestureEvent::Hold);
    assert_eq!(
        r.motion(0, (300.0, 23.0), ms(10)),
        begin(ContinuousKind::PullPanel, Some(300.0))
    );
    assert_eq!(r.reset(), cancel(ContinuousKind::PullPanel));

    let mut r = three_down();
    r.set_has_panel(true);
    assert_eq!(r.held_still(), begin(ContinuousKind::Previews, Some(200.0)));
    assert_eq!(r.reset(), cancel(ContinuousKind::Previews));

    let mut r = hand("");
    assert_eq!(
        spread(&mut r, PINCH_IN)[0],
        begin(ContinuousKind::Pinch(Pinch::In), None)
    );
    assert_eq!(r.reset(), cancel(ContinuousKind::Pinch(Pinch::In)));
}

#[test]
fn bar_taps_and_horizontal_slides_are_never_held() {
    let mut r = recognizer();
    r.set_has_panel(true);
    // Tap on the bar goes straight through with no Hold and no capture.
    assert_eq!(
        r.down_on_bar(0, (500.0, 570.0), ms(0), true),
        GestureEvent::Forward
    );
    assert!(!r.is_captured());
    assert_eq!(r.give_up(), GestureEvent::Swallow);
    assert_eq!(r.up(0, ms(50)), GestureEvent::Forward);

    // Horizontal slide (even with slight upward wobble) releases to Forwarding.
    assert_eq!(
        r.down_on_bar(0, (500.0, 570.0), ms(100), true),
        GestureEvent::Forward
    );
    assert_eq!(r.motion(0, (520.0, 560.0), ms(110)), GestureEvent::Forward);
    assert!(!r.is_captured());
    // Subsequent upward curve stays forwarded to the bar.
    assert_eq!(r.motion(0, (540.0, 480.0), ms(120)), GestureEvent::Forward);
    assert!(!r.is_captured());
    assert_eq!(r.up(0, ms(130)), GestureEvent::Forward);
}

#[test]
fn bar_swipe_up_obeys_config_including_none_and_regions() {
    // Default 1-finger up triggers Launcher (even when y is above edge-size via extra_bottom).
    let mut r = recognizer();
    assert_eq!(
        r.down_on_bar(0, (500.0, 570.0), ms(0), true),
        GestureEvent::Forward
    );
    assert!(!r.is_captured());
    assert_eq!(r.motion(0, (500.0, 550.0), ms(10)), GestureEvent::Swallow);
    assert!(r.is_captured());
    assert_eq!(r.motion(0, (500.0, 490.0), ms(20)), GestureEvent::Swallow);
    assert_eq!(
        r.up(0, ms(30)),
        GestureEvent::Trigger(Command::Action(ActionKind::Launcher))
    );

    // Default 2-finger up triggers OnScreenKeyboard.
    let mut r = recognizer();
    assert_eq!(
        r.down_on_bar(0, (500.0, 570.0), ms(0), true),
        GestureEvent::Forward
    );
    assert_eq!(
        r.down_on_bar(1, (540.0, 570.0), ms(5), true),
        GestureEvent::Forward
    );
    assert!(!r.is_captured());
    assert_eq!(r.motion(0, (500.0, 530.0), ms(10)), GestureEvent::Forward);
    assert_eq!(r.motion(1, (540.0, 530.0), ms(10)), GestureEvent::Swallow);
    assert!(r.is_captured());
    assert_eq!(r.motion(0, (500.0, 490.0), ms(20)), GestureEvent::Swallow);
    assert_eq!(r.motion(1, (540.0, 490.0), ms(20)), GestureEvent::Swallow);
    assert_eq!(r.up(0, ms(30)), GestureEvent::Swallow);
    assert_eq!(
        r.up(1, ms(35)),
        GestureEvent::Trigger(Command::Action(ActionKind::OnScreenKeyboard))
    );

    // action = "none" lets swipe-up stay Forward without triggering anything.
    let mut r = with(
        "[[gesture]]\nfingers = 1\nswipe = 'up'\nedge = 'bottom'\naction = 'none'\n\
         [[gesture]]\nfingers = 2\nswipe = 'up'\nedge = 'bottom'\naction = 'none'",
    );
    assert_eq!(
        r.down_on_bar(0, (500.0, 595.0), ms(0), true),
        GestureEvent::Forward
    );
    assert_eq!(r.motion(0, (500.0, 490.0), ms(20)), GestureEvent::Forward);
    assert!(!r.is_captured());
    assert_eq!(r.up(0, ms(30)), GestureEvent::Forward);

    // Overlapping region wins over bottom edge, and Overview opens mid-swipe.
    let mut r = with(
        "[[region]]\nname = 'bar-left'\nx = 0\ny = 90\nwidth = 30\nheight = 10\n\
         [[gesture]]\nfingers = 1\nswipe = 'up'\nregion = 'bar-left'\naction = 'overview'",
    );
    assert_eq!(
        r.down_on_bar(0, (100.0, 580.0), ms(0), true),
        GestureEvent::Forward
    );
    assert_eq!(
        r.motion(0, (100.0, 510.0), ms(10)),
        GestureEvent::Trigger(Command::Action(ActionKind::Overview))
    );
    assert!(r.is_captured());
    assert_eq!(r.up(0, ms(20)), GestureEvent::Swallow);
}

#[test]
fn three_and_four_finger_gestures_starting_on_bar_escalate() {
    // Two fingers on bar + third on app escalates cleanly.
    let mut r = recognizer();
    assert_eq!(
        r.down_on_bar(0, (200.0, 590.0), ms(0), true),
        GestureEvent::Forward
    );
    assert_eq!(
        r.down_on_bar(1, (260.0, 590.0), ms(0), true),
        GestureEvent::Forward
    );
    assert_eq!(r.down(2, (320.0, 300.0), ms(5)), GestureEvent::TakeOver);
    assert!(r.is_captured());
    assert!(r.tracks(&0) && r.tracks(&1) && r.tracks(&2));
    r.motion(0, (240.0, 590.0), ms(15));
    r.motion(1, (300.0, 590.0), ms(15));
    assert!(matches!(
        r.motion(2, (360.0, 300.0), ms(15)),
        GestureEvent::Continuous(ContinuousKind::Scroll, GesturePhase::Update(_))
    ));
    r.reset();

    // Three fingers starting on the bar escalate even when bottom-edge gestures are disabled.
    let mut r = with(
        "[[gesture]]\nfingers = 1\nswipe = 'up'\nedge = 'bottom'\naction = 'none'\n\
         [[gesture]]\nfingers = 2\nswipe = 'up'\nedge = 'bottom'\naction = 'none'",
    );
    assert_eq!(
        r.down_on_bar(0, (200.0, 590.0), ms(0), true),
        GestureEvent::Forward
    );
    assert_eq!(
        r.down_on_bar(1, (260.0, 590.0), ms(0), true),
        GestureEvent::Forward
    );
    assert_eq!(
        r.down_on_bar(2, (320.0, 590.0), ms(5), true),
        GestureEvent::TakeOver
    );
    assert!(r.is_captured());
    assert_eq!(
        r.down_on_bar(3, (380.0, 590.0), ms(10), true),
        GestureEvent::Swallow
    );
}
