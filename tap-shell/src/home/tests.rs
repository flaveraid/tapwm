use super::*;

const START: Duration = Duration::from_secs(100);

/// Apps with these names, which are also their ids, in these categories.
fn home(apps: &[(&str, &str)], pins: Vec<Pin>) -> Home {
    let app = |(name, categories): &(&str, &str)| App {
        id: name.to_string(),
        name: name.to_string(),
        categories: categories.to_string(),
        ..App::default()
    };
    let apps = apps.iter().map(app).collect();
    let mut home = Home::new(Rc::new(apps), Rc::new(pins), false);
    home.set_room((1368.0, 856.0));
    home
}

fn some() -> Home {
    let apps = [
        ("Browser", "Network;"),
        ("Chess", "Game;"),
        ("Draw", "Graphics;"),
        ("Go", "Game;"),
        ("Mail", "Network;"),
        ("Paint", "Graphics;"),
    ];
    let pins = vec![app("Browser"), app("Draw"), app("Paint"), app("Mail")];
    home(&apps, pins)
}

fn app(id: &str) -> Pin {
    Pin::App(id.into())
}

fn pair(a: &str, b: &str) -> Pin {
    Pin::Pair([a.into(), b.into()])
}

fn place(home: &Home, thing: Thing) -> Rect {
    let places = home.places();
    let mut all = places.popup_things.iter().chain(&places.things);
    let found = all.find(|(own, _)| *own == thing);
    found.unwrap_or_else(|| panic!("no {thing:?}")).1
}

fn middle(place: Rect) -> (f64, f64) {
    (place.x + place.w / 2.0, place.y + place.h / 2.0)
}

fn tap_at(home: &mut Home, at: (f64, f64)) -> Vec<Act> {
    let mut acts = home.down(0, at, 0.0, START);
    acts.extend(home.up(0, 50.0));
    acts.retain(|act| *act != Act::Redraw);
    // As the program does.
    for act in &acts {
        if let Act::Pins(pins) = act {
            home.set_pins(&Rc::new(pins.clone()));
        }
    }
    acts
}

fn tap(home: &mut Home, thing: Thing) -> Vec<Act> {
    let at = middle(place(home, thing));
    tap_at(home, at)
}

/// Hold something and take it to a place, but do not let go.
fn carry(home: &mut Home, thing: Thing, to: (f64, f64)) {
    let at = middle(place(home, thing));
    home.down(0, at, 0.0, START);
    assert!(!home.wait(START + HOLD / 2));
    assert_eq!(home.deadline(), Some(START + HOLD));
    assert!(home.wait(START + HOLD));
    home.motion(0, (at.0 + 20.0, at.1), 500.0);
    home.motion(0, to, 600.0);
}

fn let_go(home: &mut Home) {
    for act in home.up(0, 700.0) {
        if let Act::Pins(pins) = act {
            home.set_pins(&Rc::new(pins));
        }
    }
}

fn hold(home: &mut Home, thing: Thing) -> Vec<Choice> {
    let at = middle(place(home, thing));
    home.down(0, at, 0.0, START);
    assert!(home.wait(START + HOLD));
    let_go(home);
    match home.popup() {
        Some(Popup::Menu(choices)) => choices.clone(),
        other => panic!("{other:?}"),
    }
}

/// A part of the way to the right and down on something.
fn on(home: &Home, thing: Thing, across: f64, down: f64) -> (f64, f64) {
    let place = place(home, thing);
    (place.x + place.w * across, place.y + place.h * down)
}

#[test]
fn a_tap_opens_apps_and_pairs() {
    let mut home = some();
    home.set_pins(&Rc::new(vec![app("Mail"), pair("Go", "Draw"), app("Gone")]));
    home.set_recents(vec![(5, "Now".into())]);
    assert_eq!(tap(&mut home, Thing::App(1)), [Act::Start(1)]);
    assert_eq!(tap(&mut home, Thing::Recent(0)), [Act::Start(5)]);
    assert_eq!(tap(&mut home, Thing::Pin(0)), [Act::Start(4)]);
    assert_eq!(tap(&mut home, Thing::Pin(1)), [Act::Pair([3, 2])]);
    let search = middle(home.places().search);
    assert_eq!(tap_at(&mut home, search), [Act::Search]);
    // What is not installed does not show, but is not forgotten either.
    let shows = |home: &Home, thing| home.places().things.iter().any(|(own, _)| *own == thing);
    assert!(!shows(&home, Thing::Pin(2)));
    // A pair is as wide as two.
    let (one, two) = (place(&home, Thing::Pin(0)), place(&home, Thing::Pin(1)));
    assert!(two.w > 2.0 * one.w && two.x > one.right());
}

#[test]
fn dragging_pins_groups_and_pairs() {
    let mut home = some();
    // From the list to between the first two.
    let to = on(&home, Thing::Pin(1), 0.1, 0.5);
    carry(&mut home, Thing::App(1), to);
    assert_eq!(home.hint().unwrap(), "Pin Chess");
    let_go(&mut home);
    assert_eq!(home.pins[..3], [app("Browser"), app("Chess"), app("Draw")]);
    // The upper half of another app, and the lower half.
    let to = on(&home, Thing::Pin(3), 0.5, 0.3);
    carry(&mut home, Thing::Pin(2), to);
    assert_eq!(home.hint().unwrap(), "Group Paint and Draw");
    let_go(&mut home);
    let group = |name: &str, apps: &[&str]| Pin::Group {
        name: name.into(),
        apps: apps.iter().map(ToString::to_string).collect(),
    };
    assert_eq!(home.pins[2], group("Graphics", &["Paint", "Draw"]));
    let to = on(&home, Thing::Pin(0), 0.5, 0.8);
    carry(&mut home, Thing::Pin(3), to);
    assert_eq!(home.hint().unwrap(), "Pair Browser and Mail");
    let_go(&mut home);
    assert_eq!(
        home.pins[..3],
        [app("Browser"), pair("Browser", "Mail"), app("Chess")]
    );
    // One more in the group, and nothing goes onto a pair.
    let to = on(&home, Thing::Pin(3), 0.5, 0.5);
    carry(&mut home, Thing::Pin(4), to);
    assert_eq!(home.hint().unwrap(), "Add Mail to Graphics");
    let to = on(&home, Thing::Pin(1), 0.4, 0.8);
    home.motion(0, to, 650.0);
    assert_eq!(home.hint().unwrap(), "Move Mail");
    // Back where it was, nothing happens.
    let to = on(&home, Thing::Pin(4), 0.5, 0.5);
    home.motion(0, to, 690.0);
    let before = home.pins.clone();
    let_go(&mut home);
    assert_eq!(home.pins, before);
    // Away from the others.
    let recents = middle(home.places().recents);
    carry(&mut home, Thing::Pin(0), recents);
    assert_eq!(home.hint().unwrap(), "Unpin Browser");
    let_go(&mut home);
    assert_eq!(home.pins.len(), before.len() - 1);
    // An app from the list that is dropped nowhere stays where it is.
    carry(&mut home, Thing::App(0), recents);
    assert_eq!(home.hint(), None);
    let_go(&mut home);
    assert_eq!(home.pins.len(), before.len() - 1);
}

#[test]
fn holding_opens_a_menu() {
    let mut home = some();
    assert_eq!(hold(&mut home, Thing::App(1)), [Choice::Pin]);
    // Beside it, a tap only closes it.
    assert_eq!(tap_at(&mut home, (5.0, 5.0)), []);
    assert_eq!(home.popup(), None);
    hold(&mut home, Thing::App(1));
    tap(&mut home, Thing::Choice(0));
    assert_eq!(home.pins[4], app("Chess"));
    assert_eq!(hold(&mut home, Thing::App(1)), [Choice::Unpin]);
    tap(&mut home, Thing::Choice(0));
    assert_eq!(home.pins.len(), 4);

    home.set_pins(&Rc::new(vec![pair("Go", "Draw"), app("Go")]));
    let choices = [Choice::SwapSides, Choice::Separate, Choice::Unpin];
    let at = middle(place(&home, Thing::Pin(0)));
    home.second_button(at);
    assert_eq!(home.popup(), Some(&Popup::Menu(choices.to_vec())));
    tap(&mut home, Thing::Choice(0));
    assert_eq!(*home.pins, [pair("Draw", "Go"), app("Go")]);
    hold(&mut home, Thing::Pin(0));
    tap(&mut home, Thing::Choice(1));
    assert_eq!(*home.pins, [app("Draw"), app("Go")]);
}

#[test]
fn groups_open_and_get_names() {
    let mut home = some();
    let group = Pin::Group {
        name: "Fun".into(),
        apps: vec!["Go".into(), "Chess".into(), "Draw".into()],
    };
    home.set_pins(&Rc::new(vec![group, Pin::Category(Category::Games)]));
    assert_eq!(tap(&mut home, Thing::Pin(0)), []);
    assert_eq!(tap(&mut home, Thing::Member(1)), [Act::Start(1)]);
    assert_eq!(home.popup(), None);

    tap(&mut home, Thing::Pin(0));
    assert_eq!(tap(&mut home, Thing::GroupName), [Act::Type]);
    assert!(home.is_naming());
    home.key(Key::Text(" stuff".into()));
    assert_eq!(home.key(Key::Enter)[0], Act::StopTyping);
    tap(&mut home, Thing::Pin(0));
    tap(&mut home, Thing::GroupName);
    home.key(Key::BackWord);
    home.key(Key::Text("Games".into()));
    let acts = tap_at(&mut home, (5.0, 5.0));
    assert!(matches!(&acts[..], [Act::StopTyping, Act::Pins(_)]));
    assert_eq!(home.name_of(&home.pins[0]), "Games");

    // Out of the group, one way or the other.
    tap(&mut home, Thing::Pin(0));
    assert_eq!(hold(&mut home, Thing::Member(2)), [Choice::Remove]);
    tap(&mut home, Thing::Choice(0));
    assert_eq!(home.members(0), [3, 1]);
    tap(&mut home, Thing::Pin(0));
    let end = on(&home, Thing::Pin(1), 0.9, 0.5);
    carry(&mut home, Thing::Member(0), end);
    let_go(&mut home);
    assert_eq!(
        *home.pins,
        [app("Chess"), Pin::Category(Category::Games), app("Go")]
    );

    // A category has all of its apps by itself, and its name stays.
    tap(&mut home, Thing::Pin(1));
    assert_eq!(home.members(1), [1, 3]);
    assert_eq!(tap(&mut home, Thing::GroupName), []);
    assert!(!home.is_naming());
    home.key(Key::Escape);
    assert_eq!(home.popup(), None);
}

#[test]
fn both_lists_scroll_on_their_own() {
    let names: Vec<String> = (10..99).map(|number| format!("App {number}")).collect();
    let kinds = ["Game;", "Network;", "Office;"];
    let apps = names.iter().enumerate();
    let apps: Vec<_> = apps
        .map(|(i, name)| (name.as_str(), kinds[i % 3]))
        .collect();
    let mut home = home(&apps, vec![app("App 10")]);
    home.set_recents((0..30).map(|app| (app, String::new())).collect());
    let slide = |home: &mut Home, from: (f64, f64), by: (f64, f64)| {
        home.down(0, from, 0.0, START);
        let mut acts = Vec::new();
        for step in 1..=10 {
            let part = f64::from(step) / 10.0;
            let to = (from.0 + by.0 * part, from.1 + by.1 * part);
            acts.extend(home.motion(0, to, 10.0 * f64::from(step)));
        }
        acts
    };
    let places = home.places();
    let (main, recents) = (middle(places.main), middle(places.recents));
    slide(&mut home, main, (0.0, -200.0));
    assert_eq!((home.scroll, home.recents_scroll), (180.0, 0.0));
    home.up(0, 100.0);
    assert!(home.is_coasting());
    // A finger stops it, and opens nothing.
    assert_eq!(tap_at(&mut home, main), []);
    assert!(!home.is_coasting());
    slide(&mut home, recents, (0.0, -9000.0));
    home.cancel();
    let bottom = home.recents_scroll;
    assert!(bottom > 500.0 && home.scroll == 180.0);
    let last = place(&home, Thing::Recent(29));
    assert!(last.y + last.h <= places.recents.y + places.recents.h);

    // To the side for the windows, from anywhere but the fan.
    let acts = slide(&mut home, main, (100.0, 0.0));
    assert_eq!(acts[..2], [Act::Grab, Act::Redraw]);
    assert_eq!(acts.last(), Some(&Act::Drag(80.0)));
    assert!(matches!(home.up(0, 100.0)[..], [_, Act::Fling(speed)] if speed > 500.0));

    // The buttons go to the list.
    home.scroll = 0.0;
    let at = middle(places.categories);
    tap_at(&mut home, at);
    while home.is_coasting() {
        home.coast(Duration::from_millis(16));
    }
    let places = home.places();
    assert!((home.scroll - places.apps_top).abs() < 0.01);
    assert_eq!(places.titles[0].0, Title::Category(Category::Internet));
    let button = Thing::PinCategory(Category::Internet);
    tap(&mut home, button);
    assert_eq!(home.pins[1], Pin::Category(Category::Internet));
    tap(&mut home, button);
    assert_eq!(home.pins.len(), 1);
}

#[test]
fn the_fan_starts_an_app() {
    let mut home = some();
    let pad = home.places().pad;
    let from = (pad.x + 100.0, pad.y + 30.0);
    home.down(0, from, 0.0, START);
    assert_eq!(home.deadline(), None);
    let fan = home.fan.as_ref().unwrap();
    assert_eq!(fan.start, from);
    // Only those with apps in them.
    let games = fan
        .categories
        .iter()
        .find(|ray| ray.what == Category::Games);
    assert_eq!(fan.categories.len(), 3);
    let at = games.unwrap().at;
    home.motion(0, at, 20.0);
    let go = home.fan.as_ref().unwrap().apps[1];
    assert_eq!(go.what, 3);
    home.motion(0, go.at, 40.0);
    assert_eq!(home.up(0, 60.0), [Act::Redraw, Act::Start(3)]);
    assert!(home.fan.is_none());
    // Letting go early does nothing.
    home.down(0, from, 0.0, START);
    assert_eq!(home.up(0, 60.0), [Act::Redraw]);
}

#[test]
fn everything_fits_on_all_screens() {
    let mut home = some();
    home.set_recents(vec![(5, "Now".into())]);
    for room in [
        (600.0, 356.0),
        (912.0, 1300.0),
        (1368.0, 856.0),
        (400.0, 700.0),
        (3840.0, 2000.0),
        (1368.0, 420.0),
    ] {
        home.set_room(room);
        let (width, height) = home.size();
        let places = home.places();
        let all = [
            places.all_apps,
            places.categories,
            places.search,
            places.main,
            places.recents,
            places.pad,
        ];
        for place in all.iter().chain(&places.clock) {
            assert!(place.x >= 0.0 && place.right() <= width, "{room:?}");
            assert!(place.y >= 0.0 && place.y + place.h <= height, "{room:?}");
        }
        assert_eq!(places.pad.y + places.pad.h, height);
        assert!(places.main.w > places.recents.w && places.main.h > 100.0);
        assert!(places.main.right() < places.recents.x);
        hold(&mut home, Thing::Pin(0));
        let popup = home.places().popup.unwrap();
        assert!(popup.x >= 0.0 && popup.right() <= width);
        assert!(popup.y >= 0.0 && popup.y + popup.h <= height);
        home.key(Key::Escape);
    }
}
