use std::{rc::Rc, time::Duration};

use tapdraw::App;

use super::{Home, Item, Thing, HOLD};
use crate::{finder::Act, map::Rect};

fn apps(names: &[&str]) -> Rc<Vec<App>> {
    Rc::new(
        names
            .iter()
            .map(|name| App {
                id: name.to_lowercase(),
                name: (*name).into(),
                ..App::default()
            })
            .collect(),
    )
}

fn home(names: &[&str], pins: &[&str]) -> Home {
    let mut home = Home::new(
        apps(names),
        Rc::new(pins.iter().map(|s| (*s).into()).collect()),
    );
    home.set_room((1000.0, 600.0));
    home
}

fn middle(rect: Rect) -> (f64, f64) {
    (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
}

fn rect_of(home: &Home, wanted: Thing) -> Rect {
    let places = home.places();
    match wanted {
        Thing::Search => places.search,
        Thing::MenuAction => places.menu_button.unwrap(),
        _ => places
            .items
            .iter()
            .find_map(|(item, rect)| (*item == Item::Thing(wanted)).then_some(*rect))
            .unwrap(),
    }
}

#[test]
fn taps_launch_apps_and_open_search() {
    let mut home = home(&["Alpha", "Beta", "Gamma"], &["beta"]);
    let search = middle(rect_of(&home, Thing::Search));
    home.down(0, search, 0.0, Duration::ZERO);
    assert_eq!(home.up(0, 20.0), [Act::Redraw, Act::Search]);

    let pinned = middle(rect_of(&home, Thing::Pinned(0)));
    home.down(0, pinned, 0.0, Duration::ZERO);
    assert_eq!(home.up(0, 20.0), [Act::Redraw, Act::Start(1)]);

    let app = middle(rect_of(&home, Thing::App(2)));
    home.down(0, app, 0.0, Duration::ZERO);
    assert_eq!(home.up(0, 20.0), [Act::Redraw, Act::Start(2)]);
}

#[test]
fn hold_and_right_click_pin_and_unpin() {
    let mut home = home(&["Alpha", "Beta"], &["alpha"]);

    // Hold on unpinned app opens Pin popup.
    let pos = middle(rect_of(&home, Thing::App(1)));
    home.down(0, pos, 0.0, Duration::ZERO);
    assert_eq!(home.deadline(), Some(HOLD));
    assert!(!home.wait(HOLD / 2));
    assert!(home.wait(HOLD));
    assert_eq!(home.popup().unwrap().label(), "Pin");
    assert_eq!(home.up(0, 700.0), [Act::Redraw]);

    let button = middle(rect_of(&home, Thing::MenuAction));
    home.down(0, button, 0.0, Duration::ZERO);
    assert_eq!(
        home.up(0, 20.0),
        [Act::Redraw, Act::Pins(vec!["alpha".into(), "beta".into()])]
    );
    home.set_pins(&Rc::new(vec!["alpha".into(), "beta".into()]));

    // Right-click on pinned tile opens Unpin popup.
    let pinned = middle(rect_of(&home, Thing::Pinned(0)));
    assert_eq!(home.second_button(pinned), [Act::Redraw]);
    assert_eq!(home.popup().unwrap().label(), "Unpin");
    let button = middle(rect_of(&home, Thing::MenuAction));
    home.down(0, button, 0.0, Duration::ZERO);
    assert_eq!(
        home.up(0, 20.0),
        [Act::Redraw, Act::Pins(vec!["beta".into()])]
    );

    // Escape closes popup.
    assert_eq!(home.second_button(pinned), [Act::Redraw]);
    assert_eq!(home.key(crate::finder::Key::Escape), [Act::Redraw]);
    assert!(home.popup().is_none());
}

#[test]
fn scrolls_vertically_and_swipes_strip_horizontally() {
    let names: Vec<String> = (0..60).map(|i| format!("App {i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut home = home(&names, &[]);
    let places = home.places();
    assert!(places.max_scroll > 0.0);
    let pos = middle(
        places
            .items
            .iter()
            .find_map(|(i, r)| match i {
                Item::Thing(Thing::App(0)) => Some(*r),
                _ => None,
            })
            .unwrap(),
    );

    home.down(0, pos, 0.0, Duration::ZERO);
    home.motion(0, (pos.0, pos.1 - 20.0), 10.0);
    home.motion(0, (pos.0, pos.1 - 120.0), 40.0);
    assert!(home.scroll.offset() > 50.0);
    home.up(0, 50.0);
    home.coast(Duration::from_millis(16));

    // Horizontal swipe moves the window strip.
    home.down(0, pos, 0.0, Duration::ZERO);
    let acts = home.motion(0, (pos.0 + 30.0, pos.1), 10.0);
    assert!(acts.contains(&Act::Grab));
    assert_eq!(
        home.motion(0, (pos.0 + 60.0, pos.1), 20.0),
        [Act::Drag(30.0)]
    );
    let acts = home.up(0, 30.0);
    assert!(acts.iter().any(|act| matches!(act, Act::Fling(_))));
}
