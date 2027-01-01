use super::*;
use crate::map::tests::{look, strip};

const NEEDS: [f64; 9] = [120.0; 9];
const Y: f64 = 25.0;

struct Bar {
    touch: Touch,
    strip: Strip,
    look: Look,
    options: Options,
    open: bool,
    time: f64,
}

impl Bar {
    /// Eight windows, with the fourth showing.
    fn new(start_anywhere: bool, short_slides: bool) -> Self {
        let mut strip = strip(&[0, 1, 2, 3, 4, 5, 6, 7]);
        (strip.focus, strip.position) = (3, 3.0);
        Self {
            touch: Touch::default(),
            strip,
            look: look(),
            options: Options {
                start_anywhere,
                short_slides,
            },
            open: false,
            time: 0.0,
        }
    }

    fn with(&mut self, what: impl FnOnce(&mut Touch, &Scene) -> Vec<Act>) -> Vec<Act> {
        let pieces = map::pieces(&self.strip, &NEEDS, &self.look);
        let scene = Scene {
            strip: &self.strip,
            needs: &NEEDS,
            pieces: &pieces,
            look: &self.look,
            options: self.options,
            open: self.open,
        };
        what(&mut self.touch, &scene)
    }

    fn down(&mut self, x: f64, y: f64) -> Vec<Act> {
        let (time, now) = (self.time, self.now());
        self.with(|touch, scene| touch.down(0, (x, y), time, now, scene))
    }

    /// Move there in this many milliseconds.
    fn go(&mut self, from: (f64, f64), to: (f64, f64), millis: f64) -> Vec<Act> {
        let mut acts = Vec::new();
        let steps = (millis / 8.0).max(1.0) as u32;
        for step in 1..=steps {
            self.time += millis / f64::from(steps);
            let part = f64::from(step) / f64::from(steps);
            let pos = (
                from.0 + (to.0 - from.0) * part,
                from.1 + (to.1 - from.1) * part,
            );
            let (time, now) = (self.time, self.now());
            acts.extend(self.with(|touch, scene| touch.wait(now, scene)));
            acts.extend(self.with(|touch, scene| touch.motion(0, pos, time, now, scene)));
        }
        acts
    }

    fn up(&mut self) -> Vec<Act> {
        let time = self.time;
        self.with(|touch, scene| touch.up(0, time, scene))
    }

    fn now(&self) -> Duration {
        Duration::from_secs_f64(self.time / 1000.0)
    }

    fn middle_of(&self, page: usize) -> f64 {
        let pieces = map::pieces(&self.strip, &NEEDS, &self.look);
        let place = pieces.iter().find(|p| p.page == page).unwrap().place;
        place.x + place.w / 2.0
    }
}

const ALL_OPTIONS: [(bool, bool); 4] = [(true, true), (true, false), (false, true), (false, false)];

#[test]
fn a_flick_goes_one_window_and_the_bar_stays_small() {
    for (anywhere, short) in ALL_OPTIONS {
        for (dx, page) in [(30.0, 4), (130.0, 4), (-60.0, 2), (12.0, 3)] {
            let mut bar = Bar::new(anywhere, short);
            bar.down(684.0, Y);
            let acts = bar.go((684.0, Y), (684.0 + dx, Y), 120.0);
            assert!(acts.iter().all(|act| match act {
                Act::Slide(to) => (to - 3.0).abs() <= FLICK_PEEK + 0.01,
                _ => false,
            }));
            assert_eq!(bar.up(), [Act::Page(page), Act::Shrink], "{dx}");
        }
    }
}

#[test]
fn a_short_slide_goes_from_window_to_window() {
    let mut bar = Bar::new(true, true);
    // Far from the bar itself.
    bar.down(1000.0, Y);
    let acts = bar.go((1000.0, Y), (1000.0 + 9.0 + 2.0 * 44.0, Y), 600.0);
    assert!(acts.iter().any(|act| matches!(act, Act::Grow(Some(_)))));
    let Some(Act::Slide(to)) = acts.last() else {
        panic!("{acts:?}");
    };
    assert!((to - 5.0).abs() < 0.2, "{to}");
    assert_eq!(bar.up(), [Act::Page(5), Act::Shrink]);

    // All windows are in reach, however close the edge of the screen is.
    for (x, end, page) in [(120.0, 5.0, 0), (1250.0, 1363.0, 8)] {
        let mut bar = Bar::new(true, true);
        bar.down(x, Y);
        bar.go((x, Y), (end, Y), 600.0);
        assert_eq!(bar.up()[0], Act::Page(page));
    }
}

#[test]
fn fingers_on_the_windows_can_hold_the_bar() {
    let hold = |bar: &mut Bar, x: f64| {
        let acts = bar.with(|touch, scene| touch.hold(x, scene));
        bar.open = true;
        acts
    };
    let mut bar = Bar::new(true, true);
    assert_eq!(hold(&mut bar, 600.0), [Act::Open(Some(600.0))]);
    // Without a slide, the previews stay for a tap.
    assert_eq!(bar.with(|touch, scene| touch.hold_to(9.0, scene)), []);
    assert_eq!(bar.with(|touch, scene| touch.hold_end(scene)), []);
    assert!(!bar.touch.is_down());

    // They can go on from there.
    assert_eq!(hold(&mut bar, 600.0), []);
    bar.with(|touch, scene| touch.hold_to(13.0, scene));
    let to = 13.0 + 2.0 * HOLD_STEP;
    let acts = bar.with(|touch, scene| touch.hold_to(to, scene));
    assert_eq!(acts, [Act::Slide(5.0)]);
    assert_eq!(bar.touch.selected(), Some(5.0));
    let acts = bar.with(|touch, scene| touch.hold_end(scene));
    assert_eq!(acts, [Act::Page(5), Act::Close]);

    // All windows are in reach.
    for (x, end, page) in [(200.0, 60.0, 0), (1100.0, 1310.0, 8)] {
        let mut bar = Bar::new(true, true);
        hold(&mut bar, x);
        let side = f64::copysign(13.0, end - x);
        bar.with(|touch, scene| touch.hold_to(side, scene));
        bar.with(|touch, scene| touch.hold_to(end - x, scene));
        let acts = bar.with(|touch, scene| touch.hold_end(scene));
        assert_eq!(acts[0], Act::Page(page));
    }

    // The bar stays where it is when it should.
    let mut bar = Bar::new(false, true);
    assert_eq!(hold(&mut bar, 600.0), [Act::Open(None)]);

    // Cancelling a hold after sliding closes previews without switching pages.
    let mut bar = Bar::new(true, true);
    assert_eq!(hold(&mut bar, 600.0), [Act::Open(Some(600.0))]);
    bar.with(|touch, scene| touch.hold_to(13.0, scene));
    assert_eq!(
        bar.with(|touch, scene| touch.hold_to(13.0 + 2.0 * HOLD_STEP, scene)),
        [Act::Slide(5.0)]
    );
    assert_eq!(
        bar.with(|touch, scene| touch.hold_cancel(scene)),
        [Act::Close]
    );
    assert!(!bar.touch.is_down());
    assert_eq!(bar.with(|touch, scene| touch.hold_cancel(scene)), []);

    // Cancelling a hold that has not started sliding still closes previews if open.
    assert_eq!(hold(&mut bar, 600.0), []);
    assert_eq!(
        bar.with(|touch, scene| touch.hold_cancel(scene)),
        [Act::Close]
    );
    bar.open = false;
    assert_eq!(bar.with(|touch, scene| touch.hold_cancel(scene)), []);
}

#[test]
fn without_the_options_a_finger_points_at_windows() {
    let mut bar = Bar::new(false, false);
    bar.down(1000.0, Y);
    assert_eq!(bar.go((1000.0, Y), (900.0, Y), 400.0), []);
    assert_eq!(bar.up(), []);

    let from = bar.middle_of(3);
    bar.down(from, Y);
    bar.look.grown = 1.0;
    // Where it is once it is the active one.
    bar.strip.position = 6.0;
    let to = bar.middle_of(6);
    bar.strip.position = 3.0;
    bar.go((from, Y), (to, Y), 600.0);
    assert_eq!(bar.up(), [Act::Page(6), Act::Shrink]);
}

#[test]
fn a_tap_goes_to_that_window_or_opens_something() {
    let mut bar = Bar::new(true, true);
    let (x, last) = (bar.middle_of(1), bar.middle_of(8));
    assert_eq!(bar.down(x, Y), []);
    assert_eq!(bar.up(), [Act::Window(2)]);
    bar.down(last, Y);
    assert_eq!(bar.up(), [Act::New(8)]);
    // There is nothing beside the bar.
    bar.down(100.0, Y);
    assert_eq!(bar.up(), []);
}

#[test]
fn holding_opens_previews_to_choose_from() {
    let mut bar = Bar::new(true, true);
    bar.down(684.0, Y);
    assert_eq!(bar.touch.deadline(false), Some(HOLD_TIME));
    bar.time = 500.0;
    let now = bar.now();
    let acts = bar.with(|touch, scene| touch.wait(now, scene));
    assert_eq!(acts, [Act::Open(Some(684.0))]);
    (bar.open, bar.look.open, bar.look.height) = (true, 1.0, 250.0);
    // It can let go and tap one.
    assert_eq!(bar.up(), []);
    let x = bar.middle_of(6);
    bar.down(x, 150.0);
    assert_eq!(bar.up(), [Act::Window(7), Act::Close]);
    // Or slide to one.
    bar.down(x, 150.0);
    bar.go((x, 150.0), (x - 13.0 - 44.0, 150.0), 300.0);
    assert_eq!(bar.up(), [Act::Page(2), Act::Close]);

    let search = map::search(&bar.look);
    let (x, y) = (search.x + 10.0, search.y + 10.0);
    assert_eq!(bar.down(x, y), [Act::Close, Act::Search]);
    assert_eq!(bar.down(20.0, 150.0), [Act::Close]);
}

#[test]
fn windows_follow_a_finger_and_keep_its_speed() {
    let mut drag = Drag::default();
    drag.down(3, (600.0, 300.0), 0.0);
    assert_eq!(drag.motion(3, (595.0, 300.0), 10.0), []);
    assert_eq!(
        drag.motion(3, (580.0, 300.0), 20.0),
        [DragAct::Grab, DragAct::Move(0.0)]
    );
    assert_eq!(drag.motion(3, (560.0, 300.0), 30.0), [DragAct::Move(-20.0)]);
    let [DragAct::Fling(speed)] = drag.up(3, 30.0)[..] else {
        panic!("no fling");
    };
    assert!((-1400.0..-1200.0).contains(&speed), "{speed}");
    // After a rest there is no speed left.
    drag.down(3, (600.0, 300.0), 0.0);
    drag.motion(3, (500.0, 300.0), 20.0);
    assert_eq!(drag.up(3, 500.0), [DragAct::Fling(0.0)]);
    drag.down(3, (600.0, 300.0), 0.0);
    assert_eq!(drag.up(3, 50.0), [DragAct::Tap(600.0, 300.0)]);
    // Windows that already go on by themselves are left alone.
    drag.down(3, (600.0, 300.0), 0.0);
    drag.motion(3, (500.0, 300.0), 20.0);
    drag.up(3, 20.0);
    assert_eq!(drag.cancel(), []);
}

#[test]
fn swiping_up_is_left_to_the_compositor() {
    let mut bar = Bar::new(true, true);
    // 1-finger slow/distance swipe up does not trigger Overview.
    bar.down(600.0, Y);
    assert_eq!(bar.go((600.0, Y), (600.0, Y - 60.0), 200.0), []);
    assert_eq!(bar.up(), []);

    // 1-finger fast swipe up does not trigger Overview.
    bar.down(600.0, Y);
    assert_eq!(bar.go((600.0, Y), (600.0, Y - 24.0), 40.0), []);
    assert_eq!(bar.up(), []);

    // 2-finger swipe up does not trigger Keyboard.
    bar.down(600.0, Y);
    let (time, now) = (bar.time, bar.now());
    bar.with(|touch, scene| touch.down(1, (700.0, Y), time, now, scene));
    assert_eq!(bar.go((600.0, Y), (600.0, Y - 60.0), 200.0), []);
    assert_eq!(bar.up(), []);

    // Taps and horizontal flicks stay immediate and unaffected.
    let x = bar.middle_of(1);
    assert_eq!(bar.down(x, Y), []);
    assert_eq!(bar.up(), [Act::Window(2)]);

    bar.down(684.0, Y);
    bar.go((684.0, Y), (720.0, Y), 30.0);
    assert_eq!(bar.up(), [Act::Page(4), Act::Shrink]);
}

#[test]
fn velocity_tracker_handles_short_flicks_slow_drags_and_pauses() {
    // Fast 20ms single-sample flick still goes one window on.
    let mut bar = Bar::new(true, true);
    bar.down(684.0, Y);
    bar.time += 20.0;
    let (time, now) = (bar.time, bar.now());
    bar.with(|touch, scene| touch.motion(0, (708.0, Y), time, now, scene));
    assert_eq!(bar.up(), [Act::Page(4), Act::Shrink]);

    // Tiny 12px flick stays on the current window.
    let mut bar = Bar::new(true, true);
    bar.down(684.0, Y);
    bar.go((684.0, Y), (696.0, Y), 30.0);
    assert_eq!(bar.up(), [Act::Page(3), Act::Shrink]);

    // Slow drag past FLICK_WHOLE (230ms) with < 0.5 page displacement does not nudge.
    let mut bar = Bar::new(true, true);
    bar.down(684.0, Y);
    bar.go((684.0, Y), (713.0, Y), 600.0);
    assert_eq!(bar.up(), [Act::Page(3), Act::Shrink]);

    // Slow start past FLICK_TIME followed by a fast tail nudges one window on.
    let mut bar = Bar::new(true, true);
    bar.down(684.0, Y);
    bar.go((684.0, Y), (694.0, Y), 100.0);
    bar.go((694.0, Y), (694.0, Y), 250.0);
    bar.go((694.0, Y), (712.0, Y), 40.0);
    assert_eq!(bar.up(), [Act::Page(4), Act::Shrink]);

    // Pausing past VELOCITY_WINDOW before lifting clears nudge velocity.
    let mut bar = Bar::new(true, true);
    bar.down(684.0, Y);
    bar.go((684.0, Y), (694.0, Y), 100.0);
    bar.go((694.0, Y), (694.0, Y), 250.0);
    bar.go((694.0, Y), (712.0, Y), 40.0);
    bar.time += 100.0;
    assert_eq!(bar.up(), [Act::Page(3), Act::Shrink]);
}
