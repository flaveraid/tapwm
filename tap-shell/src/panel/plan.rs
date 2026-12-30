//! What is on the panel, where it goes and what fingers do with it.
//!
//! This is plain arithmetic, so it can be tested on its own. All lengths are in logical
//! pixels.

use std::{rc::Rc, time::Duration};

use tap_gesture::{duration_from_millis, Axis, Momentum, VelocityTracker, SLOP};

use crate::{
    backend::ShowKeys,
    clock::Now,
    map::Rect,
    notices::Note,
    system::{Change, Levels},
    tray::{Item, Turn},
};

/// A notification in the list.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    pub note: Rc<Note>,
    pub age: String,
}

/// What the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Home,
    Power,
}

/// Everything that the panel shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    pub now: Option<Now>,
    pub levels: Levels,
    pub rotation_locked: bool,
    /// When the on-screen keyboard comes up by itself. `None` if there is none.
    pub show_keys: Option<ShowKeys>,
    /// There is a keyboard, so the screen stays as it is anyway.
    pub keyboard: bool,
    /// Tray icons of apps that have no window.
    pub running: Vec<Item>,
    /// The newest first. `None` if they go to another program.
    pub notes: Option<Vec<Line>>,
    /// Do not disturb.
    pub is_quiet: bool,
    /// tapwm supports toggling rotation lock.
    pub can_rotate: bool,
    /// tapwm supports locking the screen and logging out.
    pub can_session: bool,
}

/// What the page behind the power button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    Lock,
    Sleep,
    LogOut,
    Reboot,
    PowerOff,
}

impl Deed {
    /// These end what is open, so a tap is not enough.
    pub fn takes_a_hold(self) -> bool {
        matches!(self, Self::LogOut | Self::Reboot | Self::PowerOff)
    }
}

/// Something to touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    PowerMenu,
    Brightness,
    Volume,
    Input,
    Rotation,
    /// Whether the on-screen keyboard comes up by itself.
    ShowKeys,
    Quiet,
    /// To the next power profile.
    Profile,
    /// One of `Status::running`.
    App(usize),
    /// A notification, by its number.
    Note(u32),
    /// All of them.
    Clear,
    /// At the lower edge, to push it back up.
    Grip,
    /// Back to the main panel page.
    Back,
    Deed(Deed),
}

impl Thing {
    fn is_slider(self) -> bool {
        matches!(self, Self::Brightness | Self::Volume | Self::Input)
    }

    fn is_in_list(self) -> bool {
        matches!(self, Self::Note(_))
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
    round: f64,
    title: f64,
    pub slider: f64,
    pub toggle: f64,
    gap: f64,
    heading: f64,
    pub app: f64,
    note: f64,
    row: f64,
    grip: f64,
}

const TOUCH: Sizes = Sizes {
    width: 450.0,
    corner: 32.0,
    pad: 18.0,
    time: 34,
    header: 68.0,
    round: 46.0,
    title: 54.0,
    slider: 48.0,
    toggle: 60.0,
    gap: 10.0,
    heading: 34.0,
    app: 56.0,
    note: 66.0,
    row: 56.0,
    grip: 38.0,
};
const MOUSE: Sizes = Sizes {
    width: 390.0,
    corner: 22.0,
    pad: 14.0,
    time: 28,
    header: 56.0,
    round: 36.0,
    title: 44.0,
    slider: 38.0,
    toggle: 42.0,
    gap: 8.0,
    heading: 28.0,
    app: 44.0,
    note: 60.0,
    row: 44.0,
    grip: 14.0,
};

const SIDE: f64 = 10.0;
const BACK: f64 = 44.0;
const HOLD: Duration = tap_gesture::HOLD_CONTEXT;
const LONG_HOLD: Duration = tap_gesture::HOLD_DESTRUCTIVE;
const STEP: f64 = 15.0;
const NOTE_GAP: f64 = 6.0;
const ABOVE_AND_BELOW: f64 = 70.0;
const FAR: f64 = 90.0;
const FRICTION: f64 = 4.0;

/// Where everything goes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Places {
    pub height: f64,
    pub header: Rect,
    pub things: Vec<(Thing, Rect)>,
    pub running: Option<Rect>,
    pub notes: Option<Rect>,
    /// What shows of the notifications list below its heading. The rest is cut off.
    pub list: Rect,
    whole: f64,
    /// Non-empty on the power page.
    pub title: Rect,
}

/// What a finger does.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Redraw,
    Change(Change),
    Deed(Deed),
    Rotation,
    ShowKeys,
    Activate(String, Rect),
    ActivateOther(String),
    Turn(String, Turn),
    Menu(String, Rect),
    Pull(f64),
    Quiet,
    Open(u32),
    Dismiss(u32),
    Clear,
    LetGo(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    Slider(Thing),
    Tap(Option<Thing>, Duration),
    Hold(Deed, Duration),
    Pull,
    Scroll(f64),
    Swipe(u32),
    Nothing,
}

#[derive(Debug, Clone)]
struct Finger {
    id: i32,
    start: (f64, f64),
    grab: Grab,
    trail: VelocityTracker,
}

/// Where the panel is.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Place {
    #[default]
    Top,
    Corner {
        is_dense: bool,
    },
}

/// The panel without its surface.
#[derive(Debug, Default)]
pub struct Plan {
    pub status: Status,
    pub place: Place,
    screen: (f64, f64),
    scroll: f64,
    speed: Momentum,
    pub aside: Option<(u32, f64)>,
    finger: Option<Finger>,
    pub held_for: Option<(Deed, f64)>,
    pub pointed: Option<Thing>,
    turned: (f64, f64),
    opened: Page,
}

impl Plan {
    pub fn new(status: Status, place: Place, screen: (f64, f64)) -> Self {
        Self {
            status,
            place,
            screen,
            speed: Momentum::new(FRICTION),
            ..Self::default()
        }
    }

    pub fn sizes(&self) -> Sizes {
        match self.place {
            Place::Top => TOUCH,
            Place::Corner { is_dense: true } => MOUSE,
            Place::Corner { is_dense: false } => Sizes {
                grip: TOUCH.pad,
                ..TOUCH
            },
        }
    }

    pub fn page(&self) -> Page {
        self.opened
    }

    pub fn open(&mut self, page: Page) {
        self.opened = page;
        self.scroll = 0.0;
        self.speed.stop();
        self.pointed = None;
    }

    pub fn is_corner(&self) -> bool {
        self.place != Place::Top
    }

    pub fn is_dense(&self) -> bool {
        self.place == Place::Corner { is_dense: true }
    }

    pub fn width(&self) -> f64 {
        let most = (self.screen.0 - 2.0 * SIDE).max(200.0);
        self.sizes().width.min(most)
    }

    pub fn left(&self, x: f64) -> f64 {
        let most = (self.screen.0 - self.width() - SIDE).max(SIDE);
        (x - self.width() / 2.0).clamp(SIDE, most)
    }

    pub fn places(&self) -> Places {
        match self.opened {
            Page::Home => self.home(),
            Page::Power => self.power(),
        }
    }

    pub fn deeds(&self) -> Vec<Deed> {
        let can = self.status.levels.can;
        let all = [
            (Deed::Lock, self.status.can_session),
            (Deed::Sleep, can.sleep),
            (Deed::LogOut, self.status.can_session),
            (Deed::Reboot, can.reboot),
            (Deed::PowerOff, can.power_off),
        ];
        all.into_iter()
            .filter(|(_, allowed)| *allowed)
            .map(|(deed, _)| deed)
            .collect()
    }

    fn home(&self) -> Places {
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
        if !self.deeds().is_empty() {
            let power = Rect {
                x: left + room - sizes.round,
                y: sizes.pad - 2.0,
                w: sizes.round,
                h: sizes.round,
            };
            places.things.push((Thing::PowerMenu, power));
            places.header.w = power.x - sizes.gap - left;
        }
        let mut y = sizes.pad + sizes.header;
        let levels = &self.status.levels;
        for (thing, level) in [
            (Thing::Brightness, levels.brightness),
            (Thing::Volume, levels.volume),
            (Thing::Input, levels.input),
        ] {
            if level.is_some() {
                places.things.push((
                    thing,
                    Rect {
                        x: left,
                        y,
                        w: room,
                        h: sizes.slider,
                    },
                ));
                y += sizes.slider + sizes.gap;
            }
        }
        let toggles = [
            (Thing::Quiet, self.status.notes.is_some()),
            (
                Thing::Rotation,
                !self.status.keyboard && self.status.can_rotate,
            ),
            (
                Thing::ShowKeys,
                !self.status.keyboard && self.status.show_keys.is_some(),
            ),
            (Thing::Profile, levels.profiles.is_some()),
        ];
        let toggles: Vec<Thing> = toggles
            .into_iter()
            .filter(|(_, is_there)| *is_there)
            .map(|(thing, _)| thing)
            .collect();
        for pair in toggles.chunks(2) {
            let count = pair.len() as f64;
            let w = (room - (count - 1.0) * sizes.gap) / count;
            for (index, thing) in pair.iter().enumerate() {
                places.things.push((
                    *thing,
                    Rect {
                        x: left + index as f64 * (w + sizes.gap),
                        y,
                        w,
                        h: sizes.toggle,
                    },
                ));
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
                places.things.push((
                    Thing::App(index),
                    Rect {
                        x: left + column as f64 * step,
                        y: y + row as f64 * step,
                        w: sizes.app,
                        h: sizes.app,
                    },
                ));
            }
            y += self.status.running.len().div_ceil(in_row) as f64 * step;
        }
        if let Some(notes) = &self.status.notes {
            places.notes = Some(Rect {
                x: left,
                y,
                w: room,
                h: sizes.heading,
            });
            if !notes.is_empty() {
                let w = 84.0;
                places.things.push((
                    Thing::Clear,
                    Rect {
                        x: left + room - w,
                        y: y + 1.0,
                        w,
                        h: sizes.heading - 4.0,
                    },
                ));
            }
            y += sizes.heading;
            let step = sizes.note + NOTE_GAP;
            let whole = notes.len() as f64 * step;
            let most = self.screen.1 - ABOVE_AND_BELOW - sizes.grip - y;
            let shown = whole.min(most.max(2.0 * step));
            places.whole = whole;
            places.list = Rect {
                x: left,
                y,
                w: room,
                h: shown,
            };
            let scroll = self.scroll.clamp(0.0, whole - shown);
            for (index, line) in notes.iter().enumerate() {
                let top = y + index as f64 * step - scroll;
                if top + step > y && top < y + shown {
                    places.things.push((
                        Thing::Note(line.note.id),
                        Rect {
                            x: left,
                            y: top,
                            w: room,
                            h: sizes.note,
                        },
                    ));
                }
            }
            y += shown;
            y += if notes.is_empty() {
                0.0
            } else {
                sizes.gap - NOTE_GAP
            };
        }
        y -= sizes.gap;
        if !self.is_corner() {
            places.things.push((
                Thing::Grip,
                Rect {
                    x: 0.0,
                    y,
                    w: self.width(),
                    h: sizes.grip,
                },
            ));
        }
        places.height = y + sizes.grip;
        places
    }

    fn power(&self) -> Places {
        let sizes = self.sizes();
        let (left, room) = (sizes.pad, self.width() - 2.0 * sizes.pad);
        let header = Rect {
            x: left,
            y: sizes.pad,
            w: room,
            h: sizes.title - sizes.gap,
        };
        let mut places = Places {
            title: Rect {
                x: left + BACK + 4.0,
                w: room - BACK - 4.0,
                ..header
            },
            ..Places::default()
        };
        places
            .things
            .push((Thing::Back, Rect { w: BACK, ..header }));
        let mut y = sizes.pad + sizes.title;
        for deed in self.deeds() {
            places.things.push((
                Thing::Deed(deed),
                Rect {
                    x: left,
                    y,
                    w: room,
                    h: sizes.row,
                },
            ));
            y += sizes.row;
        }
        if !self.is_corner() {
            places.things.push((
                Thing::Grip,
                Rect {
                    x: 0.0,
                    y,
                    w: self.width(),
                    h: sizes.grip,
                },
            ));
        }
        places.height = y + sizes.grip;
        places
    }

    fn at(&self, pos: (f64, f64)) -> Option<Thing> {
        let places = self.places();
        let in_list = places.list.contains(pos);
        places
            .things
            .into_iter()
            .find(|(thing, place)| (in_list || !thing.is_in_list()) && place.contains(pos))
            .map(|(thing, _)| thing)
    }

    pub fn lit(&self) -> Option<Thing> {
        match self.finger.as_ref().map(|finger| finger.grab) {
            Some(Grab::Tap(thing, _)) => thing,
            Some(Grab::Hold(deed, _)) => Some(Thing::Deed(deed)),
            Some(_) => None,
            None => self.pointed,
        }
    }

    /// New levels, except for a slider that a finger is on.
    pub fn set_levels(&mut self, levels: Levels) {
        let before = std::mem::replace(&mut self.status.levels, levels);
        let grab = self.finger.as_ref().map(|finger| finger.grab);
        let levels = &mut self.status.levels;
        match grab {
            Some(Grab::Slider(Thing::Brightness)) => levels.brightness = before.brightness,
            Some(Grab::Slider(Thing::Input)) => levels.input = before.input,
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
        let change = match thing {
            Thing::Brightness => {
                self.status.levels.brightness = Some(level);
                Change::Brightness(level)
            }
            Thing::Input => {
                self.status.levels.input = Some(level);
                Change::Input(level)
            }
            _ => {
                self.status.levels.volume = Some(level);
                Change::Volume(level)
            }
        };
        vec![Act::Redraw, Act::Change(change)]
    }

    fn next_profile(&mut self) -> Vec<Act> {
        let next = self.status.levels.profiles.as_mut().and_then(|profiles| {
            profiles.active = profiles.next();
            profiles.active
        });
        let change = next.map(|profile| Act::Change(Change::Profile(profile)));
        [Act::Redraw].into_iter().chain(change).collect()
    }

    pub fn down(&mut self, id: i32, pos: (f64, f64), at: f64, now: Duration) -> Vec<Act> {
        if self.finger.is_some() {
            return Vec::new();
        }
        // On a list that still moves, a finger only stops it.
        let stops = self.speed.stop() != 0.0;
        let thing = self.at(pos).filter(|thing| !(stops && thing.is_in_list()));
        let slider = thing.filter(|thing| thing.is_slider());
        let mut trail = VelocityTracker::new();
        trail.push(duration_from_millis(at), pos.1);
        self.finger = Some(Finger {
            id,
            start: pos,
            grab: match thing {
                Some(slider) if slider.is_slider() => Grab::Slider(slider),
                Some(Thing::Deed(deed)) if deed.takes_a_hold() => Grab::Hold(deed, now),
                thing => Grab::Tap(thing, now),
            },
            trail,
        });
        match slider {
            Some(thing) => self.slide(thing, pos.0),
            None => vec![Act::Redraw],
        }
    }

    pub fn motion(&mut self, id: i32, pos: (f64, f64), at: f64) -> Vec<Act> {
        let is_corner = self.is_corner();
        let places = self.places();
        let most = (places.whole - places.list.h).max(0.0);
        let scroll = self.scroll.clamp(0.0, most);
        let Some(finger) = self.finger.as_mut().filter(|finger| finger.id == id) else {
            return Vec::new();
        };
        finger.trail.push(duration_from_millis(at), pos.1);
        let way = (pos.0 - finger.start.0, pos.1 - finger.start.1);
        if let Grab::Hold(_, since) = finger.grab {
            if way.0.hypot(way.1) <= SLOP {
                return Vec::new();
            }
            finger.grab = Grab::Tap(None, since);
            self.held_for = None;
        }
        match finger.grab {
            Grab::Slider(thing) => self.slide(thing, pos.0),
            Grab::Tap(Some(Thing::Note(id)), _) if way.0.abs() > SLOP.max(way.1.abs()) => {
                finger.grab = Grab::Swipe(id);
                vec![Act::Redraw]
            }
            Grab::Tap(thing, _)
                if way.1.abs() > SLOP
                    && most > 0.0
                    && places.list.contains(finger.start)
                    && thing.is_none_or(Thing::is_in_list) =>
            {
                finger.start.1 += SLOP.copysign(way.1);
                finger.grab = Grab::Scroll(scroll);
                self.scroll = (scroll - (pos.1 - finger.start.1)).clamp(0.0, most);
                vec![Act::Redraw]
            }
            Grab::Scroll(from) => {
                self.scroll = (from - way.1).clamp(0.0, most);
                vec![Act::Redraw]
            }
            Grab::Swipe(id) => {
                self.aside = Some((id, way.0));
                vec![Act::Redraw]
            }
            Grab::Tap(..) if way.0.hypot(way.1) > SLOP => {
                if is_corner || Axis::from_delta(way.0, way.1) == Axis::Horizontal {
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
        self.held_for = None;
        match finger.grab {
            Grab::Tap(Some(thing), _) => self.tap(thing),
            Grab::Swipe(id) => {
                let far = self.aside.take().is_some_and(|(_, way)| way.abs() > FAR);
                let gone = far.then_some(Act::Dismiss(id));
                [Act::Redraw].into_iter().chain(gone).collect()
            }
            Grab::Pull | Grab::Scroll(_) => {
                let speed = finger.trail.velocity(duration_from_millis(at));
                if let Grab::Scroll(_) = finger.grab {
                    self.speed.speed = -speed;
                    return vec![Act::Redraw];
                }
                vec![Act::LetGo(speed)]
            }
            _ => vec![Act::Redraw],
        }
    }

    pub fn cancel(&mut self) -> Vec<Act> {
        (self.aside, self.held_for) = (None, None);
        let finger = self.finger.take();
        match finger.map(|finger| finger.grab) {
            Some(Grab::Pull) => vec![Act::LetGo(0.0)],
            Some(_) => vec![Act::Redraw],
            None => Vec::new(),
        }
    }

    fn tap(&mut self, thing: Thing) -> Vec<Act> {
        if let Thing::App(index) = thing {
            let item = self.status.running.get(index);
            if item.is_some_and(Item::is_only_menu) {
                let menu = self.menu_at(Some(thing));
                return [Act::Redraw].into_iter().chain(menu).collect();
            }
        }
        if let Some((item, place)) = self.app(Some(thing)) {
            return vec![Act::Redraw, Act::Activate(item.key.clone(), place)];
        }
        let act = match thing {
            Thing::PowerMenu => {
                self.open(Page::Power);
                return vec![Act::Redraw];
            }
            Thing::Back => {
                self.open(Page::Home);
                return vec![Act::Redraw];
            }
            Thing::Rotation => Act::Rotation,
            Thing::ShowKeys => Act::ShowKeys,
            Thing::Quiet => Act::Quiet,
            Thing::Note(id) => Act::Open(id),
            Thing::Clear => Act::Clear,
            Thing::Deed(deed) if !deed.takes_a_hold() => Act::Deed(deed),
            Thing::Profile => return self.next_profile(),
            Thing::Brightness
            | Thing::Volume
            | Thing::Input
            | Thing::Grip
            | Thing::App(_)
            | Thing::Deed(_) => return vec![Act::Redraw],
        };
        vec![Act::Redraw, act]
    }

    fn app(&self, thing: Option<Thing>) -> Option<(&Item, Rect)> {
        let Some(Thing::App(index)) = thing else {
            return None;
        };
        let item = self.status.running.get(index)?;
        let places = self.places().things;
        let (_, place) = places.iter().find(|(known, _)| Some(*known) == thing)?;
        Some((item, *place))
    }

    fn menu_at(&self, thing: Option<Thing>) -> Option<Act> {
        let (item, place) = self.app(thing)?;
        Some(Act::Menu(item.key.clone(), place))
    }

    pub fn deadline(&self) -> Option<Duration> {
        match self.finger.as_ref()?.grab {
            Grab::Tap(thing, since) => self.menu_at(thing).map(|_| since + HOLD),
            Grab::Hold(_, since) => Some(since + LONG_HOLD),
            _ => None,
        }
    }

    pub fn wait(&mut self, now: Duration) -> Vec<Act> {
        if let Some(Grab::Hold(deed, since)) = self.finger.as_ref().map(|finger| finger.grab) {
            let part = now.saturating_sub(since).as_secs_f64() / LONG_HOLD.as_secs_f64();
            if part < 1.0 {
                self.held_for = Some((deed, part));
                return Vec::new();
            }
            self.held_for = None;
            if let Some(finger) = &mut self.finger {
                finger.grab = Grab::Nothing;
            }
            return vec![Act::Redraw, Act::Deed(deed)];
        }
        if self.deadline().is_none_or(|time| now < time) {
            return Vec::new();
        }
        let menu = self.menu_at(self.lit());
        if let Some(finger) = &mut self.finger {
            finger.grab = Grab::Nothing;
        }
        menu.into_iter().chain([Act::Redraw]).collect()
    }

    pub fn coast(&mut self, passed: Duration) -> bool {
        if !self.speed.is_moving() {
            return false;
        }
        let places = self.places();
        let most = (places.whole - places.list.h).max(0.0);
        self.scroll = self.speed.step(self.scroll, most, passed);
        true
    }

    pub fn wheel(&mut self, way: f64, is_sideways: bool) -> Vec<Act> {
        if let Some((item, _)) = self.app(self.pointed) {
            let key = item.key.clone();
            let turned = if is_sideways {
                &mut self.turned.0
            } else {
                &mut self.turned.1
            };
            *turned += way / STEP;
            let steps = turned.trunc();
            *turned -= steps;
            let turn = Turn {
                steps: steps as i32,
                is_sideways,
            };
            return (turn.steps != 0)
                .then_some(Act::Turn(key, turn))
                .into_iter()
                .collect();
        }
        let places = self.places();
        let most = (places.whole - places.list.h).max(0.0);
        let to = (self.scroll.clamp(0.0, most) + 3.0 * way).clamp(0.0, most);
        let is_new = std::mem::replace(&mut self.scroll, to) != to;
        is_new.then_some(Act::Redraw).into_iter().collect()
    }

    pub fn middle_button(&self) -> Vec<Act> {
        self.app(self.pointed)
            .map(|(item, _)| Act::ActivateOther(item.key.clone()))
            .into_iter()
            .collect()
    }

    pub fn second_button(&self) -> Vec<Act> {
        if let Some(Thing::Note(id)) = self.pointed {
            return vec![Act::Dismiss(id)];
        }
        self.menu_at(self.pointed).into_iter().collect()
    }

    pub fn point(&mut self, pos: Option<(f64, f64)>) -> Vec<Act> {
        let pointed = pos.and_then(|pos| self.at(pos));
        let is_new = std::mem::replace(&mut self.pointed, pointed) != pointed;
        if is_new {
            self.turned = (0.0, 0.0);
        }
        is_new.then_some(Act::Redraw).into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                ..Levels::default()
            },
            running: vec![app("a"), app("b")],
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
        assert_eq!(few.running, None);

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
        let (_, y) = middle(&plan, Thing::Volume);
        plan.down(1, (18.0, y), 0.0, START);
        assert_eq!(plan.status.levels.volume, Some(0.0));
        let acts = plan.motion(1, (450.0, y - 90.0), 10.0);
        assert_eq!(acts[1], Act::Change(Change::Volume(1.0)));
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
    fn apps_open_by_a_tap_and_their_menus_by_holding() {
        let mut plan = plan();
        let a = middle(&plan, Thing::App(0));
        plan.down(1, a, 0.0, START);
        let acts = plan.up(1, 9.0);
        assert!(matches!(&acts[1], Act::Activate(key, _) if key == "a"));
        let b = middle(&plan, Thing::App(1));
        plan.down(1, b, 0.0, START);
        let time = plan.deadline().unwrap();
        assert!(plan.wait(START).is_empty());
        assert!(matches!(&plan.wait(time)[0], Act::Menu(key, _) if key == "b"));
        assert_eq!(plan.up(1, 900.0), [Act::Redraw]);
    }

    #[test]
    fn the_wheel_on_an_app_is_for_that_app() {
        let mut plan = plan();
        plan.status.notes = Some((1..=40).map(line).collect());
        let turn = |key: &str, steps, is_sideways| {
            let turn = Turn { steps, is_sideways };
            vec![Act::Turn(key.into(), turn)]
        };
        plan.point(Some(middle(&plan, Thing::App(0))));
        assert_eq!(plan.wheel(15.0, false), turn("a", 1, false));
        assert_eq!(plan.wheel(-30.0, false), turn("a", -2, false));
        assert_eq!(plan.wheel(15.0, true), turn("a", 1, true));
        assert_eq!(plan.middle_button(), [Act::ActivateOther("a".into())]);
        assert_eq!(plan.wheel(10.0, false), []);
        assert_eq!(plan.wheel(10.0, false), turn("a", 1, false));
        plan.point(Some(middle(&plan, Thing::App(1))));
        assert_eq!(plan.wheel(10.0, false), []);
        assert_eq!(plan.scroll, 0.0);
        plan.point(Some(middle(&plan, Thing::Note(1))));
        assert_eq!(plan.middle_button(), []);
        assert_eq!(plan.wheel(15.0, false), [Act::Redraw]);
        assert!(plan.scroll > 0.0);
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
        assert_eq!(plan.scroll, 100.0);
        plan.up(1, 17.0);
        while plan.coast(Duration::from_millis(16)) {}
        assert!(plan.scroll > 200.0);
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
    fn only_a_long_hold_turns_the_computer_off() {
        let mut plan = plan();
        plan.status.levels.can.power_off = true;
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

        plan.status.levels.can.power_off = true;
        let things: Vec<_> = plan.places().things.into_iter().map(|(t, _)| t).collect();
        assert!(things.contains(&Thing::PowerMenu));
        assert_eq!(plan.deeds(), [Deed::PowerOff]);
    }
}
