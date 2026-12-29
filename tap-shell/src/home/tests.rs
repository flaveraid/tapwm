use super::*;

const START: Duration = Duration::from_secs(100);

fn home(apps: &[(&str, &str)], pins: Vec<Pin>) -> Home {
    let app = |(name, categories): &(&str, &str)| App {
        id: name.to_string(),
        name: name.to_string(),
        categories: categories.to_string(),
        ..App::default()
    };
    let apps = apps.iter().map(app).collect();
    let mut home = Home::new(Rc::new(apps), Rc::new(pins), Rc::new(Layout::default()));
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
    if let Some((_, r)) = places.popup_things.iter().find(|(own, _)| *own == thing) {
        return *r;
    }
    if let Some((_, r)) = places.widget_things.iter().find(|(own, _)| *own == thing) {
        return *r;
    }
    if let Some((_, _, r)) = places.list_things.iter().find(|(_, own, _)| *own == thing) {
        return *r;
    }
    panic!("no {thing:?}");
}

fn middle(place: Rect) -> (f64, f64) {
    (place.x + place.w / 2.0, place.y + place.h / 2.0)
}

fn on(home: &Home, thing: Thing, across: f64, down: f64) -> (f64, f64) {
    let place = place(home, thing);
    (place.x + place.w * across, place.y + place.h * down)
}

fn apply_acts(home: &mut Home, acts: &mut Vec<Act>) {
    acts.retain(|act| *act != Act::Redraw);
    for act in acts.iter() {
        match act {
            Act::Pins(pins) => {
                home.set_pins(&Rc::new(pins.clone()));
            }
            Act::Layout(layout) => {
                home.set_layout(&Rc::new(layout.clone()));
            }
            _ => {}
        }
    }
}

fn tap_at(home: &mut Home, at: (f64, f64)) -> Vec<Act> {
    let mut acts = home.down(0, at, 0.0, START);
    acts.extend(home.up(0, 50.0));
    apply_acts(home, &mut acts);
    acts
}

fn tap(home: &mut Home, thing: Thing) -> Vec<Act> {
    let at = middle(place(home, thing));
    tap_at(home, at)
}

fn carry(home: &mut Home, thing: Thing, to: (f64, f64)) {
    let at = middle(place(home, thing));
    home.down(0, at, 0.0, START);
    assert!(!home.wait(START + HOLD / 2));
    assert_eq!(home.deadline(), Some(START + HOLD));
    assert!(home.wait(START + HOLD));
    home.motion(0, (at.0 + 20.0, at.1), 500.0);
    home.motion(0, to, 600.0);
}

fn let_go(home: &mut Home) -> Vec<Act> {
    let mut acts = home.up(0, 700.0);
    apply_acts(home, &mut acts);
    acts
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

fn widget_of(home: &Home, source: AppsSource) -> u32 {
    home.layout
        .widgets
        .iter()
        .find(|w| matches!(w.kind, WidgetKind::Apps { source: s, .. } if s == source))
        .unwrap()
        .id
}

#[test]
fn a_tap_opens_apps_pairs_weather_and_buttons() {
    let mut home = some();
    home.set_pins(&Rc::new(vec![app("Mail"), pair("Go", "Draw"), app("Gone")]));
    home.set_recents(vec![(5, "Now".into())]);
    assert_eq!(tap(&mut home, Thing::App(1)), [Act::Start(1)]);
    assert_eq!(tap(&mut home, Thing::Recent(0)), [Act::Start(5)]);
    assert_eq!(tap(&mut home, Thing::Pin(0)), [Act::Start(4)]);
    assert_eq!(tap(&mut home, Thing::Pin(1)), [Act::Pair([3, 2])]);
    assert_eq!(tap(&mut home, Thing::Search), [Act::Search]);
    assert_eq!(tap(&mut home, Thing::Weather), [Act::RefreshWeather]);

    let settings_btn = home
        .layout
        .widgets
        .iter()
        .find(|w| {
            matches!(
                w.kind,
                WidgetKind::Button {
                    action: ButtonAction::Settings
                }
            )
        })
        .unwrap()
        .id;
    assert_eq!(
        tap(&mut home, Thing::Button(settings_btn)),
        [Act::Button(ButtonAction::Settings)]
    );

    // Uninstalled pins are hidden but preserved.
    let shows = |home: &Home, thing| {
        home.places()
            .list_things
            .iter()
            .any(|(_, own, _)| *own == thing)
    };
    assert!(!shows(&home, Thing::Pin(2)));
    let (one, two) = (place(&home, Thing::Pin(0)), place(&home, Thing::Pin(1)));
    assert!(two.w > 2.0 * one.w && two.x > one.right());
}

#[test]
fn dragging_pins_groups_and_pairs() {
    let mut home = some();
    let to = on(&home, Thing::Pin(1), 0.1, 0.5);
    carry(&mut home, Thing::App(1), to);
    assert_eq!(home.hint().unwrap(), "Pin Chess");
    let_go(&mut home);
    assert_eq!(home.pins[..3], [app("Browser"), app("Chess"), app("Draw")]);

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

    let to = on(&home, Thing::Pin(3), 0.5, 0.5);
    carry(&mut home, Thing::Pin(4), to);
    assert_eq!(home.hint().unwrap(), "Add Mail to Graphics");
    let to = on(&home, Thing::Pin(1), 0.4, 0.8);
    home.motion(0, to, 650.0);
    assert_eq!(home.hint().unwrap(), "Move Mail");

    let to = on(&home, Thing::Pin(4), 0.5, 0.5);
    home.motion(0, to, 690.0);
    let before = home.pins.clone();
    let_go(&mut home);
    assert_eq!(home.pins, before);

    // Dropping a pin on Recents unpins it.
    let recents = home
        .places()
        .list(widget_of(&home, AppsSource::Recents))
        .unwrap()
        .card;
    carry(&mut home, Thing::Pin(0), middle(recents));
    assert_eq!(home.hint().unwrap(), "Unpin Browser");
    let_go(&mut home);
    assert_eq!(home.pins.len(), before.len() - 1);
}

#[test]
fn all_apps_grouping_drag_rename_remove_and_ungroup() {
    let mut home = some();
    // Drag Chess onto Go inside All apps to form a "Games" group.
    let to = middle(place(&home, Thing::App(3)));
    carry(&mut home, Thing::App(1), to);
    assert_eq!(home.hint().unwrap(), "Group Go and Chess");
    let acts = let_go(&mut home);
    assert!(acts.iter().any(|a| matches!(a, Act::Layout(_))));
    assert_eq!(home.layout.all_groups.len(), 1);
    assert_eq!(home.layout.all_groups[0].name, "Games");
    assert_eq!(home.layout.all_groups[0].apps, ["Go", "Chess"]);

    // Grouped apps disappear from top-level All apps list.
    assert!(!home.all_items().contains(&Thing::App(1)));
    assert!(home.all_items().contains(&Thing::AllGroup(0)));

    // Drag Browser into the Games group.
    let to = middle(place(&home, Thing::AllGroup(0)));
    carry(&mut home, Thing::App(0), to);
    assert_eq!(home.hint().unwrap(), "Add Browser to Games");
    let_go(&mut home);
    assert_eq!(home.layout.all_groups[0].apps, ["Go", "Chess", "Browser"]);

    // Open group, rename it, launch a member, remove a member, and ungroup.
    tap(&mut home, Thing::AllGroup(0));
    assert_eq!(tap(&mut home, Thing::GroupName), [Act::Type]);
    assert!(home.is_naming());
    home.key(Key::BackWord);
    home.key(Key::Text("Favorites".into()));
    let acts = tap_at(&mut home, (5.0, 5.0));
    assert!(matches!(&acts[..], [Act::StopTyping, Act::Layout(_)]));
    assert_eq!(home.layout.all_groups[0].name, "Favorites");

    tap(&mut home, Thing::AllGroup(0));
    assert_eq!(tap(&mut home, Thing::Member(1)), [Act::Start(1)]);

    tap(&mut home, Thing::AllGroup(0));
    assert_eq!(
        hold(&mut home, Thing::Member(2)),
        [Choice::Remove, Choice::Unpin]
    );
    tap(&mut home, Thing::Choice(0));
    assert_eq!(home.layout.all_groups[0].apps, ["Go", "Chess"]);

    assert_eq!(hold(&mut home, Thing::AllGroup(0)), [Choice::Ungroup]);
    tap(&mut home, Thing::Choice(0));
    assert!(home.layout.all_groups.is_empty());
    assert!(home.all_items().contains(&Thing::App(1)));
}

#[test]
fn holding_opens_a_menu() {
    let mut home = some();
    assert_eq!(hold(&mut home, Thing::App(1)), [Choice::Pin]);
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

    // Right-clicking empty space offers Edit Home failsafe.
    home.second_button((2.0, 2.0));
    assert_eq!(home.popup(), Some(&Popup::Menu(vec![Choice::EditHome])));
    tap(&mut home, Thing::Choice(0));
    assert!(home.editing);
}

#[test]
fn edit_mode_adds_removes_toggles_view_moves_and_resizes_widgets() {
    let mut home = some();
    let edit_btn = home
        .layout
        .widgets
        .iter()
        .find(|w| {
            matches!(
                w.kind,
                WidgetKind::Button {
                    action: ButtonAction::Edit
                }
            )
        })
        .unwrap()
        .id;
    tap(&mut home, Thing::Button(edit_btn));
    assert!(home.editing);

    let all_id = widget_of(&home, AppsSource::All);
    // Toggle All apps from Icons to List view.
    tap(&mut home, Thing::WidgetView(all_id));
    assert!(matches!(
        home.layout.widget(all_id).unwrap().kind,
        WidgetKind::Apps {
            source: AppsSource::All,
            view: ViewMode::List
        }
    ));

    // Add widget popup does not offer already-placed AppsSource::All.
    tap(&mut home, Thing::EditAdd);
    let Some(Popup::AddWidget(kinds)) = home.popup().cloned() else {
        panic!("expected AddWidget popup");
    };
    assert!(!kinds.iter().any(|k| matches!(
        k,
        WidgetKind::Apps {
            source: AppsSource::All,
            ..
        }
    )));
    let games_idx = kinds
        .iter()
        .position(|k| {
            matches!(
                k,
                WidgetKind::Apps {
                    source: AppsSource::Category(Category::Games),
                    ..
                }
            )
        })
        .unwrap();
    tap(&mut home, Thing::AddOption(games_idx));
    let games_id = widget_of(&home, AppsSource::Category(Category::Games));

    // Remove the newly added Games container.
    tap(&mut home, Thing::WidgetRemove(games_id));
    assert!(home.layout.widget(games_id).is_none());

    // Drag resize handle of Pinned container to shrink its row_span.
    let pinned_id = widget_of(&home, AppsSource::Pinned);
    let handle = middle(place(&home, Thing::WidgetResize(pinned_id)));
    home.down(0, handle, 0.0, START);
    home.motion(0, (handle.0, handle.1 - 70.0), 50.0);
    let_go(&mut home);
    assert!(home.layout.widget(pinned_id).unwrap().row_span < 3);

    // Exit edit mode with Escape.
    home.key(Key::Escape);
    assert!(!home.editing);
}

#[test]
fn containers_scroll_independently_and_swipe_switches_strip() {
    let names: Vec<String> = (10..99).map(|number| format!("App {number}")).collect();
    let kinds = ["Game;", "Network;", "Office;"];
    let apps: Vec<_> = names
        .iter()
        .enumerate()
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
    let all_id = widget_of(&home, AppsSource::All);
    let recents_id = widget_of(&home, AppsSource::Recents);
    let places = home.places();
    let all_pt = middle(places.list(all_id).unwrap().list);
    let recents_pt = middle(places.list(recents_id).unwrap().list);

    slide(&mut home, all_pt, (0.0, -200.0));
    assert!(home.scroll_of(all_id) > 100.0);
    assert_eq!(home.scroll_of(recents_id), 0.0);
    home.up(0, 100.0);
    assert!(home.is_coasting());
    assert_eq!(tap_at(&mut home, all_pt), []);
    assert!(!home.is_coasting());

    slide(&mut home, recents_pt, (0.0, -9000.0));
    home.cancel();
    assert!(home.scroll_of(recents_id) > 400.0);

    let acts = slide(&mut home, all_pt, (100.0, 0.0));
    assert_eq!(acts[..2], [Act::Grab, Act::Redraw]);
    assert!(matches!(home.up(0, 100.0)[..], [_, Act::Fling(speed)] if speed > 500.0));
}

#[test]
fn the_fan_starts_an_app() {
    let mut home = some();
    let pad = place(&home, Thing::Pad);
    let from = (pad.x + 100.0, pad.y + 30.0);
    home.down(0, from, 0.0, START);
    assert_eq!(home.deadline(), None);
    let fan = home.fan.as_ref().unwrap();
    assert_eq!(fan.start, from);
    let games = fan
        .categories
        .iter()
        .find(|ray| ray.what == Category::Games);
    assert_eq!(fan.categories.len(), 3);
    home.motion(0, games.unwrap().at, 20.0);
    let go = home.fan.as_ref().unwrap().apps[1];
    assert_eq!(go.what, 3);
    home.motion(0, go.at, 40.0);
    assert_eq!(home.up(0, 60.0), [Act::Redraw, Act::Start(3)]);
    assert!(home.fan.is_none());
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
        for w in &places.widgets {
            let p = w.place;
            assert!(p.x >= 0.0 && p.right() <= width + 0.5, "{room:?} {w:?}");
            assert!(p.y >= 0.0 && p.y + p.h <= height + 0.5, "{room:?} {w:?}");
        }
        for (i, a) in places.widgets.iter().enumerate() {
            for b in &places.widgets[..i] {
                let overlaps = a.place.x < b.place.right() - 0.5
                    && a.place.right() > b.place.x + 0.5
                    && a.place.y < b.place.y + b.place.h - 0.5
                    && a.place.y + a.place.h > b.place.y + 0.5;
                assert!(!overlaps, "{room:?} {a:?} overlaps {b:?}");
            }
        }
        hold(&mut home, Thing::Pin(0));
        let popup = home.places().popup.unwrap();
        assert!(popup.x >= 0.0 && popup.right() <= width + 0.5);
        assert!(popup.y >= 0.0 && popup.y + popup.h <= height + 0.5);
        home.key(Key::Escape);
    }
}
