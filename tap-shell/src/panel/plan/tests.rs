use libpulse_binding::volume::{ChannelVolumes, Volume};

use super::{
    places::{ABOVE_AND_BELOW, NOTE_GAP},
    *,
};
use crate::{
    brightness::Screen,
    map::Rect,
    sound::{Device, Devices},
};

fn line(id: u32) -> Line {
    Line {
        note: Note {
            id,
            ..Note::default()
        }
        .into(),
        age: "now".into(),
    }
}

fn devices(count: u32) -> Devices {
    let device = |index| {
        let mut volume = ChannelVolumes::default();
        volume.set(2, Volume(Volume::NORMAL.0 / 2));
        Device {
            index,
            name: index.to_string(),
            volume,
            ..Device::default()
        }
    };
    Devices {
        all: (0..count).map(device).collect(),
        active: "0".into(),
    }
}

fn screen(id: u32, level: f64) -> News {
    News::Is(Screen {
        id,
        level,
        ..Screen::default()
    })
}

fn screens(count: u32) -> Screens {
    let mut screens = Screens::default();
    (0..count).for_each(|id| screens.apply(screen(id, 0.5)));
    screens
}

fn plan() -> Plan {
    let status = Status {
        screens: screens(1),
        sound: Sound {
            outputs: devices(2),
            inputs: devices(1),
        },
        notes: Some((1..=2).map(line).collect()),
        can_rotate: true,
        can_session: true,
        ..Status::default()
    };
    Plan::new(status, Place::Top, (1368.0, 912.0))
}

fn middle(plan: &Plan, thing: Thing) -> (f64, f64) {
    let places = plan.places().things;
    let (_, place) = places.iter().find(|(known, _)| *known == thing).unwrap();
    (place.x + place.w / 2.0, place.y + place.h / 2.0)
}

const START: Duration = Duration::ZERO;

#[test]
fn nothing_overlaps_and_only_what_there_is_shows() {
    for screen in [1368.0, 300.0] {
        for place in [
            Place::Top,
            Place::Corner { is_dense: false },
            Place::Corner { is_dense: true },
        ] {
            let mut plan = plan();
            (plan.screen.0, plan.place) = (screen, place);
            plan.status.screens = screens(2);
            plan.listed = Some(Slider::Brightness);
            let places = plan.places();
            let inside = |place: &Rect| {
                place.x >= 0.0
                    && place.right() <= plan.width()
                    && place.y + place.h <= places.height
            };
            assert!(places.things.iter().all(|(_, place)| inside(place)));
            for (i, (a, first)) in places.things.iter().enumerate() {
                for (b, second) in &places.things[i + 1..] {
                    let apart = first.right() <= second.x
                        || second.right() <= first.x
                        || first.y + first.h <= second.y;
                    assert!(apart, "{a:?} {b:?}");
                }
            }
        }
    }
    let few = Plan::new(Status::default(), Place::Top, (1368.0, 912.0)).places();
    let things: Vec<_> = few.things.iter().map(|(thing, _)| *thing).collect();
    assert_eq!(things, [Thing::Grip]);

    let full = Status {
        can_rotate: true,
        can_session: true,
        ..Status::default()
    };
    let things: Vec<_> = Plan::new(full, Place::Top, (1368.0, 912.0))
        .places()
        .things
        .into_iter()
        .map(|(thing, _)| thing)
        .collect();
    assert_eq!(things, [Thing::PowerMenu, Thing::Rotation, Thing::Grip]);
}

#[test]
fn sliders_follow_the_finger_and_nothing_else() {
    let mut plan = plan();
    let volume = Thing::Slider(Slider::Volume(Kind::Output));
    let level = |plan: &Plan| plan.status.sound.outputs.active().unwrap().level();
    let (x, y) = middle(&plan, volume);
    plan.down(1, (x, y), 0.0, START);
    assert!((level(&plan) - 0.5).abs() < 0.01);
    let acts = plan.motion(1, (450.0, y - 90.0), 10.0);
    let what = What::Level(1.0);
    let change = sound::Change {
        kind: Kind::Output,
        what,
    };
    assert_eq!(acts, [Act::Redraw, Act::Change(Change::Sound(change))]);
    // Someone else changes it meanwhile.
    plan.set_sound(Sound {
        outputs: devices(2),
        ..Sound::default()
    });
    assert_eq!(level(&plan), 1.0);
    assert_eq!(plan.up(1, 20.0), [Act::Redraw]);
    plan.set_sound(Sound {
        outputs: devices(2),
        ..Sound::default()
    });
    assert!((level(&plan) - 0.5).abs() < 0.01);

    let light = |plan: &Plan| plan.status.screens.active().unwrap().level;
    plan.down(
        1,
        middle(&plan, Thing::Slider(Slider::Brightness)),
        0.0,
        START,
    );
    assert_eq!(
        plan.motion(1, (450.0, y), 10.0),
        [Act::Redraw, Act::Change(Change::Brightness(0, 1.0))]
    );
    plan.set_screen(screen(0, 0.2));
    assert_eq!(light(&plan), 1.0);
    plan.up(1, 20.0);
    plan.set_screen(screen(0, 0.2));
    assert_eq!(light(&plan), 0.2);
}

#[test]
fn a_tap_on_the_symbol_mutes_and_a_slide_does_not() {
    let mut plan = plan();
    let kind = Kind::Input;
    let y = middle(&plan, Thing::Slider(Slider::Volume(kind))).1;
    for is_muted in [true, false] {
        plan.down(1, (30.0, y), 0.0, START);
        let what = What::Mute(is_muted);
        let change = Act::Change(Change::Sound(sound::Change { kind, what }));
        assert_eq!(plan.up(1, 9.0), [Act::Redraw, change]);
    }
    assert_eq!(plan.down(1, (30.0, y), 0.0, START), [Act::Redraw]);
    plan.motion(1, (450.0, y), 10.0);
    assert_eq!(plan.up(1, 20.0), [Act::Redraw]);
    let active = plan.status.sound.inputs.active().unwrap();
    assert_eq!((active.level(), active.is_muted), (1.0, false));
}

#[test]
fn the_button_lists_devices_if_there_is_a_choice() {
    let mut plan = plan();
    let has = |plan: &Plan, wanted| {
        let things = plan.places().things;
        things.iter().any(|(thing, _)| *thing == wanted)
    };
    assert!(!has(&plan, Thing::Choices(Slider::Volume(Kind::Input))));
    let kind = Kind::Output;
    let slider = Slider::Volume(kind);
    let second = Thing::Choice(slider, 1);
    for is_open in [true, false, true] {
        assert_eq!(tap(&mut plan, Thing::Choices(slider)), [Act::Redraw]);
        assert_eq!(has(&plan, second), is_open);
    }
    let what = What::Use(1);
    let change = Act::Change(Change::Sound(sound::Change { kind, what }));
    assert_eq!(tap(&mut plan, second), [Act::Redraw, change]);
    assert_eq!(plan.status.sound.outputs.active, "1");
    assert!(!has(&plan, second));
}

#[test]
fn the_slider_is_for_the_chosen_screen() {
    let mut plan = plan();
    let slider = Slider::Brightness;
    let button = Thing::Choices(slider);
    let has_button = |plan: &Plan| {
        let things = plan.places().things;
        things.iter().any(|(thing, _)| *thing == button)
    };
    assert!(!has_button(&plan));
    plan.set_screen(screen(8, 0.7));
    assert!(has_button(&plan));
    tap(&mut plan, button);
    assert_eq!(tap(&mut plan, Thing::Choice(slider, 8)), [Act::Redraw]);
    let at = middle(&plan, Thing::Slider(slider));
    let acts = plan.down(1, at, 0.0, START);
    assert_eq!(acts, [Act::Redraw, Act::Change(Change::Brightness(8, 0.5))]);
    plan.up(1, 10.0);
    // Without it, the other one is left.
    plan.set_screen(News::Gone(8));
    assert!(!has_button(&plan));
    assert_eq!(plan.status.choices(slider)[0].id, 0);
}

#[test]
fn taps_flip_and_swipes_push_the_panel_away() {
    let mut plan = plan();
    let rotation = middle(&plan, Thing::Rotation);
    plan.down(1, rotation, 0.0, START);
    assert_eq!(plan.lit(), Some(Thing::Rotation));
    assert_eq!(plan.up(1, 20.0), [Act::Redraw, Act::Rotation]);

    plan.down(1, rotation, 100.0, START);
    let up = |by: f64| (rotation.0, rotation.1 - by);
    assert_eq!(
        plan.motion(1, up(12.0), 110.0),
        [Act::Redraw, Act::Pull(0.0)]
    );
    assert_eq!(plan.motion(1, up(52.0), 120.0), [Act::Pull(-40.0)]);
    let acts = plan.up(1, 130.0);
    assert!(matches!(acts[..], [Act::LetGo(speed)] if speed < -500.0));
}

#[test]
fn notifications_scroll_open_and_go_aside() {
    let mut plan = plan();
    plan.status.notes = Some((1..=40).map(line).collect());
    let places = plan.places();
    assert!(places.height + ABOVE_AND_BELOW <= 912.0 + NOTE_GAP);
    let (x, y) = middle(&plan, Thing::Note(1));
    plan.down(1, (x, y), 0.0, START);
    plan.motion(1, (x, y - 12.0), 8.0);
    plan.motion(1, (x, y - 110.0), 16.0);
    assert_eq!(plan.scroll.offset(), 100.0);
    plan.up(1, 17.0);
    while plan.coast(Duration::from_millis(16)) {}
    assert!(plan.scroll.offset() > 200.0);
    let above = (x, places.list.y - 2.0);
    assert!(!matches!(plan.at(above), Some(Thing::Note(_))));

    let Some(Thing::Note(id)) = plan.at((x, y)) else {
        panic!("there is nothing");
    };
    plan.down(1, (x, y), 0.0, START);
    assert_eq!(plan.up(1, 5.0)[1], Act::Open(id));
    for (way, goes) in [(50.0, false), (-100.0, true)] {
        plan.down(1, (x, y), 0.0, START);
        plan.motion(1, (x + way / 2.0, y), 5.0);
        plan.motion(1, (x + way, y), 9.0);
        assert_eq!(plan.aside, Some((id, way)));
        assert_eq!(plan.up(1, 9.0).contains(&Act::Dismiss(id)), goes);
    }
}

fn tap(plan: &mut Plan, thing: Thing) -> Vec<Act> {
    plan.down(1, middle(plan, thing), 0.0, START);
    plan.up(1, 9.0)
}

#[test]
fn wifi_shows_if_there_is_any() {
    let mut plan = plan();
    let is_there = |plan: &Plan| {
        let things = plan.places().things;
        things.iter().any(|(thing, _)| *thing == Thing::Wifi)
    };
    assert!(!is_there(&plan));
    plan.status.wifi = Some(Wifi::Off);
    assert!(is_there(&plan));
    assert_eq!(
        tap(&mut plan, Thing::Wifi),
        [Act::Redraw, Act::Change(Change::Wifi)]
    );
}

#[test]
fn bluetooth_shows_if_there_is_any() {
    let mut plan = plan();
    let is_there = |plan: &Plan| {
        let things = plan.places().things;
        things.iter().any(|(thing, _)| *thing == Thing::Bluetooth)
    };
    assert!(!is_there(&plan));
    plan.status.bluetooth = Some(Bluetooth::Off);
    assert!(is_there(&plan));
    assert_eq!(
        tap(&mut plan, Thing::Bluetooth),
        [Act::Redraw, Act::Change(Change::Bluetooth)]
    );
}

#[test]
fn power_profiles_show_if_there_are_any() {
    let mut plan = plan();
    let is_there = |plan: &Plan| {
        let things = plan.places().things;
        things.iter().any(|(thing, _)| *thing == Thing::Profile)
    };
    assert!(!is_there(&plan));
    plan.status.profiles = Some(Profiles {
        all: Vec::new(),
        active: None,
    });
    assert!(is_there(&plan));
    assert_eq!(
        tap(&mut plan, Thing::Profile),
        [Act::Redraw, Act::Change(Change::Profile)]
    );
}

#[test]
fn only_a_long_hold_turns_the_computer_off() {
    let mut plan = plan();
    plan.status.can.power_off = true;
    tap(&mut plan, Thing::PowerMenu);
    assert_eq!(plan.deeds(), [Deed::Lock, Deed::LogOut, Deed::PowerOff]);
    let off = Thing::Deed(Deed::PowerOff);
    assert_eq!(tap(&mut plan, off), [Act::Redraw]);
    let at = middle(&plan, off);
    plan.down(1, at, 0.0, START);
    assert_eq!(plan.deadline(), Some(LONG_HOLD));
    assert_eq!(plan.wait(LONG_HOLD / 2), []);
    assert_eq!(plan.held_for, Some((Deed::PowerOff, 0.5)));
    assert_eq!(
        plan.wait(LONG_HOLD),
        [Act::Redraw, Act::Deed(Deed::PowerOff)]
    );
    assert_eq!(plan.up(1, 950.0), [Act::Redraw]);
    plan.down(1, at, 0.0, START);
    plan.motion(1, (at.0, at.1 - 30.0), 10.0);
    assert_eq!(plan.wait(LONG_HOLD), []);
    plan.up(1, 950.0);

    let acts = tap(&mut plan, Thing::Deed(Deed::Lock));
    assert_eq!(acts, [Act::Redraw, Act::Deed(Deed::Lock)]);
    tap(&mut plan, Thing::Back);
    assert_eq!(plan.page(), Page::Home);
}

#[test]
fn hides_controls_without_backend_support() {
    let mut plan = plan();
    plan.status.can_rotate = false;
    plan.status.can_session = false;
    let things: Vec<_> = plan.places().things.into_iter().map(|(t, _)| t).collect();
    assert!(!things.contains(&Thing::Rotation));
    assert!(!things.contains(&Thing::PowerMenu));
    assert!(plan.deeds().is_empty());

    plan.status.can.power_off = true;
    let things: Vec<_> = plan.places().things.into_iter().map(|(t, _)| t).collect();
    assert!(things.contains(&Thing::PowerMenu));
    assert_eq!(plan.deeds(), [Deed::PowerOff]);
}
