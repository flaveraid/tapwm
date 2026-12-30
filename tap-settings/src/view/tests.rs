use std::path::Path;

use super::{input::edit, *};

const WIDE: (f64, f64) = (1368.0, 912.0);

fn files() -> Files {
    Files::new(Path::new("/nowhere"))
}

fn update_with(view: &mut View, size: (f64, f64), files: &Files) {
    let mut measure =
        |text: &str, (size, _): Style| text.chars().count() as f64 * f64::from(size) * 0.55;
    view.update(size, files, &About::default(), &mut measure);
}

fn view(page: Page, size: (f64, f64)) -> View {
    let mut view = View::new(Some(page));
    update(&mut view, size);
    view
}

fn update(view: &mut View, size: (f64, f64)) {
    update_with(view, size, &files());
}

fn middle(place: Rect) -> (f64, f64) {
    (place.x + place.w / 2.0, place.y + place.h / 2.0)
}

fn row(view: &View, wanted: &str) -> usize {
    let is_it = |cell: &Cell| matches!(&cell.item, Item::Row { title, .. } if title == wanted);
    view.cells.iter().position(is_it).expect(wanted)
}

fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

fn tap(view: &mut View, at: (f64, f64)) -> Option<Act> {
    view.down(0, at, ms(0));
    view.up(0, ms(50), &files())
}

/// Whether something reaches out of the page or into the next one.
#[test]
fn everything_fits_in_any_window() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = Files::new(dir.path());
    files.add_region().unwrap();
    for size in [
        WIDE,
        (912.0, 1368.0),
        (683.0, 912.0),
        (360.0, 640.0),
        (1368.0, 300.0),
    ] {
        for page in Page::ALL {
            let mut view = View::new(Some(page));
            update_with(&mut view, size, &files);
            let room = view.page_place();
            let mut bottom = 0.0;
            for cell in &view.cells {
                let what = format!("{page:?} at {size:?}: {cell:?}");
                let place = cell.place;
                assert!(place.x >= room.x && place.right() <= room.right(), "{what}");
                assert!(place.w > 0.0 && place.h > 0.0, "{what}");
                assert!(place.y >= bottom, "{what}");
                bottom = place.y + place.h;
                let control = cell.control;
                if control.w > 0.0 {
                    assert!(control.x >= place.x && control.right() <= place.right());
                    assert!(control.y >= place.y, "{what}");
                    assert!(control.y + control.h <= bottom, "{what}");
                }
            }
        }
    }
}

#[test]
fn a_tap_switches_and_chooses() {
    let mut view = view(Page::Bar, WIDE);
    let place = view.control(row(&view, "Slide from anywhere on the bottom edge"));
    let off = Some(Val::Bool(false));
    assert_eq!(
        tap(&mut view, middle(place)),
        Some(Act::Set(Which::Shell, "start-anywhere", off))
    );
    let place = view.control(row(&view, "Time format"));
    let last = (place.right() - 5.0, middle(place).1);
    let hours = Some(Val::Text("24".into()));
    assert_eq!(
        tap(&mut view, last),
        Some(Act::Set(Which::Shell, "hours", hours))
    );
}

#[test]
fn one_setting_goes_back_to_its_default() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = Files::new(dir.path());
    let title = "Slide from anywhere on the bottom edge";
    let key = "start-anywhere";
    files
        .set(Which::Shell, key, Some(&Val::Bool(false)))
        .unwrap();
    for size in [WIDE, (400.0, 600.0), (330.0, 600.0)] {
        let mut view = View::new(Some(Page::Bar));
        update_with(&mut view, size, &files);
        let index = row(&view, title);
        let (back, place) = (view.revert(index), view.cells[index].place);
        assert!(back.x > place.x && back.right() <= view.control(index).x);
        let on = Some(Val::Bool(true));
        let act = Act::Set(Which::Shell, key, on);
        assert_eq!(tap(&mut view, middle(back)), Some(act));
        let other = row(&view, "Short slide distance");
        assert_eq!(view.revert(other).w, 0.0);
    }
}

#[test]
fn the_cross_closes_the_window_but_not_through_a_sheet() {
    for size in [WIDE, (400.0, 600.0)] {
        let mut view = view(Page::Gestures, size);
        let cross = middle(view.close());
        assert_eq!(tap(&mut view, cross), Some(Act::Close));
        let at = middle(view.cells[row(&view, "Swipe left")].place).down();
        tap(&mut view, at);
        assert!(view.sheet.is_some());
        assert_eq!(tap(&mut view, cross), None);
    }
}

#[test]
fn sliders_follow_sideways_and_pages_scroll_over_them() {
    let mut view = view(Page::Touchpad, (1368.0, 400.0));
    let index = row(&view, "Pointer speed");
    let down = view.control(index).y - 200.0;
    view.wheel((900.0, 200.0), down);
    let place = view.control(index);
    let (x, y) = middle(place);
    view.down(3, (x, y), ms(0));
    view.motion(3, (x + 30.0, y + 5.0), ms(10));
    view.motion(3, (place.right() + 50.0, y + 90.0), ms(20));
    assert_eq!(view.slider_value(index), Some(1.0));
    view.motion(3, (x + place.w * 0.151, y), ms(30));
    let act = view.up(3, ms(40), &files());
    let value = Some(Val::Number(0.3));
    assert_eq!(
        act,
        Some(Act::Set(Which::Tapwm, "touchpad.pointer-speed", value))
    );

    let before = view.scroll.at;
    view.down(3, (x, y), ms(100));
    view.motion(3, (x + 5.0, y + 30.0), ms(110));
    view.motion(3, (x + 80.0, y + 60.0), ms(120));
    assert_eq!(view.scroll.at, before - 30.0);
    assert_eq!(view.up(3, ms(121), &files()), None);
    assert!(view.tick(ms(16)) && view.scroll.at < before - 30.0);
    // The next touch stops it, and does nothing else.
    let place = view.control(index);
    assert_eq!(tap(&mut view, middle(place)), None);
    assert!(!view.tick(ms(16)));

    // Pausing within TRAIL damps the release speed instead of keeping pre-pause velocity.
    let mut paused_view = self::view(Page::Touchpad, (1368.0, 400.0));
    paused_view.wheel((900.0, 200.0), down);
    view.down(4, (x, y), ms(200));
    view.motion(4, (x + 5.0, y + 30.0), ms(210));
    view.motion(4, (x + 5.0, y + 60.0), ms(220));
    assert_eq!(view.up(4, ms(220), &files()), None);
    let fast = view.scroll.momentum.speed;

    paused_view.down(4, (x, y), ms(200));
    paused_view.motion(4, (x + 5.0, y + 30.0), ms(210));
    paused_view.motion(4, (x + 5.0, y + 60.0), ms(220));
    assert_eq!(paused_view.up(4, ms(280), &files()), None);
    let paused = paused_view.scroll.momentum.speed;
    assert!(fast < 0.0, "expected upward scroll speed, got {fast}");
    assert!(
        (paused - fast / 4.0).abs() < 1.0,
        "pause should damp speed to a quarter: paused={paused}, fast={fast}"
    );
}

#[test]
fn a_gesture_gets_an_action_or_a_command() {
    let mut view = view(Page::Gestures, WIDE);
    let slot = Slot::anywhere(3, "swipe", "left");
    let index = row(&view, "Swipe left");
    let at = middle(view.cells[index].place).down();
    tap(&mut view, at);
    let Some(Sheet {
        body: Body::List { options, chosen },
        ..
    }) = &view.sheet
    else {
        panic!("no list");
    };
    assert_eq!(options[chosen.unwrap()].0, "Scroll windows");
    let last = options.len() - 1;
    update(&mut view, WIDE);
    view.wheel((0.0, 0.0), 5000.0);
    let at = middle(view.option_place(last));
    assert_eq!(tap(&mut view, at), None);
    for key in ["gram", " x"] {
        view.key(&Key::Text(key.into()), &files());
    }
    view.key(&Key::Back, &files());
    (0..4).for_each(|_| drop(view.key(&Key::Left, &files())));
    view.key(&Key::Back, &files());
    view.key(&Key::Text("ri".into()), &files());
    let act = view.key(&Key::Enter, &files());
    assert_eq!(act, Some(Act::Gesture(slot, Doing::Run("riram".into()))));
    assert!(view.sheet.is_none());
}

/// Choose what has this label in the sheet.
fn choose(view: &mut View, files: &Files, wanted: &str) -> Option<Act> {
    let Some(Sheet {
        body: Body::List { options, .. },
        ..
    }) = &view.sheet
    else {
        panic!("no list");
    };
    let is_it = |(label, _): &(String, Pick)| label == wanted;
    let index = options.iter().position(is_it).expect(wanted);
    view.pick(index, files)
}

/// Tap a button of the pad with a finger.
fn press(view: &mut View, wanted: &str) {
    update(view, WIDE);
    let Some(Sheet {
        body: Body::Keys(pad),
        ..
    }) = &view.sheet
    else {
        panic!("no pad");
    };
    let index = pad.buttons.iter().position(|b| b.label() == wanted);
    let index = index.expect(wanted);
    let list = view.sheet_places().list;
    let at = view.key_places()[index];
    view.wheel((0.0, 0.0), at.y + at.h - list.y - list.h);
    let at = middle(view.key_places()[index]);
    assert_eq!(tap(view, at), None);
}

#[test]
fn a_shortcut_gets_other_keys() {
    let mut view = view(Page::Shortcuts, WIDE);
    let files = files();
    let index = row(&view, "Undo");
    view.touch_item(index, &files);
    assert_eq!(choose(&mut view, &files, "Terminals: Not available"), None);
    press(&mut view, "Shift");
    let Some(Body::Keys(pad)) = view.sheet.as_ref().map(|sheet| &sheet.body) else {
        panic!("no pad");
    };
    assert_eq!(pad.text(), "Ctrl+Shift+Z");
    let keys = |keys: &str| Choice::Keys(keys.into());
    let act = |choice| Some(Act::SetKeys("Undo".into(), For::Terminals, choice));
    let save = middle(view.sheet_places().save);
    assert_eq!(tap(&mut view, save), act(keys("Ctrl+Shift+Z")));
    assert!(view.sheet.is_none());

    view.touch_item(index, &files);
    choose(&mut view, &files, "Terminals: Not available");
    press(&mut view, "Same as all apps");
    assert_eq!(view.key(&Key::Enter, &files), act(Choice::Same));

    view.touch_item(index, &files);
    let act = choose(&mut view, &files, "Remove from bar");
    assert_eq!(act, Some(Act::RemoveShortcut(2, "Undo".into())));
}

#[test]
fn single_keys_can_be_added_and_sent_by_gestures() {
    let mut view = view(Page::Shortcuts, WIDE);
    let files = files();
    let add = row(&view, "Add shortcut");
    view.touch_item(add, &files);
    let act = choose(&mut view, &files, "Find");
    assert_eq!(act, Some(Act::AddShortcut("Find".into())));
    view.touch_item(add, &files);
    choose(&mut view, &files, CUSTOM_KEYS);
    // Nothing is chosen yet, and then a key that does not exist.
    press(&mut view, "Other key…");
    view.key(&Key::Text("nonsense".into()), &files);
    assert_eq!(view.key(&Key::Enter, &files), None);
    assert!(view.problem.take().is_some());
    press(&mut view, "F5");
    assert_eq!(
        view.key(&Key::Enter, &files),
        Some(Act::AddShortcut("F5".into()))
    );

    let slot = Slot::anywhere(4, "tap", "");
    view.choose_action(slot.clone(), &files);
    choose(&mut view, &files, "Send shortcut…");
    let act = choose(&mut view, &files, "Paste (Ctrl+V)");
    let doing = Doing::Shortcut("Paste".into());
    assert_eq!(act, Some(Act::Gesture(slot.clone(), doing)));
    view.choose_action(slot.clone(), &files);
    choose(&mut view, &files, "Send shortcut…");
    choose(&mut view, &files, CUSTOM_KEYS);
    // A physical keyboard works as well.
    view.key(&Key::Text("x".into()), &files);
    let doing = Doing::Shortcut("X".into());
    assert_eq!(
        view.key(&Key::Enter, &files),
        Some(Act::Gesture(slot, doing))
    );
}

#[test]
fn a_shortcut_moves_past_others() {
    for size in [WIDE, (360.0, 640.0)] {
        let mut view = view(Page::Shortcuts, size);
        let [copy, paste, undo] = ["Copy", "Paste", "Undo"].map(|name| row(&view, name));
        let place = |view: &View, index: usize| moved(view.cells[index].place, view.down_by(index));
        let (before, from) = (place(&view, copy), middle(view.handle(copy)));
        let step = place(&view, paste).y - before.y;
        let mut drag = |down: f64| {
            view.down(0, from, ms(0));
            view.motion(0, (from.0, from.1 + down), ms(10));
            let places = [copy, paste, undo].map(|index| place(&view, index).y);
            (places, view.up(0, ms(20), &files()))
        };
        let y = before.y;
        let (places, act) = drag(step + 5.0);
        assert_eq!(places, [y + step + 5.0, y, y + 2.0 * step]);
        assert_eq!(act, Some(Act::MoveShortcut(0, 1)));
        assert_eq!(drag(500.0).1, Some(Act::MoveShortcut(0, 2)));
        assert_eq!(drag(20.0).1, None);
        assert_eq!(drag(-500.0).1, None);
        // A tap on it does nothing.
        assert_eq!(tap(&mut view, from), None);
        assert!(view.sheet.is_none() && view.held_row().is_none());
    }
}

#[test]
fn a_region_follows_a_finger() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = Files::new(dir.path());
    files.add_region().unwrap();
    for size in [WIDE, (912.0, 1368.0), (330.0, 600.0)] {
        let mut view = View::new(Some(Page::Regions));
        update_with(&mut view, size, &files);
        let index = row(&view, "Area");
        let screen = view.control(index);
        let at = |x: f64, y: f64| (screen.x + screen.w * x, screen.y + screen.h * y);
        let mut drag = |from: (f64, f64), to: (f64, f64)| {
            view.down(0, from, ms(0));
            // A finger that starts to move does not make it jump.
            let start = (from.0 - 11.0, from.1);
            view.motion(0, start, ms(10));
            view.motion(0, (start.0 + to.0 - from.0, to.1), ms(20));
            view.up(0, ms(30), &files)
        };
        let corner = Area::CORNER;
        let act = |area| Some(Act::MoveRegion("Region 1".into(), area));
        let moved = Area {
            x: 30.0,
            y: 40.0,
            ..corner
        };
        assert_eq!(drag(at(0.9, 0.1), at(0.4, 0.5)), act(moved));
        let larger = Area {
            x: 50.0,
            width: 50.0,
            height: 60.0,
            ..corner
        };
        assert_eq!(drag(at(0.8, 0.2), at(0.5, 0.6)), act(larger));
        assert_eq!(drag(at(0.3, 0.8), at(0.5, 0.8)), None);
        assert_eq!(view.held_area(index), None);
    }
}

#[test]
fn a_region_gets_a_gesture_and_loses_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = Files::new(dir.path());
    files.add_region().unwrap();
    let mut view = View::new(Some(Page::Regions));
    update_with(&mut view, WIDE, &files);
    let add = row(&view, "Add gesture");
    view.touch_item(add, &files);
    assert!(choose(&mut view, &files, "2-finger tap").is_none());
    let slot = Slot {
        region: Some("Region 1".into()),
        ..Slot::anywhere(2, "tap", "")
    };
    let lock = Doing::Action("lock".into());
    let act = choose(&mut view, &files, "Lock screen");
    assert_eq!(act, Some(Act::Gesture(slot.clone(), lock.clone())));

    files.set_gesture(&slot, &lock).unwrap();
    update_with(&mut view, WIDE, &files);
    let index = row(&view, "2-finger tap");
    view.touch_item(index, &files);
    let act = choose(&mut view, &files, "Remove gesture");
    assert_eq!(act, Some(Act::Gesture(slot, Doing::nothing())));
}

#[test]
fn a_narrow_window_shows_one_thing_at_a_time() {
    let mut view = View::new(None);
    update(&mut view, (683.0, 912.0));
    assert!(view.shows_list() && !view.shows_page());
    let is_it = |line: &Line| matches!(line.entry, Entry::Page(Page::Windows));
    let mut lines = view.shown_lines();
    let (.., place) = lines.find(|(_, line, _)| is_it(line)).unwrap();
    drop(lines);
    let at = middle(place);
    tap(&mut view, at);
    update(&mut view, (683.0, 912.0));
    assert_eq!(view.page, Page::Windows);
    assert!(view.shows_page() && !view.shows_list());
    let at = middle(view.back().unwrap());
    tap(&mut view, at);
    assert!(view.shows_list());
    update(&mut view, WIDE);
    assert!(view.shows_list() && view.shows_page());
}

/// Type something, one letter after the other.
fn enter(view: &mut View, text: &str) {
    for letter in text.chars() {
        view.key(&Key::Text(letter.into()), &files());
    }
}

/// The things that were found, and their places.
fn found(view: &View) -> Vec<(String, Rect)> {
    let lines = view.shown_lines();
    let found = lines.filter_map(|(_, line, place)| match &line.entry {
        Entry::Found(found) => Some((found.title.clone(), place)),
        _ => None,
    });
    found.collect()
}

#[test]
fn a_search_leads_to_a_setting() {
    for size in [WIDE, (683.0, 500.0)] {
        let mut view = View::new(None);
        update(&mut view, size);
        assert_eq!(view.writes(), None);
        let field = middle(view.search_place());
        tap(&mut view, field);
        assert_eq!(view.writes(), Some(view.search_place()));
        enter(&mut view, "pointer sp");
        update(&mut view, size);
        let first = found(&view).remove(0);
        assert_eq!(first.0, "Pointer speed");
        tap(&mut view, middle(first.1));
        update(&mut view, size);
        assert_eq!((view.page, view.writes()), (Page::Touchpad, None));
        assert!(view.shows_page());
        let index = row(&view, "Pointer speed");
        assert_eq!(view.marked, Some(index));
        let mut shown = view.shown();
        assert!(shown.any(|(at, _, place)| {
            at == index && place.y >= HEADER && place.y + place.h <= size.1
        }));
        drop(shown);
        // It stays marked until the next touch, and what was found stays, too.
        update(&mut view, size);
        assert_eq!(view.marked, Some(index));
        if let Some(back) = view.back() {
            tap(&mut view, middle(back));
        }
        assert_eq!(found(&view)[0].0, "Pointer speed");
        tap(&mut view, (size.0 - 5.0, size.1 - 5.0));
        view.key(&Key::Escape, &files());
        update(&mut view, size);
        assert!(found(&view).is_empty());
        assert!(view.query.text.is_empty());
    }
}

#[test]
fn typing_searches_and_enter_opens_the_first() {
    let mut view = view(Page::Bar, WIDE);
    enter(&mut view, " langx");
    assert_eq!(view.query.text(), "langx");
    view.key(&Key::Back, &files());
    update(&mut view, WIDE);
    view.key(&Key::Enter, &files());
    assert_eq!(view.page, Page::Languages);
    let clear = middle(view.clear().unwrap());
    tap(&mut view, clear);
    assert!(view.query.text.is_empty() && view.writes().is_some());
    // The arrows belong to the field while it is open.
    view.key(&Key::Right, &files());
    assert_eq!(view.page, Page::Languages);
    view.key(&Key::Escape, &files());
    view.key(&Key::Right, &files());
    assert_eq!(view.page, Page::Locking);
}

#[test]
fn what_needs_a_missing_program_cannot_be_touched() {
    let about = About {
        missing: vec![Part::Tapboard, Part::Shell],
        ..About::default()
    };
    let files = files();
    let show = |page| {
        let mut view = View::new(Some(page));
        let mut measure = |text: &str, _: Style| text.chars().count() as f64 * 8.0;
        view.update((1368.0, 2000.0), &files, &about, &mut measure);
        view
    };
    let mut view = show(Page::Typing);
    assert_eq!(view.cells[0].control.w, view.control(0).w);
    let button = middle(view.control(0));
    assert_eq!(tap(&mut view, button), Some(Act::OpenGuide));
    let rows = (0..view.cells.len()).filter(|index| view.cells[*index].off.is_some());
    let rows: Vec<usize> = rows.collect();
    assert!(!rows.is_empty());
    for index in rows {
        // The page says it once.
        assert!(!view.cells[index].says_why());
        let at = middle(view.control(index));
        assert_eq!(tap(&mut view, at), None);
    }

    let mut view = show(Page::Locking);
    let at = middle(view.cells[row(&view, "Lock screen program")].place).down();
    tap(&mut view, at);
    let Some(Sheet {
        body: Body::List { options, .. },
        ..
    }) = &view.sheet
    else {
        panic!("no list");
    };
    let is_it = |(label, _): &(String, Pick)| label == "tap-lock (requires tap-shell)";
    let index = options.iter().position(is_it).unwrap();
    let at = middle(view.option_place(index));
    assert_eq!(tap(&mut view, at), None);
    assert!(view.sheet.is_some());
}

#[test]
fn a_word_can_be_deleted() {
    let mut text: Vec<char> = "one two  ".chars().collect();
    let mut cursor = text.len();
    edit(&mut text, &mut cursor, &Key::BackWord);
    assert_eq!(text.iter().collect::<String>(), "one ");
    edit(&mut text, &mut cursor, &Key::BackWord);
    edit(&mut text, &mut cursor, &Key::BackWord);
    assert!(text.is_empty() && cursor == 0);
}

#[test]
fn pictures_folder_row_opens_picker() {
    let mut view = view(Page::Wallpaper, WIDE);
    let at = middle(view.cells[row(&view, "Pictures folder")].place).down();
    assert_eq!(tap(&mut view, at), Some(Act::OpenFolder(None)));
    assert!(view.sheet.is_none());
}

#[test]
fn key_bindings_can_be_edited_and_added() {
    let files = files();
    let mut view = view(Page::Keys, WIDE);

    // Toggle when-locked on a default binding.
    let index = row(&view, "Super+Q");
    view.touch_item(index, &files);
    let act = choose(&mut view, &files, "Works on lock screen: Off");
    assert_eq!(
        act,
        Some(Act::SetKeyBinding(KeyBinding {
            keys: "Super+Q".into(),
            doing: Doing::Action("close-window".into()),
            when_locked: Some(true),
        }))
    );

    // Rebind an existing key using a hardware key button on the pad.
    view.touch_item(index, &files);
    assert_eq!(choose(&mut view, &files, "Change keys…"), None);
    press(&mut view, "Power");
    assert_eq!(
        view.key(&Key::Enter, &files),
        Some(Act::RebindKey("Super+Q".into(), "Super+Power".into()))
    );

    // Add a brand-new binding: pick keys first, then action.
    let add = row(&view, "Add shortcut");
    view.touch_item(add, &files);
    press(&mut view, "Super");
    press(&mut view, "X");
    assert_eq!(view.key(&Key::Enter, &files), None);
    let act = choose(&mut view, &files, "Sleep");
    assert_eq!(
        act,
        Some(Act::SetKeyBinding(KeyBinding {
            keys: "Super+X".into(),
            doing: Doing::Action("sleep".into()),
            when_locked: None,
        }))
    );
}

trait Down {
    fn down(self) -> Self;
}

impl Down for (f64, f64) {
    /// From the page to the window.
    fn down(self) -> Self {
        (self.0, self.1 + HEADER)
    }
}
