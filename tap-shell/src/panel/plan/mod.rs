//! What is on the panel, where it goes and what fingers do with it.
//!
//! This is plain arithmetic, so it can be tested on its own. All lengths are in logical
//! pixels.

use std::{borrow::Cow, rc::Rc, time::Duration};

use tap_gesture::{Axis, Finger, Scroller, SLOP};

use super::Change;
use crate::{
    backend::ShowKeys,
    bluetooth::Bluetooth,
    brightness::{News, Screens},
    clock::Now,
    notices::Note,
    profiles::Profiles,
    sound::{self, Kind, Sound, What},
    system::Can,
    wifi::Wifi,
};

mod places;
#[cfg(test)]
mod tests;

pub use places::{Places, SYMBOL_PART};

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
    pub can: Can,
    pub screens: Screens,
    pub sound: Sound,
    pub wifi: Option<Wifi>,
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

const LONG_HOLD: Duration = tap_gesture::HOLD_DESTRUCTIVE;
const FAR: f64 = 90.0;
const FRICTION: f64 = 4.0;

/// What a finger does.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Redraw,
    Change(Change),
    Deed(Deed),
    Rotation,
    ShowKeys,
    Pull(f64),
    Quiet,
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
    scroll: Scroller,
    pub aside: Option<(u32, f64)>,
    finger: Option<Finger<Grab>>,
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
            scroll: Scroller::new(FRICTION),
            ..Self::default()
        }
    }

    pub fn page(&self) -> Page {
        self.opened
    }

    pub fn open(&mut self, page: Page) {
        self.opened = page;
        self.scroll.reset();
        self.pointed = None;
    }

    pub fn is_corner(&self) -> bool {
        self.place != Place::Top
    }

    pub fn deeds(&self) -> Vec<Deed> {
        let can = self.status.can;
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
        vec![Act::Redraw, Act::Change(Change::Sound(change))]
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
        vec![
            Act::Redraw,
            Act::Change(Change::Brightness(screen.id, level)),
        ]
    }

    pub fn down(&mut self, id: i32, pos: (f64, f64), at: f64, now: Duration) -> Vec<Act> {
        if self.finger.is_some() {
            return Vec::new();
        }
        // On a list that still moves, a finger only stops it.
        let stops = self.scroll.catch();
        let thing = self.at(pos).filter(|thing| !(stops && thing.is_in_list()));
        let grab = match thing {
            Some(Thing::Slider(slider)) => Grab::Slider(slider),
            Some(Thing::Deed(deed)) if deed.takes_a_hold() => Grab::Hold(deed, now),
            thing => Grab::Tap(thing),
        };
        self.finger = Some(Finger::new(id, pos, at, grab));
        match thing {
            Some(Thing::Slider(slider)) => self.slide(slider, pos.0),
            _ => vec![Act::Redraw],
        }
    }

    pub fn motion(&mut self, id: i32, pos: (f64, f64), at: f64) -> Vec<Act> {
        let is_corner = self.is_corner();
        let places = self.places();
        let most = places.most();
        let scroll = self.scroll.offset().clamp(0.0, most);
        let Some(finger) = Finger::track(&mut self.finger, id, pos, at) else {
            return Vec::new();
        };
        let (start, way) = (finger.gate.origin(), finger.gate.delta(pos));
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
                    && places.list.contains(start)
                    && thing.is_none_or(Thing::is_in_list) =>
            {
                let slop = SLOP.copysign(way.1);
                finger.gate.set_origin((start.0, start.1 + slop));
                finger.grab = Grab::Scroll(scroll);
                self.scroll.scroll_to(scroll - (way.1 - slop), most);
                vec![Act::Redraw]
            }
            Grab::Scroll(from) => {
                self.scroll.scroll_to(from - way.1, most);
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
                finger.gate.set_origin(pos);
                vec![Act::Redraw, Act::Pull(0.0)]
            }
            Grab::Pull => vec![Act::Pull(way.1)],
            _ => Vec::new(),
        }
    }

    pub fn up(&mut self, id: i32, at: f64) -> Vec<Act> {
        let Some((finger, speed)) = Finger::lift(&mut self.finger, id, at) else {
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
            Grab::Pull => vec![Act::LetGo(speed.1)],
            Grab::Scroll(_) => {
                self.scroll.release(speed.1);
                vec![Act::Redraw]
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
            Thing::Wifi => Act::Change(Change::Wifi),
            Thing::Bluetooth => Act::Change(Change::Bluetooth),
            Thing::Note(id) => Act::Open(id),
            Thing::Clear => Act::Clear,
            Thing::Deed(deed) if !deed.takes_a_hold() => Act::Deed(deed),
            Thing::Profile => Act::Change(Change::Profile),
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
        if !self.scroll.is_coasting() {
            return false;
        }
        self.scroll.coast(self.places().most(), passed);
        true
    }

    pub fn wheel(&mut self, way: f64) -> Vec<Act> {
        let most = self.places().most();
        let to = self.scroll.offset().clamp(0.0, most) + 3.0 * way;
        let is_new = self.scroll.scroll_to(to, most);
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
