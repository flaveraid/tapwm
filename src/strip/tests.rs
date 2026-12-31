use super::*;
use crate::animation::Curve;

const T0: Duration = Duration::from_secs(100);

fn settle(strip: &mut Strip<u32>) {
    let mut now = T0;
    for _ in 0..240 {
        now += Duration::from_millis(16);
        strip.tick(now);
    }
    assert!(!strip.is_settling(), "animation never finished");
}

fn timings() -> Timings {
    Timings {
        slide: Timing {
            duration: Duration::from_millis(400),
            curve: Curve::Spring,
        },
        split: Timing {
            duration: Duration::from_millis(200),
            curve: Curve::Linear,
        },
        ..Timings::default()
    }
}

fn strip(n: u32) -> Strip<u32> {
    let mut s = Strip::new((1000, 500), 20);
    s.set_timings(timings());
    for i in 0..n {
        s.insert(i, T0);
    }
    settle(&mut s);
    s
}

fn on_screen(s: &Strip<u32>) -> Vec<(u32, f64)> {
    s.visible().map(|p| (*p.item, p.x)).collect()
}

#[test]
fn new_windows_open_right_of_focus_and_fill_the_screen() {
    let mut s = strip(3);
    assert_eq!(on_screen(&s), [(2, 0.0)]);
    s.move_focus(-2, T0);
    s.insert(9, T0);
    settle(&mut s);
    assert_eq!(s.items().collect::<Vec<_>>(), [&0, &9, &1, &2]);
    assert_eq!(on_screen(&s), [(9, 0.0)]);
}

#[test]
fn moving_a_page_keeps_focus_on_the_same_window() {
    for focus in 0..4 {
        for from in 0..4 {
            for to in 0..5 {
                let mut s = strip(4);
                s.focus(&focus, T0);
                s.move_page(from, to);
                let mut wanted: Vec<u32> = (0..4).collect();
                let moved = wanted.remove(from);
                wanted.insert(to.min(3), moved);
                assert!(s.items().eq(&wanted));
                assert_eq!(s.focused(), Some(&focus));
                assert_eq!(on_screen(&s), [(focus, 0.0)]);
            }
        }
    }
    // Windows side by side stay together, and the empty screen stays last.
    let mut s = strip(3);
    s.toggle_split(T0);
    s.move_page(1, 0);
    assert!(s.items().eq(&[1, 2, 0]));
    s.move_focus(5, T0);
    s.move_page(1, 0);
    assert_eq!((s.focused(), s.focused_page()), (None, 2));
}

#[test]
fn drag_follows_the_fingers() {
    let mut s = strip(2);
    s.drag_begin();
    s.drag_to(300.0);
    assert_eq!(on_screen(&s), [(0, -720.0), (1, 300.0)]);
}

#[test]
fn long_drag_moves_one_window_and_short_drag_returns() {
    let mut s = strip(3);
    s.drag_begin();
    s.drag_to(80.0);
    s.drag_end(0.0, T0);
    settle(&mut s);
    assert_eq!(s.focused(), Some(&2));

    s.drag_begin();
    s.drag_to(900.0);
    s.drag_end(3000.0, T0);
    settle(&mut s);
    assert_eq!(on_screen(&s), [(1, 0.0)]);
}

/// Let go of a drag at this speed. Returns the furthest and the last position.
fn flung(s: &mut Strip<u32>, dx: f64, velocity: f64) -> (f64, f64) {
    s.tick(T0);
    s.drag_begin();
    s.drag_to(dx);
    s.fling(velocity, T0);
    let mut furthest = s.position();
    for frame in 1..240 {
        s.tick(T0 + Duration::from_millis(16) * frame);
        furthest = furthest.max(s.position());
    }
    assert!(!s.is_settling(), "animation never finished");
    (furthest, s.position())
}

#[test]
fn a_fling_coasts_past_windows_and_snaps_with_a_small_bounce() {
    for (dx, velocity, page) in [
        (-600.0, 0.0, 1.0),
        (-400.0, 0.0, 0.0),
        (-100.0, -500.0, 1.0),
        (-300.0, -4000.0, 3.0),
        (-300.0, -20_000.0, 9.0),
    ] {
        let mut s = strip(9);
        s.focus_page(0, T0);
        settle(&mut s);
        let (furthest, last) = flung(&mut s, dx, velocity);
        assert_eq!((last, s.focused_page() as f64), (page, page), "{velocity}");
        let bounce = furthest - page;
        assert!(page == 0.0 || (0.001..0.05).contains(&bounce), "{bounce}");
    }
}

#[test]
fn a_bar_moves_the_strip_softly() {
    let mut s = strip(4);
    let from = s.position();
    s.tick(T0);
    s.slide_to(1.0, T0);
    s.tick(T0 + Duration::from_millis(16));
    assert!(s.position() < from && s.position() > from - 0.5);
    for frame in 2..100 {
        s.tick(T0 + Duration::from_millis(16) * frame);
    }
    assert_eq!((s.position(), s.focused_page()), (1.0, 3));
    // The finger is still there, but nothing moves.
    assert!(s.is_dragging() && !s.is_moving());
    s.slide_to(9.0, T0);
    s.fling(0.0, T0);
    settle(&mut s);
    assert_eq!(s.focused_page(), 1);
    s.spring_to_page(3, T0);
    settle(&mut s);
    assert_eq!((s.position(), s.focused()), (3.0, Some(&3)));
}

#[test]
fn slow_short_swipe_is_enough() {
    let mut s = strip(2);
    s.drag_begin();
    s.drag_to(130.0);
    s.drag_end(0.0, T0);
    assert_eq!(s.focused(), Some(&0));
}

#[test]
fn quick_flick_moves_even_when_short() {
    let mut s = strip(2);
    s.drag_begin();
    s.drag_to(60.0);
    s.drag_end(1500.0, T0);
    assert_eq!(s.focused(), Some(&0));
}

#[test]
fn flicking_back_cancels_a_drag() {
    let mut s = strip(2);
    s.drag_begin();
    s.drag_to(350.0);
    s.drag_end(-1500.0, T0);
    assert_eq!(s.focused(), Some(&1));
}

#[test]
fn ends_resist_and_spring_back() {
    let mut s = strip(2);
    s.move_focus(1, T0);
    settle(&mut s);
    s.drag_begin();
    s.drag_to(-500.0);
    assert_eq!(s.offset(2), -150.0);
    s.drag_end(-4000.0, T0);
    settle(&mut s);
    assert_eq!(s.offset(2), 0.0);

    s.move_focus(-2, T0);
    settle(&mut s);
    s.drag_begin();
    s.drag_to(500.0);
    assert_eq!(s.offset(0), 150.0);
    s.drag_end(4000.0, T0);
    settle(&mut s);
    assert_eq!(on_screen(&s), [(0, 0.0)]);
}

#[test]
fn there_is_an_empty_screen_after_the_last_window() {
    let mut s = strip(2);
    let swipe = |s: &mut Strip<u32>, dx: f64| {
        s.drag_begin();
        s.drag_to(dx);
        s.drag_end(0.0, T0);
        settle(s);
    };
    swipe(&mut s, -500.0);
    assert_eq!((on_screen(&s), s.focused()), (vec![], None));
    assert_eq!((s.page_count(), s.focused_page()), (3, 2));
    assert!(!s.toggle_split(T0));
    // Only one, and it is gone after leaving it.
    swipe(&mut s, -500.0);
    assert_eq!(s.focused_page(), 2);
    swipe(&mut s, 500.0);
    assert_eq!((on_screen(&s), s.page_count()), (vec![(1, 0.0)], 2));

    // It stays while others close, and a new window goes there without sliding.
    s.move_focus(1, T0);
    settle(&mut s);
    s.remove(&0, T0);
    assert_eq!(on_screen(&s), []);
    s.insert(7, T0);
    assert_eq!(on_screen(&s), [(7, 0.0)]);
    assert_eq!(s.items().collect::<Vec<_>>(), [&1, &7]);

    s.move_focus(1, T0);
    settle(&mut s);
    s.remove(&1, T0);
    s.remove(&7, T0);
    assert_eq!((s.page_count(), s.focused_page()), (1, 0));
    s.insert(8, T0);
    settle(&mut s);
    assert_eq!(on_screen(&s), [(8, 0.0)]);
}

#[test]
fn closing_focused_window_returns_to_the_left() {
    let mut s = strip(3);
    s.remove(&2, T0);
    settle(&mut s);
    assert_eq!(on_screen(&s), [(1, 0.0)]);
    s.remove(&1, T0);
    s.remove(&0, T0);
    assert_eq!(s.focused(), None);
    s.insert(7, T0);
    settle(&mut s);
    assert_eq!(on_screen(&s), [(7, 0.0)]);
}

#[test]
fn closing_the_first_window_shows_the_next() {
    let mut s = strip(2);
    s.move_focus(-1, T0);
    settle(&mut s);
    s.remove(&0, T0);
    settle(&mut s);
    assert_eq!(on_screen(&s), [(1, 0.0)]);
}

#[test]
fn closing_a_window_off_screen_does_not_move_the_view() {
    let mut s = strip(3);
    s.remove(&0, T0);
    assert_eq!(on_screen(&s), [(2, 0.0)]);
    s.drag_begin();
    s.drag_to(100.0);
    s.remove(&1, T0);
    s.drag_to(100.0);
    assert!(s.is_dragging());
    assert_eq!(s.offset(0), 30.0);
}

#[test]
fn window_opening_mid_drag_waits_for_release() {
    let mut s = strip(2);
    s.drag_begin();
    s.drag_to(50.0);
    s.insert(5, T0);
    assert!(s.is_dragging());
    assert_eq!(s.offset(1), 50.0);
}

#[test]
fn empty_strip_survives_everything() {
    let mut s: Strip<u32> = Strip::new((1000, 500), 20);
    s.move_focus(1, T0);
    s.move_focus(-1, T0);
    s.drag_begin();
    s.drag_to(400.0);
    s.drag_end(5000.0, T0);
    settle(&mut s);
    assert!(!s.remove(&1, T0));
    assert_eq!(s.focused(), None);
}

#[test]
fn resize_keeps_the_focused_window_on_screen() {
    let mut s = strip(3);
    s.resize((600, 500), false);
    assert_eq!(on_screen(&s), [(2, 0.0)]);
}

fn widths(s: &Strip<u32>) -> Vec<(u32, f64, i32)> {
    s.visible().map(|p| (*p.item, p.x, p.width)).collect()
}

fn gaps(s: &Strip<u32>) -> Vec<f64> {
    s.gaps().map(|gap| gap.x).collect()
}

#[test]
fn splitting_pairs_with_the_right_neighbour_and_back() {
    let mut s = strip(3);
    s.move_focus(-2, T0);
    settle(&mut s);
    assert!(s.toggle_split(T0));
    assert_eq!(widths(&s), [(0, 0.0, 490), (1, 510.0, 490)]);
    assert_eq!(s.focused(), Some(&0));
    settle(&mut s);
    assert_eq!(s.separator(), Some(500.0));
    s.focus_touched(&1);
    // The window with focus stays put and grows.
    assert!(s.toggle_split(T0));
    assert_eq!(widths(&s), [(1, 0.0, 1000)]);
    assert_eq!(s.items().collect::<Vec<_>>(), [&0, &1, &2]);
}

#[test]
fn any_two_windows_can_be_put_together() {
    // From the empty screen after them.
    let mut s = strip(4);
    s.focus_page(4, T0);
    settle(&mut s);
    assert_eq!(s.pair(&2, &0, T0), Some(1));
    settle(&mut s);
    assert_eq!(on_screen(&s), [(2, 0.0), (0, 510.0)]);
    assert_eq!((s.pages().len(), s.focused_page()), (3, 1));
    // Out of a pair that one of them is in already, which the other then has for itself.
    assert_eq!(s.pair(&0, &3, T0), Some(2));
    settle(&mut s);
    let pages = |s: &Strip<u32>| -> Vec<Vec<u32>> {
        let page = |page: Vec<Placed<u32>>| page.iter().map(|placed| *placed.item).collect();
        s.pages().into_iter().map(page).collect()
    };
    assert_eq!(pages(&s), [vec![1], vec![2], vec![0, 3]]);
    // To the other side, or as they are.
    assert_eq!(s.pair(&3, &0, T0), Some(2));
    s.focus(&1, T0);
    assert_eq!(s.pair(&3, &0, T0), Some(2));
    settle(&mut s);
    assert_eq!(on_screen(&s), [(3, 0.0), (0, 510.0)]);
    assert_eq!(pages(&s), [vec![1], vec![2], vec![3, 0]]);
    assert_eq!((s.pair(&3, &3, T0), s.pair(&3, &9, T0)), (None, None));
}

#[test]
fn splitting_the_last_window_uses_the_left_neighbour() {
    let mut s = strip(3);
    assert!(s.toggle_split(T0));
    assert_eq!(widths(&s), [(1, 0.0, 490), (2, 510.0, 490)]);
    assert_eq!(s.focused(), Some(&2));
    // The next one takes a single window out of a pair.
    s.move_focus(-2, T0);
    settle(&mut s);
    assert!(s.toggle_split(T0));
    assert_eq!(widths(&s), [(0, 0.0, 490), (1, 510.0, 490)]);
    assert_eq!(s.pages.len(), 2);
    assert!(!strip(1).toggle_split(T0));
    assert!(!strip(0).toggle_split(T0));
}

#[test]
fn separator_moves_within_limits() {
    let mut s = strip(2);
    assert_eq!(s.separator(), None);
    s.move_separator(300.0);
    s.toggle_split(T0);
    s.move_separator(304.0);
    assert_eq!(widths(&s), [(0, 0.0, 294), (1, 314.0, 686)]);
    s.move_separator(-50.0);
    assert_eq!(widths(&s), [(0, 0.0, 196), (1, 216.0, 784)]);
    s.drag_begin();
    assert_eq!(s.separator(), None);
}

#[test]
fn gaps_can_change_without_moving_the_windows() {
    let mut s = strip(4);
    assert!(s.toggle_split(T0));
    s.move_focus(-2, T0);
    settle(&mut s);
    assert_eq!(s.gaps().count(), 0);
    s.set_gap(2);
    assert_eq!(widths(&s), [(1, 0.0, 1000)]);
    s.toggle_split(T0);
    settle(&mut s);
    assert_eq!(widths(&s), [(1, 0.0, 499), (2, 501.0, 499)]);
    assert_eq!(gaps(&s), [499.0]);
    // On the way to the next page, the one between the two comes into view.
    s.drag_begin();
    s.drag_to(-600.0);
    assert_eq!(gaps(&s), [400.0]);
}

fn closing(s: &Strip<u32>) -> Vec<(u32, f64)> {
    s.closing().map(|(p, _)| (*p.item, p.x)).collect()
}

#[test]
fn closed_window_leaves_together_with_the_one_that_comes_in() {
    // The window on the left comes in, so it goes to the right.
    let mut s = strip(2);
    s.remove(&1, T0);
    assert_eq!(closing(&s), [(1, 0.0)]);
    s.tick(T0 + Duration::from_millis(100));
    let (x, coming) = (closing(&s)[0].1, on_screen(&s));
    assert!(x > 100.0);
    assert_eq!(coming, [(0, x - 1020.0)]);
    settle(&mut s);
    assert_eq!(closing(&s), []);

    // There is none on the left, so the next one comes in from the right.
    let mut s = strip(2);
    s.move_focus(-1, T0);
    settle(&mut s);
    s.remove(&0, T0);
    assert_eq!(closing(&s), [(0, 0.0)]);
    s.tick(T0 + Duration::from_millis(100));
    let x = closing(&s)[0].1;
    assert!(x < -100.0);
    assert_eq!(on_screen(&s), [(1, x + 1020.0)]);
    settle(&mut s);
    assert_eq!(closing(&s), []);
    assert_eq!(on_screen(&s), [(1, 0.0)]);

    // The last one slides away on its own, and a new window ends that.
    s.remove(&1, T0);
    assert_eq!(closing(&s), [(1, 0.0)]);
    s.insert(5, T0);
    assert_eq!(closing(&s), []);
    settle(&mut s);
    assert_eq!(on_screen(&s), [(5, 0.0)]);
}

fn drawn(s: &Strip<u32>) -> Vec<(u32, f64, i32)> {
    s.drawn().map(|p| (*p.item, p.x, p.width)).collect()
}

/// Tick to this long after `T0`.
fn at(s: &mut Strip<u32>, millis: u64) -> Vec<(u32, f64, i32)> {
    s.tick(T0 + Duration::from_millis(millis));
    drawn(s)
}

#[test]
fn closed_half_stays_until_the_other_has_grown_over_it() {
    for closed in [0, 1] {
        let mut s = strip(2);
        s.toggle_split(T0);
        settle(&mut s);
        s.remove(&closed, T0);
        let x = |item| if item == 0 { 0.0 } else { 510.0 };
        let other = 1 - closed;
        assert_eq!(widths(&s), [(other, 0.0, 1000)]);
        // It keeps its size until the app has drawn itself larger.
        assert_eq!(at(&mut s, 100), [(other, x(other), 490)]);
        assert_eq!(closing(&s), [(closed, x(closed))]);
        assert_eq!(s.waiting_for().collect::<Vec<_>>(), [&other]);
        s.stop_waiting(T0 + Duration::from_millis(100));
        assert_eq!(at(&mut s, 200), [(other, x(other) / 2.0, 745)]);
        assert!(s.is_moving() && s.is_growing());
        assert_eq!(at(&mut s, 300), [(other, 0.0, 1000)]);
        assert_eq!(closing(&s), []);
        assert!(!s.is_moving());
    }
}

#[test]
fn a_slow_app_is_not_waited_for_forever() {
    let mut s = strip(2);
    s.toggle_split(T0);
    settle(&mut s);
    s.remove(&0, T0);
    at(&mut s, 400);
    assert_eq!(s.waiting_for().count(), 0);
    assert_eq!(at(&mut s, 600), [(1, 0.0, 1000)]);
}

#[test]
fn windows_move_together_when_they_start_and_stop_sharing() {
    // The neighbour comes in from the right.
    let mut s = strip(2);
    s.move_focus(-1, T0);
    settle(&mut s);
    s.toggle_split(T0);
    assert_eq!(at(&mut s, 0), [(0, 0.0, 1000)]);
    assert_eq!(s.old_look(&0), Some(1.0));
    assert_eq!(s.old_look(&1), None);
    assert_eq!(at(&mut s, 150), [(0, 0.0, 618), (1, 637.5, 490)]);
    assert!((s.old_look(&0).unwrap() - 0.5).abs() < 1e-6);
    assert_eq!(gaps(&s), [617.5]);
    assert_eq!(s.separator(), None);
    assert_eq!(at(&mut s, 200), [(0, 0.0, 490), (1, 510.0, 490)]);
    assert_eq!(s.old_look(&0), None);

    // The one without focus goes back out.
    s.toggle_split(T0);
    assert_eq!(at(&mut s, 0), [(0, 0.0, 490), (1, 510.0, 490)]);
    s.stop_waiting(T0);
    assert_eq!(at(&mut s, 100), [(0, 0.0, 745), (1, 765.0, 490)]);
    assert_eq!(at(&mut s, 200), [(0, 0.0, 1000)]);

    // The same with the neighbour on the left, and with a swipe in between.
    s.move_focus(1, T0);
    settle(&mut s);
    s.toggle_split(T0);
    assert_eq!(at(&mut s, 100), [(0, -255.0, 490), (1, 255.0, 745)]);
    s.drag_begin();
    s.drag_to(100.0);
    assert_eq!(drawn(&s), [(0, -225.0, 490), (1, 285.0, 745)]);
    s.drag_cancel(T0);
    settle(&mut s);
    s.toggle_split(T0);
    s.stop_waiting(T0);
    assert_eq!(at(&mut s, 100), [(0, -255.0, 490), (1, 255.0, 745)]);
    assert_eq!(at(&mut s, 200), [(1, 0.0, 1000)]);
}

/// Tick to this long after `T0`. Returns the top edges and heights.
fn stack_at(s: &mut Strip<u32>, millis: u64) -> Vec<(u32, f64, i32)> {
    s.tick(T0 + Duration::from_millis(millis));
    assert!(s.drawn().all(|p| (p.x, p.width) == (0.0, 1000)));
    s.drawn().map(|p| (*p.item, p.y, p.height)).collect()
}

#[test]
fn two_windows_can_be_stacked() {
    let mut s = strip(3);
    s.toggle_split(T0);
    settle(&mut s);
    s.move_separator(304.0);
    s.resize((1000, 1520), true);
    // They keep their shares of the screen.
    assert_eq!(stack_at(&mut s, 0), [(1, 0.0, 450), (2, 470.0, 1050)]);
    assert!(s.is_above_another(&1) && !s.is_above_another(&2) && !s.is_above_another(&0));
    s.move_separator(760.0);
    assert_eq!(s.separator(), Some(760.0));
    assert_eq!(stack_at(&mut s, 0), [(1, 0.0, 750), (2, 770.0, 750)]);
    assert_eq!(s.separators().collect::<Vec<_>>(), [(500.0, 760.0)]);
    let line = |x, y, w, h| Area { x, y, w, h };
    let gaps = |s: &Strip<u32>| s.gaps().collect::<Vec<_>>();
    assert_eq!(gaps(&s), [line(0.0, 750.0, 1000.0, 20.0)]);

    // They still slide to the side together.
    s.drag_begin();
    s.drag_to(400.0);
    let lines = [
        line(380.0, 0.0, 20.0, 1520.0),
        line(400.0, 750.0, 1000.0, 20.0),
    ];
    assert_eq!(gaps(&s), lines);
    s.drag_cancel(T0);
    settle(&mut s);

    // The on-screen keyboard takes some of the height.
    s.resize((1000, 1020), true);
    assert_eq!(stack_at(&mut s, 0), [(1, 0.0, 500), (2, 520.0, 500)]);
    s.resize((1000, 500), false);
    assert_eq!(widths(&s), [(1, 0.0, 490), (2, 510.0, 490)]);
}

#[test]
fn stacked_windows_come_and_go_up_and_down() {
    // The neighbour on the right comes from below, and goes there again.
    let mut s = strip(2);
    s.resize((1000, 1020), true);
    s.move_focus(-1, T0);
    settle(&mut s);
    s.toggle_split(T0);
    assert_eq!(stack_at(&mut s, 0), [(0, 0.0, 1020)]);
    assert_eq!(s.old_look(&0), Some(1.0));
    assert_eq!(stack_at(&mut s, 100), [(0, 0.0, 760), (1, 780.0, 500)]);
    assert_eq!(s.gaps().map(|gap| gap.y).collect::<Vec<_>>(), [760.0]);
    assert_eq!(stack_at(&mut s, 200), [(0, 0.0, 500), (1, 520.0, 500)]);
    s.toggle_split(T0);
    assert_eq!(s.waiting_for().collect::<Vec<_>>(), [&0]);
    s.stop_waiting(T0);
    assert_eq!(stack_at(&mut s, 100), [(0, 0.0, 760), (1, 780.0, 500)]);
    assert_eq!(stack_at(&mut s, 200), [(0, 0.0, 1020)]);

    // The one on the left does the same above.
    s.move_focus(1, T0);
    settle(&mut s);
    s.toggle_split(T0);
    assert_eq!(stack_at(&mut s, 100), [(0, -260.0, 500), (1, 260.0, 760)]);
    settle(&mut s);

    // A closed one stays until the other has grown over it.
    s.remove(&0, T0);
    s.stop_waiting(T0);
    assert_eq!(stack_at(&mut s, 100), [(1, 260.0, 760)]);
    let closed = s.closing().map(|(p, _)| (*p.item, p.y, p.height));
    assert_eq!(closed.collect::<Vec<_>>(), [(0, 0.0, 500)]);
    assert_eq!(stack_at(&mut s, 200), [(1, 0.0, 1020)]);
    assert!(!s.is_moving());
}

#[test]
fn a_new_height_does_not_stop_a_movement_to_the_side() {
    let mut s = strip(2);
    s.toggle_split(T0);
    at(&mut s, 100);
    s.resize((1000, 300), false);
    assert!(s.is_moving());
    assert!(s.drawn().all(|p| p.height == 300));
    assert_eq!(drawn(&s), [(0, -255.0, 490), (1, 255.0, 745)]);
}

#[test]
fn windows_open_and_close_in_their_own_time() {
    let mut s = strip(1);
    let timing = Timing {
        duration: Duration::from_millis(1000),
        curve: Curve::Linear,
    };
    s.set_timings(Timings {
        open: timing,
        close: timing,
        ..timings()
    });
    s.insert(1, T0);
    at(&mut s, 250);
    assert_eq!((s.opened(&0), s.opened(&1)), (1.0, 0.25));
    at(&mut s, 1000);
    assert_eq!(s.opened(&1), 1.0);
    assert!(!s.is_moving());
    s.remove(&1, T0);
    at(&mut s, 750);
    assert_eq!(s.closing().next().unwrap().1, 0.25);
    at(&mut s, 1000);
    assert!(!s.is_moving());
}

#[test]
fn everything_can_be_instant() {
    let mut s = strip(3);
    s.set_timings(Timings::default());
    s.move_focus(-1, T0);
    assert_eq!(at(&mut s, 0), [(1, 0.0, 1000)]);
    s.toggle_split(T0);
    assert_eq!(at(&mut s, 0), [(1, 0.0, 490), (2, 510.0, 490)]);
    s.remove(&2, T0);
    s.stop_waiting(T0);
    assert_eq!(at(&mut s, 0), [(1, 0.0, 1000)]);
    s.remove(&1, T0);
    assert_eq!(at(&mut s, 0), [(0, 0.0, 1000)]);
    assert!(!s.is_moving());
}

#[test]
fn other_curves_ignore_the_speed_of_the_fingers() {
    let mut s = strip(2);
    let mut timings = timings();
    timings.slide.curve = Curve::Linear;
    s.set_timings(timings);
    s.drag_begin();
    s.drag_to(200.0);
    s.drag_end(3000.0, T0);
    at(&mut s, 200);
    assert_eq!(on_screen(&s), [(0, -410.0), (1, 610.0)]);
    at(&mut s, 400);
    assert_eq!(on_screen(&s), [(0, 0.0)]);
}

#[test]
fn swipes_move_whole_pages_and_arrows_visit_each_window() {
    let mut s = strip(3);
    s.toggle_split(T0);
    s.drag_begin();
    s.drag_to(500.0);
    s.drag_end(0.0, T0);
    settle(&mut s);
    assert_eq!(s.focused(), Some(&0));
    s.move_focus(1, T0);
    assert_eq!(s.focused(), Some(&1));
    s.move_focus(1, T0);
    assert_eq!(s.focused(), Some(&2));
    // Then the empty screen, and no further.
    s.move_focus(1, T0);
    s.move_focus(1, T0);
    assert_eq!(s.focused(), None);
    s.move_focus(-1, T0);
    assert_eq!(s.focused(), Some(&2));
}

#[test]
fn closing_one_of_two_gives_the_other_the_screen() {
    let mut s = strip(2);
    s.toggle_split(T0);
    s.remove(&1, T0);
    assert_eq!(widths(&s), [(0, 0.0, 1000)]);
    assert_eq!(s.focused(), Some(&0));
}

#[test]
fn touching_a_window_that_slides_out_does_not_go_back_to_it() {
    let mut s = strip(2);
    s.focus_touched(&0);
    assert_eq!(s.focused(), Some(&1));
    s.focus(&0, T0);
    assert_eq!(s.focused(), Some(&0));
}
