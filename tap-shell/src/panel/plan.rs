//! What is on the panel, where it goes and what fingers do with it.
//!
//! This is plain arithmetic, so it can be tested on its own. All lengths are in logical
//! pixels.

use std::{path::PathBuf, rc::Rc, time::Duration};

use super::{
    form::{Attempt, Form},
    pages::{Button, Page},
};
use crate::{
    backend::ShowKeys,
    clock::Now,
    map::Rect,
    notices::Note,
    radios::{bluetooth, mobile, wifi, Around},
    system::{Change, Levels},
    tray::{Item, Turn},
};

/// A notification in the list.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    pub note: Rc<Note>,
    pub age: String,
}

/// Everything that the panel shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    pub now: Option<Now>,
    pub levels: Levels,
    /// Networks and devices.
    pub around: Around,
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
    /// Which monitor the slider for the brightness is for.
    pub pick: Pick,
    /// What airplane mode turned off, while it is on.
    pub airplane: Option<WasOn>,
    /// There is a settings app.
    pub has_settings: bool,
    /// There is something that opens a page in the browser.
    pub has_browser: bool,
    /// The backend supports toggling rotation lock.
    pub can_rotate: bool,
    /// The backend supports locking the screen and logging out.
    pub can_session: bool,
}

/// Which monitors to change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pick {
    /// The tablet's own screen.
    #[default]
    Own,
    Monitor(u32),
    All,
}

/// Wi-Fi, Bluetooth and mobile data were on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WasOn {
    pub wifi: bool,
    pub bluetooth: bool,
    pub mobile: bool,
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
    /// Next to the time.
    Settings,
    PowerMenu,
    Brightness,
    /// At the end of a slider, to choose what it is for.
    BrightnessMore,
    Volume,
    VolumeMore,
    /// The volume of the microphone.
    Input,
    InputMore,
    Wifi,
    /// Next to the switch, to choose a network or device.
    WifiMore,
    Bluetooth,
    BluetoothMore,
    Mobile,
    MobileMore,
    Airplane,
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
    /// To the page before this one.
    Back,
    /// Wi-Fi, Bluetooth or mobile data as a whole, on its page.
    Power,
    /// These have the numbers of a network or device.
    Network(u32),
    NetworkMore(u32),
    /// To join one that hides its name.
    Hidden,
    /// How to check the server of a network, how to send it the password, and what there is to
    /// choose from for the first.
    Check,
    Method,
    Certificate(usize),
    Device(u32),
    DeviceMore(u32),
    Monitor(Pick),
    Speaker(u32),
    Microphone(u32),
    Sim(u32),
    /// Whether to use mobile data abroad.
    Roaming,
    Deed(Deed),
    /// To type in, by its number on the page, and to see what was typed.
    Field(usize),
    Eye,
    Button(Button),
}

impl Thing {
    fn is_slider(self) -> bool {
        matches!(self, Self::Brightness | Self::Volume | Self::Input)
    }

    /// It is in a list that can be longer than what shows of it.
    fn is_in_list(self) -> bool {
        matches!(
            self,
            Self::Note(_)
                | Self::Network(_)
                | Self::NetworkMore(_)
                | Self::Hidden
                | Self::Check
                | Self::Method
                | Self::Certificate(_)
                | Self::Device(_)
                | Self::DeviceMore(_)
                | Self::Monitor(_)
                | Self::Speaker(_)
                | Self::Microphone(_)
                | Self::Sim(_)
                | Self::Roaming
        )
    }
}

/// Sizes for fingers, or for the mouse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    pub width: f64,
    pub corner: f64,
    pub pad: f64,
    pub time: u32,
    pub(super) header: f64,
    /// The round buttons in it.
    round: f64,
    /// The top of a page.
    pub(super) title: f64,
    pub slider: f64,
    pub toggle: f64,
    /// The part of a switch that opens a page, and that of a slider.
    more: f64,
    slider_more: f64,
    pub(super) gap: f64,
    pub(super) heading: f64,
    pub app: f64,
    note: f64,
    /// A network or device.
    pub(super) row: f64,
    pub(super) grip: f64,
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
    more: 46.0,
    slider_more: 76.0,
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
    more: 34.0,
    slider_more: 62.0,
    gap: 8.0,
    heading: 28.0,
    app: 44.0,
    note: 60.0,
    row: 44.0,
    grip: 14.0,
};
/// Space at the sides of the screen.
const SIDE: f64 = 10.0;
/// Before a finger does something else than a tap.
const SLOP: f64 = 10.0;
/// A finger that rests this long on an app gets its menu.
const HOLD: Duration = Duration::from_millis(450);
/// What ends everything that is open takes this long.
const LONG_HOLD: Duration = Duration::from_millis(900);
/// The speed at the end is measured over this many milliseconds.
const TRAIL: f64 = 80.0;
/// Between a switch and what opens its page.
const SPLIT: f64 = 2.0;
/// How far a list goes for each step of a wheel.
const STEP: f64 = 15.0;
/// Between notifications.
const NOTE_GAP: f64 = 6.0;
/// What the panel leaves free of the height of the screen.
pub(super) const ABOVE_AND_BELOW: f64 = 70.0;
/// A notification goes when it is pushed this far.
const FAR: f64 = 90.0;
/// How soon the list comes to rest: the part of its speed that it loses in a second.
const FRICTION: f64 = 4.0;
const SLOW: f64 = 12.0;

/// Where everything goes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Places {
    pub height: f64,
    pub header: Rect,
    pub things: Vec<(Thing, Rect)>,
    /// The heading of the apps without a window.
    pub running: Option<Rect>,
    /// The heading of the notifications.
    pub notes: Option<Rect>,
    /// What shows of the list below it. The rest is cut off.
    pub list: Rect,
    /// The height of the whole list.
    pub(super) whole: f64,
    /// Beside the way back.
    pub title: Rect,
    /// Small text, line by line.
    pub texts: Vec<(String, Rect)>,
    /// A number to compare or type.
    pub code: Option<(String, Rect)>,
}

/// What a finger does.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Redraw,
    Change(Change),
    Wifi(wifi::Command),
    Bluetooth(bluetooth::Command),
    Mobile(mobile::Command),
    /// Remember what airplane mode turned off, or that it is off.
    Airplane(Option<WasOn>),
    Settings,
    /// Open the page of a network to sign in on.
    SignIn,
    /// Look for certificates to choose from.
    Certificates,
    Deed(Deed),
    /// There has to be something to type with.
    Type,
    Rotation,
    ShowKeys,
    /// Click on the icon of an app, which is at this place.
    Activate(String, Rect),
    /// The same with the middle button.
    ActivateOther(String),
    /// Turn the wheel on it.
    Turn(String, Turn),
    /// Open the menu of an app, for the icon at this place.
    Menu(String, Rect),
    /// The panel follows, this far from where it was.
    Pull(f64),
    Quiet,
    /// Open a notification, or put it away.
    Open(u32),
    Dismiss(u32),
    Clear,
    /// Let go, at this speed in pixels per second.
    LetGo(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    Slider(Thing),
    /// On something, or beside everything, since then.
    Tap(Option<Thing>, Duration),
    /// On something that takes a hold, since then.
    Hold(Deed, Duration),
    Pull,
    /// The list goes along, from where it was.
    Scroll(f64),
    /// This notification goes aside.
    Swipe(u32),
    /// Whatever it was is over.
    Nothing,
}

#[derive(Debug, Clone)]
struct Finger {
    id: i32,
    start: (f64, f64),
    grab: Grab,
    /// It began in a list that is all there is on a page, so it moves nothing else.
    is_in_page: bool,
    /// Recent heights with their times.
    trail: Vec<(f64, f64)>,
}

/// Where the panel is.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Place {
    /// It came down from the top edge.
    #[default]
    Top,
    /// At the clock. A mouse needs less space than a finger.
    Corner { is_dense: bool },
}

/// The panel without its surface.
#[derive(Debug, Default)]
pub struct Plan {
    pub status: Status,
    pub place: Place,
    pub(super) screen: (f64, f64),
    /// How far the list is scrolled, and how fast it goes on, in pixels per second.
    pub(super) scroll: f64,
    pub(super) speed: f64,
    /// Where the list was before another page came up over it.
    pub(super) kept_scroll: f64,
    /// The device that was tapped last, and whether it is known to have begun since then.
    pub(super) awaited: Option<(u32, bool)>,
    /// What is new since a finger is on the list. It would move things under the finger.
    pub(super) held: Option<Around>,
    /// How far a notification is pushed aside.
    pub aside: Option<(u32, f64)>,
    finger: Option<Finger>,
    /// How much of a hold is over, from 0 to 1.
    pub held_for: Option<(Deed, f64)>,
    /// What the mouse is on.
    pub pointed: Option<Thing>,
    /// How far the wheel turned there since the last whole step, sideways and down.
    turned: (f64, f64),
    /// What was opened last. `page()` is what shows.
    pub(super) opened: Page,
    pub form: Form,
    /// What was typed for a network that wants to know who someone is, as it may not work.
    pub(super) attempt: Option<Attempt>,
    /// Files to choose from, to check such a network.
    pub certificates: Vec<PathBuf>,
    /// The hidden network that someone looks for.
    pub(super) sought: Option<String>,
    /// The network that was tapped last. It may want something on a page in the browser.
    pub(super) joined: Option<u32>,
    /// What follows from news, for the next `wait`.
    pub(super) due: Vec<Act>,
    /// The networks and devices in the order that they stay in.
    pub(super) orders: [Vec<u32>; 2],
}

impl Plan {
    pub fn new(status: Status, place: Place, screen: (f64, f64)) -> Self {
        Self {
            status,
            place,
            screen,
            ..Self::default()
        }
    }

    pub fn sizes(&self) -> Sizes {
        match self.place {
            Place::Top => TOUCH,
            Place::Corner { is_dense: true } => MOUSE,
            // Without the grip, there is only space at the end.
            Place::Corner { is_dense: false } => Sizes {
                grip: TOUCH.pad,
                ..TOUCH
            },
        }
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

    /// The left end for a panel that comes down under a finger at `x`.
    pub fn left(&self, x: f64) -> f64 {
        let most = (self.screen.0 - self.width() - SIDE).max(SIDE);
        (x - self.width() / 2.0).clamp(SIDE, most)
    }

    pub fn places(&self) -> Places {
        match self.page() {
            Page::Home => self.home(),
            page => self.page_places(page),
        }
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
        let round = |index: f64| Rect {
            x: left + room - (index + 1.0) * sizes.round - index * sizes.gap,
            // As far from the right end as from the top.
            y: sizes.pad - 2.0,
            w: sizes.round,
            h: sizes.round,
        };
        let mut slot = 0.0;
        places.header.w = room;
        if !self.deeds().is_empty() {
            places.things.push((Thing::PowerMenu, round(slot)));
            places.header.w = round(slot).x - sizes.gap - left;
            slot += 1.0;
        }
        if self.status.has_settings {
            places.things.push((Thing::Settings, round(slot)));
            places.header.w = round(slot).x - sizes.gap - left;
        }
        let mut y = sizes.pad + sizes.header;
        let levels = &self.status.levels;
        for (thing, level, more, choices) in [
            (
                Thing::Brightness,
                self.brightness(),
                Thing::BrightnessMore,
                self.picks().len(),
            ),
            (
                Thing::Volume,
                levels.volume,
                Thing::VolumeMore,
                levels.speakers.len(),
            ),
            (
                Thing::Input,
                levels.input,
                Thing::InputMore,
                levels.microphones.len(),
            ),
        ] {
            if level.is_some() {
                let mut place = Rect {
                    x: left,
                    y,
                    w: room,
                    h: sizes.slider,
                };
                if choices > 1 {
                    let end = Rect {
                        x: place.right() - sizes.slider_more,
                        w: sizes.slider_more,
                        ..place
                    };
                    place.w -= sizes.slider_more + SPLIT;
                    places.things.push((more, end));
                }
                places.things.push((thing, place));
                y += sizes.slider + sizes.gap;
            }
        }
        let around = &self.status.around;
        let toggles = [
            (Thing::Wifi, around.wifi.on.is_some()),
            (Thing::Bluetooth, around.bluetooth.on.is_some()),
            (Thing::Mobile, around.mobile.on.is_some()),
            (Thing::Airplane, self.has_radio()),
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
        let toggles = toggles.into_iter().filter(|(_, is_there)| *is_there);
        let toggles: Vec<Thing> = toggles.map(|(thing, _)| thing).collect();
        for pair in toggles.chunks(2) {
            let count = pair.len() as f64;
            let w = (room - (count - 1.0) * sizes.gap) / count;
            for (index, thing) in pair.iter().enumerate() {
                let mut place = Rect {
                    x: left + index as f64 * (w + sizes.gap),
                    y,
                    w,
                    h: sizes.toggle,
                };
                let more = match thing {
                    Thing::Wifi => Some(Thing::WifiMore),
                    Thing::Bluetooth => Some(Thing::BluetoothMore),
                    Thing::Mobile => Some(Thing::MobileMore),
                    _ => None,
                };
                if let Some(more) = more {
                    let end = Rect {
                        x: place.right() - sizes.more,
                        w: sizes.more,
                        ..place
                    };
                    place.w -= sizes.more + SPLIT;
                    places.things.push((more, end));
                }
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
        if let Some(notes) = &self.status.notes {
            places.notes = Some(Rect {
                x: left,
                y,
                w: room,
                h: sizes.heading,
            });
            if !notes.is_empty() {
                let w = 84.0;
                let place = Rect {
                    x: left + room - w,
                    y: y + 1.0,
                    w,
                    h: sizes.heading - 4.0,
                };
                places.things.push((Thing::Clear, place));
            }
            y += sizes.heading;
            let step = sizes.note + NOTE_GAP;
            let whole = notes.len() as f64 * step;
            // Two of them are always there, even if the screen is too low for that.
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
                    let place = Rect {
                        x: left,
                        y: top,
                        w: room,
                        h: sizes.note,
                    };
                    places.things.push((Thing::Note(line.note.id), place));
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
        let places = self.places();
        let in_list = places.list.contains(pos);
        let hit = places.things.into_iter().find(|(thing, place)| {
            let is_there = in_list || !thing.is_in_list();
            is_there && place.contains(pos)
        });
        hit.map(|(thing, _)| thing)
    }

    /// What is under a finger or the mouse.
    pub fn lit(&self) -> Option<Thing> {
        match self.finger.as_ref().map(|finger| finger.grab) {
            Some(Grab::Tap(thing, _)) => thing,
            Some(Grab::Hold(deed, _)) => Some(Thing::Deed(deed)),
            Some(_) => None,
            None => self.pointed,
        }
    }

    /// Whether something has to stay where it is, as a finger is on the list or it still goes on.
    pub(super) fn holds_list(&self) -> bool {
        let finger = self.finger.as_ref();
        self.speed != 0.0 || finger.is_some_and(|finger| finger.is_in_page)
    }

    /// New levels, except for a slider that a finger is on.
    pub fn set_levels(&mut self, levels: Levels) {
        let before = std::mem::replace(&mut self.status.levels, levels);
        let grab = self.finger.as_ref().map(|finger| finger.grab);
        let levels = &mut self.status.levels;
        match grab {
            Some(Grab::Slider(Thing::Brightness)) => {
                (levels.brightness, levels.monitors) = (before.brightness, before.monitors);
            }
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
        let changes = if thing == Thing::Brightness {
            self.set_brightness(level)
        } else {
            let levels = &mut self.status.levels;
            let (volume, all, used, change) = if thing == Thing::Input {
                let all = &mut levels.microphones;
                let change = Change::Input(level);
                (&mut levels.input, all, levels.microphone, change)
            } else {
                let all = &mut levels.speakers;
                let change = Change::Volume(level);
                (&mut levels.volume, all, levels.speaker, change)
            };
            *volume = Some(level);
            if let Some(own) = all.iter_mut().find(|it| Some(it.id) == used) {
                own.level = level;
            }
            vec![change]
        };
        let changes = changes.into_iter().map(Act::Change);
        [Act::Redraw].into_iter().chain(changes).collect()
    }

    pub fn down(&mut self, id: i32, pos: (f64, f64), at: f64, now: Duration) -> Vec<Act> {
        if self.finger.is_some() {
            return Vec::new();
        }
        // On a list that still moves, a finger only stops it.
        let stops = std::mem::take(&mut self.speed) != 0.0;
        let thing = self.at(pos).filter(|thing| !(stops && thing.is_in_list()));
        let slider = thing.filter(|thing| thing.is_slider());
        let is_in_page = self.is_list() && self.places().list.contains(pos);
        self.finger = Some(Finger {
            id,
            start: pos,
            grab: match thing {
                Some(slider) if slider.is_slider() => Grab::Slider(slider),
                Some(Thing::Deed(deed)) if deed.takes_a_hold() => Grab::Hold(deed, now),
                thing => Grab::Tap(thing, now),
            },
            is_in_page,
            trail: vec![(at, pos.1)],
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
        finger.trail.retain(|(time, _)| at - time <= TRAIL);
        finger.trail.push((at, pos.1));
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
                    && (finger.is_in_page
                        || most > 0.0
                            && places.list.contains(finger.start)
                            && thing.is_none_or(Thing::is_in_list)) =>
            {
                // A fast finger is already far away the first time that it moves.
                finger.start.1 += SLOP.copysign(way.1);
                finger.grab = Grab::Scroll(scroll);
                self.scroll = (scroll - (pos.1 - finger.start.1)).clamp(0.0, most);
                vec![Act::Redraw]
            }
            // It may still go up or down, but it is no tap any more.
            Grab::Tap(_, since) if finger.is_in_page && way.0.abs() > SLOP => {
                finger.grab = Grab::Tap(None, since);
                vec![Act::Redraw]
            }
            Grab::Tap(..) if finger.is_in_page => Vec::new(),
            Grab::Scroll(from) => {
                self.scroll = (from - way.1).clamp(0.0, most);
                vec![Act::Redraw]
            }
            Grab::Swipe(id) => {
                self.aside = Some((id, way.0));
                vec![Act::Redraw]
            }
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
        if !matches!(finger.grab, Grab::Scroll(_)) {
            self.let_in();
        }
        self.held_for = None;
        match finger.grab {
            Grab::Tap(Some(thing), _) => self.tap(thing),
            Grab::Swipe(id) => {
                let far = self.aside.take().is_some_and(|(_, way)| way.abs() > FAR);
                let gone = far.then_some(Act::Dismiss(id));
                [Act::Redraw].into_iter().chain(gone).collect()
            }
            Grab::Pull | Grab::Scroll(_) => {
                let mut trail = finger.trail.iter().filter(|(time, _)| at - time <= TRAIL);
                let speed = match (trail.clone().next(), trail.next_back()) {
                    (Some(first), Some(last)) if at > first.0 => {
                        (last.1 - first.1) / (at - first.0) * 1000.0
                    }
                    _ => 0.0,
                };
                if let Grab::Scroll(_) = finger.grab {
                    self.speed = -speed;
                    if speed == 0.0 {
                        self.let_in();
                    }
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
        self.let_in();
        match finger.map(|finger| finger.grab) {
            Some(Grab::Pull) => vec![Act::LetGo(0.0)],
            Some(_) => vec![Act::Redraw],
            None => Vec::new(),
        }
    }

    fn tap(&mut self, thing: Thing) -> Vec<Act> {
        if let Thing::App(index) = thing {
            let item = self.status.running.get(index);
            // There are some that have nothing but a menu.
            if item.is_some_and(Item::is_only_menu) {
                let menu = self.menu_at(Some(thing));
                return [Act::Redraw].into_iter().chain(menu).collect();
            }
        }
        if let Some((item, place)) = self.app(Some(thing)) {
            return vec![Act::Redraw, Act::Activate(item.key.clone(), place)];
        }
        let act = match thing {
            Thing::Rotation => Act::Rotation,
            Thing::ShowKeys => Act::ShowKeys,
            Thing::Quiet => Act::Quiet,
            Thing::Note(id) => Act::Open(id),
            Thing::Clear => Act::Clear,
            Thing::Settings => Act::Settings,
            Thing::Deed(deed) if !deed.takes_a_hold() => Act::Deed(deed),
            Thing::Airplane => return self.tap_airplane(),
            Thing::Profile => return self.next_profile(),
            Thing::Brightness | Thing::Volume | Thing::Input | Thing::Grip | Thing::App(_) => {
                return vec![Act::Redraw]
            }
            thing => return self.tap_radio(thing),
        };
        vec![Act::Redraw, act]
    }

    /// The app with this icon, and where that is.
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

    /// When a finger that stays where it is opens a menu.
    pub fn deadline(&self) -> Option<Duration> {
        match self.finger.as_ref()?.grab {
            Grab::Tap(thing, since) => self.menu_at(thing).map(|_| since + HOLD),
            Grab::Hold(_, since) => Some(since + LONG_HOLD),
            _ => None,
        }
    }

    pub fn wait(&mut self, now: Duration) -> Vec<Act> {
        if !self.due.is_empty() {
            return std::mem::take(&mut self.due);
        }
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

    /// Let the list go on after a finger. Returns whether it does.
    pub fn coast(&mut self, passed: Duration) -> bool {
        if self.speed == 0.0 {
            return false;
        }
        let places = self.places();
        let most = (places.whole - places.list.h).max(0.0);
        let passed = passed.as_secs_f64().min(0.04);
        let wanted = self.scroll + self.speed * passed;
        self.scroll = wanted.clamp(0.0, most);
        self.speed *= (-FRICTION * passed).exp();
        if self.scroll != wanted || self.speed.abs() < SLOW {
            self.speed = 0.0;
            if self.finger.is_none() {
                self.let_in();
            }
        }
        true
    }

    /// `way` is how far a list would go, down or to the right.
    pub fn wheel(&mut self, way: f64, is_sideways: bool) -> Vec<Act> {
        // Over the icon of an app, it is for that app, which only knows whole steps.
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
            let act = (turn.steps != 0).then_some(Act::Turn(key, turn));
            return act.into_iter().collect();
        }
        let places = self.places();
        let most = (places.whole - places.list.h).max(0.0);
        let to = (self.scroll.clamp(0.0, most) + 3.0 * way).clamp(0.0, most);
        let is_new = std::mem::replace(&mut self.scroll, to) != to;
        is_new.then_some(Act::Redraw).into_iter().collect()
    }

    pub fn middle_button(&self) -> Vec<Act> {
        let app = self.app(self.pointed);
        let act = app.map(|(item, _)| Act::ActivateOther(item.key.clone()));
        act.into_iter().collect()
    }

    /// The other button of the mouse.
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
    use crate::{
        radios::{Bluetooth, Wifi},
        system::Output,
    };

    fn line(id: u32) -> Line {
        let note = Note {
            id,
            ..Note::default()
        };
        Line {
            note: note.into(),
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
            around: Around {
                wifi: Wifi {
                    on: Some(true),
                    ..Wifi::default()
                },
                bluetooth: Bluetooth {
                    on: Some(false),
                    ..Bluetooth::default()
                },
                ..Around::default()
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
        assert_eq!(acts, [Act::Redraw, Act::Wifi(wifi::Command::Turn(false))]);

        plan.down(1, wifi, 100.0, START);
        let up = |by: f64| (wifi.0, wifi.1 - by);
        assert_eq!(
            plan.motion(1, up(12.0), 110.0),
            [Act::Redraw, Act::Pull(0.0)]
        );
        assert_eq!(plan.motion(1, up(52.0), 120.0), [Act::Pull(-40.0)]);
        let acts = plan.up(1, 130.0);
        assert!(matches!(acts[..], [Act::LetGo(speed)] if speed < -500.0));
        assert_eq!(plan.status.around.wifi.on, Some(false));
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
        // Fingers on a touchpad go in small steps, which count only for one icon.
        assert_eq!(plan.wheel(10.0, false), []);
        assert_eq!(plan.wheel(10.0, false), turn("a", 1, false));
        plan.point(Some(middle(&plan, Thing::App(1))));
        assert_eq!(plan.wheel(10.0, false), []);
        assert_eq!(plan.scroll, 0.0);
        // Everywhere else, it is for the list.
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
        // Those that are cut off cannot be touched.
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

    fn output(id: u32, level: f64) -> Output {
        let name = format!("output {id}");
        Output { id, name, level }
    }

    #[test]
    fn the_brightness_slider_is_for_the_chosen_monitor() {
        let mut plan = plan();
        assert_eq!(plan.picks(), [Pick::Own]);
        plan.status.levels.monitors = vec![output(5, 0.2), output(6, 0.3)];
        assert_eq!(plan.brightness(), Some(0.5));
        let at = |plan: &Plan| middle(plan, Thing::Brightness);

        tap(&mut plan, Thing::BrightnessMore);
        assert_eq!(plan.page(), Page::Monitors);
        tap(&mut plan, Thing::Monitor(Pick::Monitor(6)));
        assert_eq!((plan.page(), plan.brightness()), (Page::Home, Some(0.3)));
        let acts = plan.down(1, at(&plan), 0.0, START);
        assert_eq!(acts[1..], [Act::Change(Change::Monitor(6, 0.5))]);
        plan.up(1, 9.0);

        tap(&mut plan, Thing::BrightnessMore);
        tap(&mut plan, Thing::Monitor(Pick::All));
        let acts = plan.down(1, at(&plan), 0.0, START);
        let changes = [
            Change::Brightness(0.5),
            Change::Monitor(5, 0.5),
            Change::Monitor(6, 0.5),
        ];
        assert_eq!(acts[1..], changes.map(Act::Change));
        plan.up(1, 9.0);

        // It may go at any time.
        plan.status.pick = Pick::Monitor(6);
        plan.status.levels.monitors.pop();
        assert_eq!(plan.pick(), Some(Pick::Own));
    }

    #[test]
    fn another_speaker_or_microphone_brings_its_volume() {
        let mut plan = plan();
        let levels = &mut plan.status.levels;
        levels.speakers = vec![output(1, 0.5), output(2, 0.9)];
        levels.speaker = Some(1);
        tap(&mut plan, Thing::VolumeMore);
        let acts = tap(&mut plan, Thing::Speaker(2));
        assert_eq!(acts[1..], [Act::Change(Change::Sound(2))]);
        assert_eq!(plan.page(), Page::Home);
        assert_eq!(plan.status.levels.volume, Some(0.9));

        // Without a microphone, there is nothing for it.
        let has = |plan: &Plan, thing| plan.places().things.iter().any(|(it, _)| *it == thing);
        assert!(!has(&plan, Thing::Input));
        let levels = &mut plan.status.levels;
        (levels.input, levels.microphone) = (Some(0.4), Some(3));
        levels.microphones = vec![output(3, 0.4)];
        assert!(has(&plan, Thing::Input) && !has(&plan, Thing::InputMore));
        plan.status.levels.microphones.push(output(4, 0.7));
        tap(&mut plan, Thing::InputMore);
        let acts = tap(&mut plan, Thing::Microphone(4));
        assert_eq!(acts[1..], [Act::Change(Change::Sound(4))]);
        let levels = &plan.status.levels;
        assert_eq!((levels.input, levels.volume), (Some(0.7), Some(0.9)));
        plan.down(1, middle(&plan, Thing::Input), 0.0, START);
        assert_eq!(plan.status.levels.microphones[1].level, 0.5);
    }

    #[test]
    fn airplane_mode_turns_on_again_what_was_on() {
        let mut plan = plan();
        plan.status.around.mobile.on = Some(true);
        let was = WasOn {
            wifi: true,
            bluetooth: false,
            mobile: true,
        };
        let turn = |on: bool| {
            [
                Act::Wifi(wifi::Command::Turn(on)),
                Act::Mobile(mobile::Command::Turn(on)),
            ]
        };
        let acts = tap(&mut plan, Thing::Airplane);
        assert_eq!(acts[1], Act::Airplane(Some(was)));
        assert!(turn(false).iter().all(|act| acts.contains(act)));
        // Wi-Fi alone can go on, and this stays.
        tap(&mut plan, Thing::Wifi);
        assert_eq!(plan.status.airplane, Some(was));
        let acts = tap(&mut plan, Thing::Airplane);
        assert_eq!(acts[1], Act::Airplane(None));
        assert_eq!(acts[2..], turn(true));
        assert_eq!(plan.status.around.bluetooth.on, Some(false));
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
        // A finger that moves on wants something else.
        plan.down(1, at, 0.0, START);
        plan.motion(1, (at.0, at.1 - 30.0), 10.0);
        assert_eq!(plan.wait(LONG_HOLD), []);
        plan.up(1, 950.0);

        let acts = tap(&mut plan, Thing::Deed(Deed::Lock));
        assert_eq!(acts, [Act::Redraw, Act::Deed(Deed::Lock)]);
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
