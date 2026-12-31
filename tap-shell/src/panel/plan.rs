//! What is on the panel, where it goes and what fingers do with it.
//!
//! This is plain arithmetic, so it can be tested on its own. All lengths are in logical
//! pixels.

use std::{borrow::Cow, rc::Rc, time::Duration};

use tap_gesture::{duration_from_millis, Axis, Momentum, VelocityTracker, SLOP};

use crate::{
    backend::ShowKeys,
    bluetooth::Bluetooth,
    brightness::{News, Screens},
    clock::Now,
    map::Rect,
    notices::Note,
    profiles::Profiles,
    sound::{self, Kind, Sound, What},
    system::{Change, Levels},
    wifi::Wifi,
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
    pub screens: Screens,
    pub sound: Sound,
    pub bluetooth: Option<Bluetooth>,
    pub profiles: Option<Profiles>,
    pub rotation_locked: bool,
    /// When the on-screen keyboard comes up by itself. `None` if there is none.
    pub show_keys: Option<ShowKeys>,
    /// There is a keyboard, so the screen stays as it is anyway.
    pub keyboard: bool,
    /// The newest first. `None` if they go to another program.
    pub notes: Option<Vec<Line>>,
    /// Do not disturb.
    pub is_quiet: bool,
    /// tapwm supports toggling rotation lock.
    pub can_rotate: bool,
    /// tapwm supports locking the screen and logging out.
    pub can_session: bool,
}

impl Status {
    /// What a slider can be for, if there is anything.
    pub fn choices(&self, slider: Slider) -> Vec<Choice<'_>> {
        match slider {
            Slider::Brightness => {
                let screens = &self.screens;
                let active = screens.active().map(|screen| screen.id);
                let all = screens.all.iter().map(|screen| Choice {
                    id: screen.id,
                    name: screens.title(screen),
                    is_active: active == Some(screen.id),
                });
                all.collect()
            }
            Slider::Volume(kind) => {
                let devices = self.sound.of(kind);
                let all = devices.choices().map(|device| Choice {
                    id: device.index,
                    name: device.title.as_str().into(),
                    is_active: device.name == devices.active,
                });
                all.collect()
            }
        }
    }
}

/// A screen or a sound device in the list of its slider.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice<'a> {
    pub id: u32,
    pub name: Cow<'a, str>,
    pub is_active: bool,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slider {
    Brightness,
    /// The volume of the output or the input in use.
    Volume(Kind),
}

/// Something to touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    PowerMenu,
    Slider(Slider),
    /// At the start of a slider for sound.
    Mute(Kind),
    /// Shows or hides the list of what the slider can be for.
    Choices(Slider),
    /// Something in that list.
    Choice(Slider, u32),
    Rotation,
    /// Whether the on-screen keyboard comes up by itself.
    ShowKeys,
    Quiet,
    Wifi,
    Bluetooth,
    /// To the next power profile.
    Profile,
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
    note: 60.0,
    row: 44.0,
    grip: 14.0,
};

/// How wide the symbol on a slider is, for each pixel of its height.
pub const SYMBOL_PART: f64 = 1.16;
const SIDE: f64 = 10.0;
const BACK: f64 = 44.0;
const LONG_HOLD: Duration = tap_gesture::HOLD_DESTRUCTIVE;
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
    /// The level of a screen.
    Brightness(u32, f64),
    Sound(sound::Change),
    Deed(Deed),
    Rotation,
    ShowKeys,
    Pull(f64),
    Quiet,
    Bluetooth,
    Profile,
    Open(u32),
    Dismiss(u32),
    Clear,
    LetGo(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    Slider(Slider),
    Tap(Option<Thing>),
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
    opened: Page,
    /// Whose choices are listed.
    pub listed: Option<Slider>,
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
        let row = Rect {
            x: left,
            y,
            w: room,
            h: sizes.slider,
        };
        let sound = [Kind::Output, Kind::Input].map(Slider::Volume);
        for slider in [Slider::Brightness].into_iter().chain(sound) {
            y = self.slider(slider, Rect { y, ..row }, &mut places.things);
        }
        let toggles = [
            (Thing::Wifi, levels.wifi.is_some()),
            (Thing::Bluetooth, self.status.bluetooth.is_some()),
            (Thing::Quiet, self.status.notes.is_some()),
            (
                Thing::Rotation,
                !self.status.keyboard && self.status.can_rotate,
            ),
            (
                Thing::ShowKeys,
                !self.status.keyboard && self.status.show_keys.is_some(),
            ),
            (Thing::Profile, self.status.profiles.is_some()),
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

    /// A slider, and what it can be for if there is a choice. Returns where it ends.
    fn slider(&self, slider: Slider, row: Rect, things: &mut Vec<(Thing, Rect)>) -> f64 {
        let choices = self.status.choices(slider);
        if !choices.iter().any(|choice| choice.is_active) {
            return row.y;
        }
        let gap = self.sizes().gap;
        let end = row.y + row.h + gap;
        if choices.len() < 2 {
            things.push((Thing::Slider(slider), row));
            return end;
        }
        let w = row.w - row.h;
        things.push((Thing::Slider(slider), Rect { w, ..row }));
        let button = Rect {
            x: row.x + w,
            w: row.h,
            ..row
        };
        things.push((Thing::Choices(slider), button));
        if self.listed != Some(slider) {
            return end;
        }
        let mut y = end;
        for choice in choices {
            things.push((Thing::Choice(slider, choice.id), Rect { y, ..row }));
            y += row.h;
        }
        y + gap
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
            .map(|(thing, place)| match thing {
                Thing::Slider(Slider::Volume(kind)) if pos.0 < place.x + SYMBOL_PART * place.h => {
                    Thing::Mute(kind)
                }
                thing => thing,
            })
    }

    pub fn lit(&self) -> Option<Thing> {
        match self.finger.as_ref().map(|finger| finger.grab) {
            Some(Grab::Tap(thing)) => thing,
            Some(Grab::Hold(deed, _)) => Some(Thing::Deed(deed)),
            Some(_) => None,
            None => self.pointed,
        }
    }

    /// The slider that a finger is on.
    fn held_slider(&self) -> Option<Slider> {
        match self.finger.as_ref()?.grab {
            Grab::Slider(slider) => Some(slider),
            _ => None,
        }
    }

    /// News of a screen, except its brightness while a finger is on the slider.
    pub fn set_screen(&mut self, mut news: News) {
        let is_held = self.held_slider() == Some(Slider::Brightness);
        let held = self.status.screens.active().filter(|_| is_held);
        if let (Some(old), News::Is(new)) = (held, &mut news) {
            if old.id == new.id {
                new.level = old.level;
            }
        }
        self.status.screens.apply(news);
    }

    /// The same for sound.
    pub fn set_sound(&mut self, sound: Sound) {
        let before = std::mem::replace(&mut self.status.sound, sound);
        let Some(Slider::Volume(kind)) = self.held_slider() else {
            return;
        };
        let now = self.status.sound.of_mut(kind).active_mut();
        if let (Some(old), Some(new)) = (before.of(kind).active(), now) {
            if old.index == new.index {
                (new.volume, new.is_muted) = (old.volume, old.is_muted);
            }
        }
    }

    /// Shows the change right away. The server tells what came of it.
    fn change_sound(&mut self, kind: Kind, what: What) -> Vec<Act> {
        let change = sound::Change { kind, what };
        self.status.sound.apply(change);
        vec![Act::Redraw, Act::Sound(change)]
    }

    fn flip_mute(&mut self, kind: Kind) -> Vec<Act> {
        let active = self.status.sound.of(kind).active();
        let is_muted = active.is_some_and(|device| device.is_muted);
        self.change_sound(kind, What::Mute(!is_muted))
    }

    fn slide(&mut self, slider: Slider, x: f64) -> Vec<Act> {
        let places = self.places().things;
        let Some((_, place)) = places
            .iter()
            .find(|(known, _)| *known == Thing::Slider(slider))
        else {
            return Vec::new();
        };
        let level = ((x - place.x) / place.w).clamp(0.0, 1.0);
        if let Slider::Volume(kind) = slider {
            return self.change_sound(kind, What::Level(level));
        }
        let Some(screen) = self.status.screens.active_mut() else {
            return Vec::new();
        };
        screen.level = level;
        vec![Act::Redraw, Act::Brightness(screen.id, level)]
    }

    /// Shows the change right away. The next levels tell what came of it.
    fn flip_wifi(&mut self) -> Vec<Act> {
        let wifi = &mut self.status.levels.wifi;
        let on = wifi.as_ref().and_then(Wifi::flipped);
        if let Some(on) = on {
            *wifi = Some(if on { Wifi::On(None) } else { Wifi::Off });
        }
        let change = on.map(|on| Act::Change(Change::Wifi(on)));
        [Act::Redraw].into_iter().chain(change).collect()
    }

    pub fn down(&mut self, id: i32, pos: (f64, f64), at: f64, now: Duration) -> Vec<Act> {
        if self.finger.is_some() {
            return Vec::new();
        }
        // On a list that still moves, a finger only stops it.
        let stops = self.speed.stop() != 0.0;
        let thing = self.at(pos).filter(|thing| !(stops && thing.is_in_list()));
        let mut trail = VelocityTracker::new();
        trail.push(duration_from_millis(at), pos.1);
        self.finger = Some(Finger {
            id,
            start: pos,
            grab: match thing {
                Some(Thing::Slider(slider)) => Grab::Slider(slider),
                Some(Thing::Deed(deed)) if deed.takes_a_hold() => Grab::Hold(deed, now),
                thing => Grab::Tap(thing),
            },
            trail,
        });
        match thing {
            Some(Thing::Slider(slider)) => self.slide(slider, pos.0),
            _ => vec![Act::Redraw],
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
        if let Grab::Hold(..) = finger.grab {
            if way.0.hypot(way.1) <= SLOP {
                return Vec::new();
            }
            finger.grab = Grab::Tap(None);
            self.held_for = None;
        }
        match finger.grab {
            Grab::Slider(slider) => self.slide(slider, pos.0),
            // A slide can begin at the symbol as well.
            Grab::Tap(Some(Thing::Mute(kind))) if way.0.abs() > SLOP.max(way.1.abs()) => {
                finger.grab = Grab::Slider(Slider::Volume(kind));
                self.slide(Slider::Volume(kind), pos.0)
            }
            Grab::Tap(Some(Thing::Note(id))) if way.0.abs() > SLOP.max(way.1.abs()) => {
                finger.grab = Grab::Swipe(id);
                vec![Act::Redraw]
            }
            Grab::Tap(thing)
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
            Grab::Tap(_) if way.0.hypot(way.1) > SLOP => {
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
            Grab::Tap(Some(thing)) => self.tap(thing),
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
            Thing::Bluetooth => Act::Bluetooth,
            Thing::Note(id) => Act::Open(id),
            Thing::Clear => Act::Clear,
            Thing::Deed(deed) if !deed.takes_a_hold() => Act::Deed(deed),
            Thing::Wifi => return self.flip_wifi(),
            Thing::Profile => Act::Profile,
            Thing::Mute(kind) => return self.flip_mute(kind),
            Thing::Choices(slider) => {
                self.listed = (self.listed != Some(slider)).then_some(slider);
                return vec![Act::Redraw];
            }
            Thing::Choice(slider, id) => {
                self.listed = None;
                if let Slider::Volume(kind) = slider {
                    return self.change_sound(kind, What::Use(id));
                }
                self.status.screens.choose(id);
                return vec![Act::Redraw];
            }
            Thing::Slider(_) | Thing::Grip | Thing::Deed(_) => return vec![Act::Redraw],
        };
        vec![Act::Redraw, act]
    }

    pub fn deadline(&self) -> Option<Duration> {
        match self.finger.as_ref()?.grab {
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
        Vec::new()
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

    pub fn wheel(&mut self, way: f64) -> Vec<Act> {
        let places = self.places();
        let most = (places.whole - places.list.h).max(0.0);
        let to = (self.scroll.clamp(0.0, most) + 3.0 * way).clamp(0.0, most);
        let is_new = std::mem::replace(&mut self.scroll, to) != to;
        is_new.then_some(Act::Redraw).into_iter().collect()
    }

    pub fn second_button(&self) -> Vec<Act> {
        if let Some(Thing::Note(id)) = self.pointed {
            return vec![Act::Dismiss(id)];
        }
        Vec::new()
    }

    pub fn point(&mut self, pos: Option<(f64, f64)>) -> Vec<Act> {
        let pointed = pos.and_then(|pos| self.at(pos));
        let is_new = std::mem::replace(&mut self.pointed, pointed) != pointed;
        is_new.then_some(Act::Redraw).into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use libpulse_binding::volume::{ChannelVolumes, Volume};

    use super::*;
    use crate::{
        brightness::Screen,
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
        assert_eq!(acts, [Act::Redraw, Act::Sound(change)]);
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
            [Act::Redraw, Act::Brightness(0, 1.0)]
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
            let change = Act::Sound(sound::Change { kind, what });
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
        let change = Act::Sound(sound::Change { kind, what });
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
        assert_eq!(acts, [Act::Redraw, Act::Brightness(8, 0.5)]);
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
    fn wifi_flips_only_if_it_can() {
        let mut plan = plan();
        plan.status.levels.wifi = Some(Wifi::On(Some("Home".into())));
        for on in [false, true] {
            let change = Act::Change(Change::Wifi(on));
            assert_eq!(tap(&mut plan, Thing::Wifi), [Act::Redraw, change]);
        }
        for stuck in [Wifi::Blocked, Wifi::Denied { is_on: true }] {
            plan.status.levels.wifi = Some(stuck.clone());
            assert_eq!(tap(&mut plan, Thing::Wifi), [Act::Redraw]);
            assert_eq!(plan.status.levels.wifi, Some(stuck));
        }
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
            [Act::Redraw, Act::Bluetooth]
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
        assert_eq!(tap(&mut plan, Thing::Profile), [Act::Redraw, Act::Profile]);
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
