use super::*;
use crate::{input::Holder, monitors::Side};

/// The speed at the end is measured over this time.
const TRAIL: Duration = tap_gesture::VELOCITY_WINDOW;
const T0: Duration = Duration::from_secs(100);
const LATER: Duration = Duration::from_secs(101);
const MOVE_TIME: Duration = Duration::from_millis(200);
const MOUSE: Holder = Holder::Mouse;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rectangle::new((x, y).into(), (w, h).into())
}

fn area() -> Rect {
    rect(0.0, 40.0, 1000.0, 600.0)
}

/// As the only screen.
fn alone(pages: &[Vec<(u32, Rect)>]) -> [Group<u32>; 1] {
    [Group {
        monitor: 0,
        pages: pages.to_vec(),
        size: area().size,
        area: area(),
        header: 0.0,
        footer: 0.0,
        current: 0,
    }]
}

/// Three screenfuls, where the second one has two windows.
fn pages() -> Vec<Vec<(u32, Rect)>> {
    let whole = rect(0.0, 0.0, 1000.0, 600.0);
    let half = |x| rect(x, 0.0, 499.0, 600.0);
    vec![
        vec![(0, whole)],
        vec![(1, half(0.0)), (2, half(501.0))],
        vec![(3, whole)],
    ]
}

fn strip() -> impl Iterator<Item = (u32, Rect)> {
    (0..4).map(|n| (n, rect(f64::from(n) * 1000.0, 40.0, 1000.0, 600.0)))
}

fn open() -> Overview<u32> {
    let mut overview = Overview::new();
    overview.timing.duration = MOVE_TIME;
    overview.open(strip(), T0);
    overview.arrange(&alone(&pages()), T0);
    overview
}

fn place(overview: &Overview<u32>, item: u32, now: Duration) -> Rect {
    let placed = overview.placed(now);
    placed.iter().find(|s| *s.item == item).unwrap().place
}

fn centre(place: Rect) -> Point<f64, Logical> {
    place.loc + place.size.downscale(2.0).to_point()
}

#[test]
fn grid_fits_the_screen_without_overlap() {
    for count in 1..30 {
        let places = grid(count, area(), area().size, 0.0);
        assert_eq!(places.len(), count);
        for (index, place) in places.iter().enumerate() {
            assert!(area().contains_rect(*place), "{count}: {place:?}");
            assert!((place.size.w / place.size.h - 1000.0 / 600.0).abs() < 1e-6);
            for other in &places[..index] {
                assert!(!place.overlaps(*other), "{count}");
            }
        }
    }
    // A last row that is not full is centred.
    let places = grid(3, area(), area().size, 0.0);
    assert_eq!(centre(places[2]).x, 500.0);
    // There is room for names below each row.
    for count in 1..30 {
        let places = grid(count, area(), area().size, 60.0);
        for (index, place) in places.iter().enumerate() {
            let mut whole = *place;
            whole.size.h += 60.0;
            assert!(area().contains_rect(whole), "{count}: {place:?}");
            assert!(places[..index].iter().all(|p| !p.overlaps(whole)));
        }
    }
}

#[test]
fn windows_move_from_the_strip_to_the_row_and_back() {
    let mut overview = open();
    assert_eq!(place(&overview, 0, T0), rect(0.0, 40.0, 1000.0, 600.0));
    assert!(overview.is_moving());
    overview.arrange(&alone(&pages()), LATER);
    assert!(!overview.is_moving());
    let (left, right) = (place(&overview, 1, LATER), place(&overview, 2, LATER));
    assert_eq!(left.loc.y, right.loc.y);
    assert!(left.loc.x + left.size.w < right.loc.x);

    overview.leave(strip(), LATER);
    assert!(!overview.is_open() && overview.is_showing());
    assert_eq!(place(&overview, 1, LATER), left);
    overview.arrange(&alone(&pages()), LATER + MOVE_TIME);
    assert!(!overview.is_showing());
}

#[test]
fn a_pinch_moves_the_windows_by_hand() {
    let halfway = |a: Rect, b: Rect| (a.loc + b.loc).downscale(2.0);
    let slot = rect(0.0, 40.0, 1000.0, 600.0);
    let mut overview = open();
    let home = place(&overview, 0, LATER);
    overview.begin_pinch(Pinch::In);
    // Time does not matter.
    assert_eq!(place(&overview, 0, LATER), slot);
    overview.pinch_to(0.5);
    overview.arrange(&alone(&pages()), LATER);
    assert_eq!(place(&overview, 0, LATER).loc, halfway(slot, home));
    assert_eq!(overview.shade(LATER), 0.5);
    assert!(!overview.is_moving());

    // It goes on from there.
    assert_eq!(overview.end_pinch(LATER), Some(Pinch::In));
    assert_eq!(place(&overview, 0, LATER).loc, halfway(slot, home));
    assert_eq!(overview.shade(LATER), 0.5);
    let end = LATER + MOVE_TIME;
    overview.arrange(&alone(&pages()), end);
    assert_eq!(place(&overview, 0, end), home);
    assert_eq!(overview.shade(end), 1.0);

    // Back out, but not far enough.
    overview.leave(strip(), end);
    overview.begin_pinch(Pinch::Out);
    overview.pinch_to(0.25);
    let later = end + LATER;
    overview.arrange(&alone(&pages()), later);
    assert!(overview.is_showing());
    assert_eq!(overview.shade(later), 0.75);
    let before = place(&overview, 0, later);
    assert_eq!(overview.end_pinch(later), Some(Pinch::Out));
    overview.open(strip(), later);
    overview.arrange(&alone(&pages()), later);
    assert_eq!(place(&overview, 0, later), before);
    assert_eq!(overview.shade(later), 0.75);
    assert_eq!(place(&overview, 0, later + MOVE_TIME), home);
    assert_eq!(overview.end_pinch(later), None);
}

#[test]
fn tap_picks_a_window_or_nothing() {
    for item in 0..4 {
        let mut overview = open();
        overview.press(MOUSE, centre(place(&overview, item, LATER)), LATER);
        let picked = overview.release(MOUSE, LATER);
        assert_eq!(picked, Some(Outcome::Leave(item)));
    }
    let mut overview = open();
    let beside = Point::from((1.0, 41.0));
    overview.press(MOUSE, beside, LATER);
    let picked = overview.release(MOUSE, LATER);
    assert_eq!(picked, Some(Outcome::Beside(beside)));
    assert_eq!(overview.release(MOUSE, LATER), None);
}

#[test]
fn swiping_a_window_up_closes_it_and_the_rest_close_ranks() {
    let mut overview = open();
    let before = place(&overview, 3, LATER);
    let at = centre(before);
    overview.press(MOUSE, at, LATER);
    assert!(overview.drag(MOUSE, at - Point::from((0.0, 100.0)), LATER));
    assert_eq!(place(&overview, 3, LATER).loc.y, before.loc.y - 100.0);
    assert_eq!(overview.release(MOUSE, LATER), Some(Outcome::Close(3)));
    // It goes on from there, out of sight.
    assert_eq!(place(&overview, 3, LATER).loc.y, before.loc.y - 100.0);
    let gone = LATER + MOVE_TIME;
    overview.arrange(&alone(&pages()), gone);
    assert!(place(&overview, 3, gone).loc.y < -before.size.h);

    // The app did not close.
    let back = LATER + CLOSE_TIME;
    overview.arrange(&alone(&pages()), back);
    assert_eq!(place(&overview, 3, back + MOVE_TIME), before);

    let mut pages = pages();
    let first = place(&overview, 0, back);
    pages.remove(0);
    overview.arrange(&alone(&pages), back);
    assert_ne!(place(&overview, 1, back + MOVE_TIME), first);
    assert_eq!(place(&overview, 1, back + MOVE_TIME).loc, first.loc);
    overview.arrange(&alone(&[]), back);
    assert!(!overview.is_showing());
}

#[test]
fn small_swipes_do_nothing() {
    let mut overview = open();
    let before = place(&overview, 0, LATER);
    overview.press(MOUSE, centre(before), LATER);
    overview.drag(MOUSE, centre(before) - Point::from((0.0, 20.0)), LATER);
    assert_eq!(overview.release(MOUSE, LATER), Some(Outcome::Nothing));
    assert_eq!(place(&overview, 0, LATER + MOVE_TIME), before);
}

/// The pages in this order.
fn ordered(order: [usize; 3]) -> Vec<Vec<(u32, Rect)>> {
    order.map(|index| pages()[index].clone()).into()
}

/// Frames until nothing moves. Returns the time then, and how far the row went.
fn rest(overview: &mut Overview<u32>, groups: &[Group<u32>], from: Duration) -> (Duration, f64) {
    let (mut now, mut farthest) = (from, overview.view);
    loop {
        now += Duration::from_millis(16);
        overview.arrange(groups, now);
        farthest = farthest.max(overview.view);
        if !overview.is_moving() {
            return (now, farthest);
        }
        assert!(now < from + Duration::from_secs(5), "it never rests");
    }
}

/// Slide the row by so much in a tenth of a second.
fn slide(overview: &mut Overview<u32>, by: f64, now: Duration) -> Duration {
    let from = Point::from((500.0, 300.0));
    overview.press(MOUSE, from, now);
    let mut then = now;
    for step in 1..=10 {
        then = now + Duration::from_millis(10 * step);
        let way = by * step as f64 / 10.0;
        overview.drag(MOUSE, from + Point::from((way, 0.0)), then);
    }
    then
}

#[test]
fn the_row_shows_the_current_screenful_and_parts_of_its_neighbours() {
    let mut overview = open();
    let (now, _) = rest(&mut overview, &alone(&pages()), T0);
    assert_eq!(centre(place(&overview, 0, now)).x, 500.0);
    let next = place(&overview, 1, now);
    assert!(next.loc.x < 1000.0 && next.loc.x + next.size.w > 1000.0);
    assert_eq!(overview.position(), None);

    // The focus went on, by a key for example.
    let mut groups = alone(&pages());
    groups[0].current = 2;
    let (now, _) = rest(&mut overview, &groups, now);
    assert_eq!(centre(place(&overview, 3, now)).x, 500.0);
    assert_eq!(overview.chosen(), None);
}

#[test]
fn a_finger_slides_the_row_and_it_snaps() {
    let mut overview = open();
    let (now, _) = rest(&mut overview, &alone(&pages()), T0);
    let before = place(&overview, 0, now);
    let then = slide(&mut overview, -60.0, now);
    assert_eq!(place(&overview, 0, then).loc.x, before.loc.x - 60.0);
    // A short flick is enough for the next one. It goes a little too far and back.
    assert_eq!(overview.release(MOUSE, then), Some(Outcome::Nothing));
    let (now, farthest) = rest(&mut overview, &alone(&pages()), then);
    assert_eq!(overview.view, 1.0);
    assert!((1.002..1.06).contains(&farthest), "{farthest}");
    assert_eq!(overview.chosen(), Some(&1));

    // After a pause at the end, it goes to the nearest.
    let then = slide(&mut overview, 60.0, now) + TRAIL * 2;
    overview.release(MOUSE, then);
    let (now, _) = rest(&mut overview, &alone(&pages()), then);
    assert_eq!(overview.view, 1.0);

    // The ends resist.
    let then = slide(&mut overview, -5000.0, now);
    assert!(overview.view > 2.0 && overview.view < 5.0);
    overview.release(MOUSE, then);
    let (now, _) = rest(&mut overview, &alone(&pages()), then);
    assert_eq!(overview.view, 2.0);

    // A press on a row that moves stops it, and picks nothing.
    overview.step(-2.0);
    overview.arrange(&alone(&pages()), now + Duration::from_millis(30));
    let at = overview.view;
    overview.press(
        MOUSE,
        (500.0, 300.0).into(),
        now + Duration::from_millis(30),
    );
    overview.arrange(&alone(&pages()), now + Duration::from_millis(60));
    assert_eq!(overview.view, at);
    let up = overview.release(MOUSE, now + Duration::from_millis(300));
    assert_eq!(up, Some(Outcome::Nothing));
}

#[test]
fn a_swipe_can_pass_many_screenfuls() {
    let mut overview = open();
    let (now, _) = rest(&mut overview, &alone(&pages()), T0);
    overview.swipe_begin();
    overview.swipe_to(-1.6);
    assert_eq!(overview.view, 1.6);
    overview.swipe_end(0.0);
    assert!(!overview.is_swiped());
    let (now, _) = rest(&mut overview, &alone(&pages()), now);
    assert_eq!(overview.view, 2.0);

    // A quick one goes on by itself.
    overview.swipe_begin();
    overview.swipe_to(0.4);
    overview.swipe_end(8.0);
    let (now, _) = rest(&mut overview, &alone(&pages()), now);
    assert_eq!(overview.view, 0.0);

    // The ends hold the fingers back for as long as they are there.
    overview.swipe_begin();
    overview.swipe_to(-4.0);
    let pulled = overview.view;
    assert!(pulled > 2.0 && pulled < 4.0);
    overview.arrange(&alone(&pages()), now + Duration::from_millis(16));
    assert_eq!(overview.view, pulled);
    overview.swipe_end(0.0);
    rest(&mut overview, &alone(&pages()), now);
    assert_eq!(overview.view, 2.0);

    // Leaving it ends the swipe.
    overview.swipe_begin();
    overview.leave(strip(), now);
    assert!(!overview.is_swiped());
}

#[test]
fn a_window_that_is_held_moves_with_its_screenful() {
    let mut overview = open();
    let mut groups = alone(&pages());
    groups[0].current = 1;
    let (now, _) = rest(&mut overview, &groups, T0);
    let (now, _) = rest(&mut overview, &groups, now);
    let (first, second) = (place(&overview, 1, now), place(&overview, 2, now));
    let at = centre(second);
    overview.press(MOUSE, at, now);
    overview.hold(MOUSE, now + HOLD_TIME / 2);
    assert_eq!(place(&overview, 2, now), second);
    let now = now + HOLD_TIME;
    overview.hold(MOUSE, now);
    overview.drag(MOUSE, at - Point::from((20.0, 30.0)), now);
    // Both windows of the screenful come along, over the others.
    let held: Vec<_> = overview.placed(now)[..2].iter().map(|s| *s.item).collect();
    assert_eq!(held, [1, 2]);
    let corner = place(&overview, 1, now).loc - first.loc;
    assert!((corner.x + 20.0).abs() < 1e-6 && (corner.y + 30.0).abs() < 1e-6);
    assert!(overview.is_moving());

    // The others make room before it is let go.
    let to = Point::from((100.0, 300.0));
    overview.drag(MOUSE, to, now);
    let (now, _) = rest(&mut overview, &groups, now);
    assert_eq!(centre(place(&overview, 0, now)).x, 500.0);
    assert_eq!(overview.release(MOUSE, now), Some(Outcome::Move(2, 0, 0)));
    let mut new = alone(&ordered([1, 0, 2]));
    overview.arrange(&new, now);
    let (now, _) = rest(&mut overview, &new, now);
    // The row stays where it is.
    assert_eq!(centre(place(&overview, 0, now)).x, 500.0);
    assert!(place(&overview, 2, now).loc.x < 500.0);

    // At the side, the row moves along.
    new[0].current = 0;
    overview.press(MOUSE, centre(place(&overview, 0, now)), now);
    let now = now + HOLD_TIME;
    overview.hold(MOUSE, now);
    overview.drag(MOUSE, (990.0, 300.0).into(), now);
    let (now, _) = rest(&mut overview, &new, now);
    assert_eq!(overview.view, 2.0);
    assert_eq!(overview.release(MOUSE, now), Some(Outcome::Move(0, 0, 2)));
}

#[test]
fn a_window_that_was_picked_up_goes_back_if_something_else_happens() {
    let mut overview = open();
    let groups = alone(&pages());
    let (now, _) = rest(&mut overview, &groups, T0);
    let home = place(&overview, 0, now);
    // Down picks it up at once.
    let pick_up = |overview: &mut Overview<u32>, now| {
        overview.press(MOUSE, centre(home), now);
        overview.drag(MOUSE, centre(home) + Point::from((0.0, 50.0)), now);
        overview.drag(MOUSE, (900.0, 300.0).into(), now);
        overview.arrange(&groups, now);
    };
    pick_up(&mut overview, now);
    overview.cancel(MOUSE, now);
    let (now, _) = rest(&mut overview, &groups, now);
    assert_eq!(place(&overview, 0, now), home);

    // The window closes while it is held.
    pick_up(&mut overview, now);
    overview.arrange(&alone(&pages()[1..]), now);
    assert_eq!(overview.release(MOUSE, now), None);
}

/// The same with another screen on the right, which has windows 10 and up.
fn beside(own: &[Vec<(u32, Rect)>], other: u32) -> [Group<u32>; 2] {
    let (left, zones) = divide(area(), &[Side::Right]);
    let size = Size::from((2000.0, 1000.0));
    let page = |n| vec![(10 + n, Rectangle::from_size(size))];
    [
        Group {
            area: left,
            ..alone(own)[0].clone()
        },
        Group {
            monitor: 1,
            pages: (0..other).map(page).collect(),
            size,
            area: zones[0],
            header: 20.0,
            footer: 0.0,
            current: 0,
        },
    ]
}

#[test]
fn other_screens_get_a_part_at_their_side() {
    for sides in [
        vec![Side::Right],
        vec![Side::Left, Side::Right],
        vec![Side::Above, Side::Above, Side::Below],
    ] {
        let (rest, zones) = divide(area(), &sides);
        assert_eq!(zones.len(), sides.len());
        for (index, zone) in zones.iter().enumerate() {
            assert!(area().contains_rect(*zone) && !zone.overlaps(rest));
            assert!(zones[..index].iter().all(|other| !other.overlaps(*zone)));
        }
    }
    let mut overview = open();
    let groups = beside(&pages(), 2);
    overview.arrange(&groups, LATER);
    let end = LATER + MOVE_TIME;
    overview.arrange(&groups, end);
    for (item, group) in [(0, 0), (10, 1), (11, 1)] {
        assert!(groups[group]
            .area
            .contains_rect(place(&overview, item, end)));
    }
    let shown = overview.placed(end);
    // What reaches over to the other part does not show there.
    let next = shown.iter().find(|s| *s.item == 1).unwrap();
    assert_eq!(next.clip, Some(groups[0].area));
    let other = shown.iter().find(|s| *s.item == 10).unwrap();
    assert!((other.zoom - other.place.size.w / 2000.0).abs() < 1e-9);

    // Those of the other screen fade when it closes, and do not hold that up.
    overview.leave(strip(), end);
    overview.arrange(&groups, end + MOVE_TIME / 2);
    let shown = overview.placed(end + MOVE_TIME / 2);
    assert!(shown.iter().find(|s| *s.item == 10).unwrap().alpha < 1.0);
    overview.arrange(&groups, end + MOVE_TIME);
    assert!(!overview.is_showing());
}

#[test]
fn windows_can_be_dragged_to_another_screen_and_back() {
    let mut overview = open();
    let groups = beside(&pages(), 0);
    overview.arrange(&groups, LATER);
    let now = LATER + MOVE_TIME;
    let zone = groups[1].area;
    let start = centre(place(&overview, 0, now));
    overview.press(MOUSE, start, now);
    overview.hold(MOUSE, now + HOLD_TIME);
    let now = now + HOLD_TIME;
    overview.drag(MOUSE, centre(zone), now);
    assert_eq!(overview.zones().collect::<Vec<_>>(), [(1, zone, true)]);
    // Back again, it goes where it was.
    overview.arrange(&groups, now);
    overview.drag(MOUSE, (1.0, 41.0).into(), now);
    assert_eq!(overview.zones().collect::<Vec<_>>(), [(1, zone, false)]);
    overview.drag(MOUSE, centre(zone), now);
    let moved = Some(Outcome::Move(0, 1, 0));
    assert_eq!(overview.release(MOUSE, now), moved);

    // The only window on this screen went over, so there is just the part at the side.
    let groups = beside(&[], 1);
    overview.arrange(&groups, now);
    let later = now + MOVE_TIME;
    overview.arrange(&groups, later);
    assert!(overview.is_open());
    let over = place(&overview, 10, later);
    overview.press(MOUSE, centre(over), later);
    overview.hold(MOUSE, later + HOLD_TIME);
    overview.drag(MOUSE, (300.0, 300.0).into(), later);
    let back = Some(Outcome::Move(10, 0, 0));
    assert_eq!(overview.release(MOUSE, later), back);
}
