//! What is on the panel, where it goes and what fingers do with it.
//!
//! This is plain arithmetic, so it can be tested on its own. All lengths are in logical
//! pixels.

use std::time::Duration;

use crate::{
    clock::Now,
    map::Rect,
    system::{Change, Levels},
    tray::Item,
};

/// Everything that the panel shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    pub now: Option<Now>,
    pub levels: Levels,
    pub rotation_locked: bool,
    /// There is a keyboard, so the screen stays as it is anyway.
    pub keyboard: bool,
    /// Tray icons of apps that have no window.
    pub running: Vec<Item>,
}

/// Something to touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    Brightness,
    Volume,
    Wifi,
    Bluetooth,
    Rotation,
    /// One of `Status::running`.
    App(usize),
    /// At the lower edge, to push it back up.
    Grip,
}

impl Thing {
    fn is_slider(self) -> bool {
        matches!(self, Self::Brightness | Self::Volume)
    }
}

/// Sizes for fingers, or for the mouse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    pub width: f64,
    pub corner: f64,
    pub pad: f64,
    pub time: u32,
    header: f64,
    pub slider: f64,
    pub toggle: f64,
    gap: f64,
    heading: f64,
    pub app: f64,
    grip: f64,
}

const TOUCH: Sizes = Sizes {
    width: 400.0,
    corner: 32.0,
    pad: 18.0,
    time: 34,
    header: 54.0,
    slider: 48.0,
    toggle: 60.0,
    gap: 10.0,
    heading: 34.0,
    app: 56.0,
    grip: 38.0,
};
const MOUSE: Sizes = Sizes {
    width: 340.0,
    corner: 22.0,
    pad: 14.0,
    time: 28,
    header: 44.0,
    slider: 38.0,
    toggle: 42.0,
    gap: 8.0,
    heading: 28.0,
    app: 44.0,
    grip: 14.0,
};
/// Space at the sides of the screen.
const SIDE: f64 = 10.0;
/// Before a finger does something else than a tap.
const SLOP: f64 = 10.0;
/// A finger that rests this long on an app gets its menu.
const HOLD: Duration = Duration::from_millis(450);
/// The speed at the end is measured over this many milliseconds.
const TRAIL: f64 = 80.0;

/// Where everything goes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Places {
    pub height: f64,
    pub header: Rect,
    pub things: Vec<(Thing, Rect)>,
    /// The heading of the apps without a window.
    pub running: Option<Rect>,
}

/// What a finger does.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Redraw,
    Change(Change),
    Rotation,
    Activate(String),
    /// Open the menu of an app, for the icon at this place.
    Menu(String, Rect),
    /// The panel follows, this far from where it was.
    Pull(f64),
    /// Let go, at this speed in pixels per second.
    LetGo(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    Slider(Thing),
    /// On something, or beside everything, since then.
    Tap(Option<Thing>, Duration),
    Pull,
    /// Whatever it was is over.
    Nothing,
}

#[derive(Debug, Clone)]
struct Finger {
    id: i32,
    start: (f64, f64),
    grab: Grab,
    /// Recent heights with their times.
    trail: Vec<(f64, f64)>,
}

/// The panel without its surface.
#[derive(Debug, Default)]
pub struct Plan {
    pub status: Status,
    /// It is at the clock, for the mouse.
    pub is_corner: bool,
    /// The width of the screen.
    screen: f64,
    finger: Option<Finger>,
    /// What the mouse is on.
    pub pointed: Option<Thing>,
}

impl Plan {
    pub fn new(status: Status, is_corner: bool, screen: f64) -> Self {
        Self {
            status,
            is_corner,
            screen,
            ..Self::default()
        }
    }

    pub fn sizes(&self) -> Sizes {
        if self.is_corner {
            MOUSE
        } else {
            TOUCH
        }
    }

    pub fn width(&self) -> f64 {
        let most = (self.screen - 2.0 * SIDE).max(200.0);
        self.sizes().width.min(most)
    }

    /// The left end for a panel that comes down under a finger at `x`.
    pub fn left(&self, x: f64) -> f64 {
        let most = (self.screen - self.width() - SIDE).max(SIDE);
        (x - self.width() / 2.0).clamp(SIDE, most)
    }

    pub fn places(&self) -> Places {
        let sizes = self.sizes();
        let (left, room) = (sizes.pad, self.width() - 2.0 * sizes.pad);
        let mut places = Places {
            header: Rect {
                x: left,
                y: sizes.pad,
                w: room,
                h: sizes.header,
            },
            ..Places::default()
        };
        let mut y = sizes.pad + sizes.header;
        let levels = &self.status.levels;
        for (thing, level) in [
            (Thing::Brightness, levels.brightness),
            (Thing::Volume, levels.volume),
        ] {
            if level.is_some() {
                let place = Rect {
                    x: left,
                    y,
                    w: room,
                    h: sizes.slider,
                };
                places.things.push((thing, place));
                y += sizes.slider + sizes.gap;
            }
        }
        let toggles = [
            (Thing::Wifi, levels.wifi.is_some()),
            (Thing::Bluetooth, levels.bluetooth.is_some()),
            (Thing::Rotation, !self.status.keyboard),
        ];
        let toggles = toggles.into_iter().filter(|(_, is_there)| *is_there);
        let toggles: Vec<Thing> = toggles.map(|(thing, _)| thing).collect();
        for pair in toggles.chunks(2) {
            let count = pair.len() as f64;
            let w = (room - (count - 1.0) * sizes.gap) / count;
            for (index, thing) in pair.iter().enumerate() {
                let place = Rect {
                    x: left + index as f64 * (w + sizes.gap),
                    y,
                    w,
                    h: sizes.toggle,
                };
                places.things.push((*thing, place));
            }
            y += sizes.toggle + sizes.gap;
        }
        if !self.status.running.is_empty() {
            places.running = Some(Rect {
                x: left,
                y,
                w: room,
                h: sizes.heading,
            });
            y += sizes.heading;
            let step = sizes.app + sizes.gap;
            let in_row = ((room + sizes.gap) / step).floor().max(1.0) as usize;
            for index in 0..self.status.running.len() {
                let (row, column) = (index / in_row, index % in_row);
                let place = Rect {
                    x: left + column as f64 * step,
                    y: y + row as f64 * step,
                    w: sizes.app,
                    h: sizes.app,
                };
                places.things.push((Thing::App(index), place));
            }
            y += self.status.running.len().div_ceil(in_row) as f64 * step;
        }
        y -= sizes.gap;
        if !self.is_corner {
            let place = Rect {
                x: 0.0,
                y,
                w: self.width(),
                h: sizes.grip,
            };
            places.things.push((Thing::Grip, place));
        }
        places.height = y + sizes.grip;
        places
    }

    fn at(&self, pos: (f64, f64)) -> Option<Thing> {
        let places = self.places().things;
        let hit = places.into_iter().find(|(_, place)| place.contains(pos));
        hit.map(|(thing, _)| thing)
    }

    /// What is under a finger or the mouse.
    pub fn lit(&self) -> Option<Thing> {
        match self.finger.as_ref().map(|finger| finger.grab) {
            Some(Grab::Tap(thing, _)) => thing,
            Some(_) => None,
            None => self.pointed,
        }
    }

    /// New levels, except for a slider that a finger is on.
    pub fn set_levels(&mut self, levels: Levels) {
        let before = self.status.levels;
        self.status.levels = levels;
        let grab = self.finger.as_ref().map(|finger| finger.grab);
        let levels = &mut self.status.levels;
        match grab {
            Some(Grab::Slider(Thing::Brightness)) => levels.brightness = before.brightness,
            Some(Grab::Slider(_)) => levels.volume = before.volume,
            _ => {}
        }
    }

    fn slide(&mut self, thing: Thing, x: f64) -> Vec<Act> {
        let places = self.places().things;
        let Some((_, place)) = places.iter().find(|(known, _)| *known == thing) else {
            return Vec::new();
        };
        let level = ((x - place.x) / place.w).clamp(0.0, 1.0);
        let levels = &mut self.status.levels;
        let change = if thing == Thing::Brightness {
            levels.brightness = Some(level);
            Change::Brightness(level)
        } else {
            levels.volume = Some(level);
            Change::Volume(level)
        };
        vec![Act::Redraw, Act::Change(change)]
    }

    pub fn down(&mut self, id: i32, pos: (f64, f64), at: f64, now: Duration) -> Vec<Act> {
        if self.finger.is_some() {
            return Vec::new();
        }
        let thing = self.at(pos);
        let slider = thing.filter(|thing| thing.is_slider());
        self.finger = Some(Finger {
            id,
            start: pos,
            grab: slider.map_or(Grab::Tap(thing, now), Grab::Slider),
            trail: vec![(at, pos.1)],
        });
        match slider {
            Some(thing) => self.slide(thing, pos.0),
            None => vec![Act::Redraw],
        }
    }

    pub fn motion(&mut self, id: i32, pos: (f64, f64), at: f64) -> Vec<Act> {
        let is_corner = self.is_corner;
        let Some(finger) = self.finger.as_mut().filter(|finger| finger.id == id) else {
            return Vec::new();
        };
        finger.trail.retain(|(time, _)| at - time <= TRAIL);
        finger.trail.push((at, pos.1));
        let way = (pos.0 - finger.start.0, pos.1 - finger.start.1);
        match finger.grab {
            Grab::Slider(thing) => self.slide(thing, pos.0),
            Grab::Tap(..) if way.0.hypot(way.1) > SLOP => {
                if is_corner || way.0.abs() > way.1.abs() {
                    finger.grab = Grab::Nothing;
                    return vec![Act::Redraw];
                }
                finger.grab = Grab::Pull;
                finger.start = pos;
                vec![Act::Redraw, Act::Pull(0.0)]
            }
            Grab::Pull => vec![Act::Pull(way.1)],
            _ => Vec::new(),
        }
    }

    pub fn up(&mut self, id: i32, at: f64) -> Vec<Act> {
        let Some(finger) = self.finger.take_if(|finger| finger.id == id) else {
            return Vec::new();
        };
        match finger.grab {
            Grab::Tap(Some(thing), _) => self.tap(thing),
            Grab::Pull => {
                let mut trail = finger.trail.iter().filter(|(time, _)| at - time <= TRAIL);
                let speed = match (trail.clone().next(), trail.next_back()) {
                    (Some(first), Some(last)) if at > first.0 => {
                        (last.1 - first.1) / (at - first.0) * 1000.0
                    }
                    _ => 0.0,
                };
                vec![Act::LetGo(speed)]
            }
            _ => vec![Act::Redraw],
        }
    }

    pub fn cancel(&mut self) -> Vec<Act> {
        match self.finger.take().map(|finger| finger.grab) {
            Some(Grab::Pull) => vec![Act::LetGo(0.0)],
            Some(_) => vec![Act::Redraw],
            None => Vec::new(),
        }
    }

    fn tap(&mut self, thing: Thing) -> Vec<Act> {
        let levels = &mut self.status.levels;
        let mut flip = |which: fn(&mut Levels) -> &mut Option<bool>| {
            let on = which(levels);
            *on = on.map(|on| !on);
            on.unwrap_or_default()
        };
        let act = match thing {
            Thing::Wifi => Act::Change(Change::Wifi(flip(|levels| &mut levels.wifi))),
            Thing::Bluetooth => {
                Act::Change(Change::Bluetooth(flip(|levels| &mut levels.bluetooth)))
            }
            Thing::Rotation => Act::Rotation,
            Thing::App(index) => match self.status.running.get(index) {
                Some(item) => Act::Activate(item.key.clone()),
                None => return Vec::new(),
            },
            Thing::Brightness | Thing::Volume | Thing::Grip => return vec![Act::Redraw],
        };
        vec![Act::Redraw, act]
    }

    fn menu_at(&self, thing: Option<Thing>) -> Option<Act> {
        let Some(Thing::App(index)) = thing else {
            return None;
        };
        let item = self.status.running.get(index)?;
        let places = self.places().things;
        let (_, place) = places.iter().find(|(known, _)| Some(*known) == thing)?;
        let act = Act::Menu(item.key.clone(), *place);
        item.has_menu.then_some(act)
    }

    /// When a finger that stays where it is opens a menu.
    pub fn deadline(&self) -> Option<Duration> {
        match self.finger.as_ref()?.grab {
            Grab::Tap(thing, since) => self.menu_at(thing).map(|_| since + HOLD),
            _ => None,
        }
    }

    pub fn wait(&mut self, now: Duration) -> Vec<Act> {
        if self.deadline().is_none_or(|time| now < time) {
            return Vec::new();
        }
        let menu = self.menu_at(self.lit());
        if let Some(finger) = &mut self.finger {
            finger.grab = Grab::Nothing;
        }
        menu.into_iter().chain([Act::Redraw]).collect()
    }

    /// The other button of the mouse.
    pub fn second_button(&self) -> Vec<Act> {
        self.menu_at(self.pointed).into_iter().collect()
    }

    pub fn point(&mut self, pos: Option<(f64, f64)>) -> Vec<Act> {
        let pointed = pos.and_then(|pos| self.at(pos));
        let is_new = std::mem::replace(&mut self.pointed, pointed) != pointed;
        is_new.then_some(Act::Redraw).into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Plan {
        let app = |key: &str| {
            let mut item = Item::default();
            (item.key, item.has_menu) = (key.into(), key == "b");
            item
        };
        let status = Status {
            levels: Levels {
                brightness: Some(0.5),
                volume: Some(0.5),
                wifi: Some(true),
                bluetooth: Some(false),
            },
            running: vec![app("a"), app("b")],
            ..Status::default()
        };
        Plan::new(status, false, 1368.0)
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
            for is_corner in [false, true] {
                let mut plan = plan();
                (plan.screen, plan.is_corner) = (screen, is_corner);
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
        let few = Plan::new(Status::default(), false, 1368.0).places();
        let things: Vec<_> = few.things.iter().map(|(thing, _)| *thing).collect();
        assert_eq!(things, [Thing::Rotation, Thing::Grip]);
        assert_eq!(few.running, None);
    }

    #[test]
    fn sliders_follow_the_finger_and_nothing_else() {
        let mut plan = plan();
        let (_, y) = middle(&plan, Thing::Volume);
        plan.down(1, (18.0, y), 0.0, START);
        assert_eq!(plan.status.levels.volume, Some(0.0));
        let acts = plan.motion(1, (400.0, y - 90.0), 10.0);
        assert_eq!(acts[1], Act::Change(Change::Volume(1.0)));
        // What the sound system says comes late.
        plan.set_levels(Levels {
            volume: Some(0.2),
            ..Levels::default()
        });
        assert_eq!(plan.status.levels.volume, Some(1.0));
        assert_eq!(plan.up(1, 20.0), [Act::Redraw]);
    }

    #[test]
    fn taps_flip_and_swipes_push_the_panel_away() {
        let mut plan = plan();
        let wifi = middle(&plan, Thing::Wifi);
        plan.down(1, wifi, 0.0, START);
        assert_eq!(plan.lit(), Some(Thing::Wifi));
        let acts = plan.up(1, 20.0);
        assert_eq!(acts, [Act::Redraw, Act::Change(Change::Wifi(false))]);

        plan.down(1, wifi, 100.0, START);
        let up = |by: f64| (wifi.0, wifi.1 - by);
        assert_eq!(
            plan.motion(1, up(12.0), 110.0),
            [Act::Redraw, Act::Pull(0.0)]
        );
        assert_eq!(plan.motion(1, up(52.0), 120.0), [Act::Pull(-40.0)]);
        let acts = plan.up(1, 130.0);
        assert!(matches!(acts[..], [Act::LetGo(speed)] if speed < -500.0));
        assert_eq!(plan.status.levels.wifi, Some(false));
    }

    #[test]
    fn apps_open_by_a_tap_and_their_menus_by_holding() {
        let mut plan = plan();
        let a = middle(&plan, Thing::App(0));
        plan.down(1, a, 0.0, START);
        assert_eq!(plan.deadline(), None);
        assert_eq!(plan.up(1, 9.0)[1], Act::Activate("a".into()));
        let b = middle(&plan, Thing::App(1));
        plan.down(1, b, 0.0, START);
        let time = plan.deadline().unwrap();
        assert!(plan.wait(START).is_empty());
        assert!(matches!(&plan.wait(time)[0], Act::Menu(key, _) if key == "b"));
        assert_eq!(plan.up(1, 900.0), [Act::Redraw]);
    }
}
