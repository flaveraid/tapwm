//! Home: what is pinned, all apps, those that were used last, and the fan to find one with a
//! single movement.
//!
//! This is plain arithmetic, so it can be tested on its own. All lengths are in logical
//! pixels.

use std::{rc::Rc, time::Duration};

use tapdraw::App;

mod category;
mod fan;
mod pins;
mod places;
#[cfg(test)]
mod tests;

pub use category::Category;
pub use fan::Fan;
pub use pins::{Drop, From, Pin, Pins};
pub use places::{Places, Title, What};

use crate::{clock::Now, finder::Act, finder::Key, map::Rect};

/// Before a finger does something else than a tap.
const SLOP: f64 = 10.0;
/// How long to hold something until it can be moved.
const HOLD: Duration = Duration::from_millis(450);
/// The speed at the end is measured over this many milliseconds.
const TRAIL: f64 = 80.0;
/// The parts of the speed of a list, and of the way to where it goes, that are gone after a
/// second.
const FRICTION: f64 = 3.0;
const GLIDE: f64 = 12.0;
const SLOW: f64 = 12.0;
/// At the sides of an app, something goes next to it instead of onto it.
const BESIDE: f64 = 0.2;
/// This close to the upper or lower end, the list moves along with what is carried.
const NEAR_END: f64 = 36.0;
const ALONG: f64 = 7.0;
const LONGEST_NAME: usize = 40;

/// Something to touch. The numbers are places in lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    App(usize),
    Pin(usize),
    Recent(usize),
    /// In the open group.
    Member(usize),
    GroupName,
    /// In the menu.
    Choice(usize),
    AllApps,
    Categories,
    PinCategory(Category),
    Search,
    Pad,
}

/// What a menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Pin,
    Unpin,
    SwapSides,
    Separate,
    Ungroup,
    Remove,
}

impl Choice {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pin => "Pin",
            Self::Unpin => "Unpin",
            Self::SwapSides => "Swap sides",
            Self::Separate => "Separate",
            Self::Ungroup => "Ungroup",
            Self::Remove => "Remove from group",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Popup {
    Menu(Vec<Choice>),
    Group {
        pin: usize,
        /// The new name while someone types it.
        name: Option<String>,
    },
}

/// Something that a finger has picked up.
#[derive(Debug, Clone, PartialEq)]
pub struct Carried {
    pub pin: Pin,
    pub from: From,
    pub at: (f64, f64),
    pub has_moved: bool,
    pub drop: Option<Drop>,
    /// Where it was.
    by: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    Tap(Option<Thing>),
    /// The list goes along, from where it was, or Recents do.
    Scroll(f64),
    ScrollRecents(f64),
    /// The windows do.
    Strip,
    Carry,
    Fan,
    Nothing,
}

#[derive(Debug, Clone)]
struct Finger {
    id: i32,
    start: (f64, f64),
    since: Duration,
    grab: Grab,
    /// Recent places with their times.
    trail: Vec<(f64, (f64, f64))>,
}

#[derive(Debug, Default)]
pub struct Home {
    pub apps: Rc<Vec<App>>,
    pub pins: Rc<Vec<Pin>>,
    /// The apps of each category that has any.
    kinds: Vec<(Category, Vec<usize>)>,
    /// Apps that were used last, and when that was.
    pub recents: Vec<(usize, String)>,
    pub now: Option<Now>,
    /// The list has categories.
    pub by_category: bool,
    /// How much room there is.
    room: (f64, f64),
    scroll: f64,
    recents_scroll: f64,
    /// These change with what the rows of the list and of Recents do not tell.
    versions: [u64; 2],
    /// Of the list, or of Recents.
    speed: (f64, f64),
    /// Where the list goes by itself.
    goal: Option<f64>,
    finger: Option<Finger>,
    pointed: Option<Thing>,
    /// What is open, and by which place.
    popup: Option<(Popup, Rect)>,
    /// What the menu is about.
    subject: Option<(Pin, From)>,
    pub carried: Option<Carried>,
    pub fan: Option<Fan>,
}

impl Home {
    pub fn new(apps: Rc<Vec<App>>, pins: Rc<Vec<Pin>>, by_category: bool) -> Self {
        let kinds = Category::ALL.map(|category| {
            let own = apps.iter().enumerate();
            let own = own.filter(|(_, app)| Category::of(app) == category);
            (category, own.map(|(index, _)| index).collect::<Vec<_>>())
        });
        Self {
            kinds: kinds
                .into_iter()
                .filter(|(_, apps)| !apps.is_empty())
                .collect(),
            apps,
            pins,
            by_category,
            ..Self::default()
        }
    }

    // ---- News from elsewhere. These return whether that changes anything. ----

    pub fn set_pins(&mut self, pins: &Rc<Vec<Pin>>) -> bool {
        let is_new = self.pins != *pins;
        if is_new {
            self.pins = pins.clone();
            self.versions[0] += 1;
            // Places may mean something else now.
            self.close_popup();
            self.carried = None;
        }
        is_new
    }

    pub fn set_recents(&mut self, recents: Vec<(usize, String)>) -> bool {
        let is_new = self.recents != recents;
        self.versions[1] += u64::from(is_new);
        self.recents = recents;
        is_new
    }

    pub fn set_room(&mut self, room: (f64, f64)) -> bool {
        let is_new = std::mem::replace(&mut self.room, room) != room;
        // Icons can have another size.
        self.versions = self.versions.map(|version| version + u64::from(is_new));
        is_new
    }

    /// Nobody sees it any more, so the next visit starts at the top.
    pub fn start_over(&mut self) {
        (self.scroll, self.recents_scroll) = (0.0, 0.0);
        (self.speed, self.goal) = ((0.0, 0.0), None);
        (self.finger, self.pointed) = (None, None);
        (self.popup, self.subject) = (None, None);
        (self.carried, self.fan) = (None, None);
    }

    // ---- What there is ----

    /// The place of an app in the list.
    pub fn app(&self, id: &str) -> Option<usize> {
        self.apps.iter().position(|app| app.id == id)
    }

    /// Whether anything of it is installed. A pair needs both.
    fn shows(&self, pin: &Pin) -> bool {
        match pin {
            Pin::Pair(apps) => apps.iter().all(|app| self.app(app).is_some()),
            pin => !self.apps_of(pin).is_empty(),
        }
    }

    /// The apps that a pin stands for.
    pub fn apps_of(&self, pin: &Pin) -> Vec<usize> {
        let known = |ids: &[String]| ids.iter().filter_map(|id| self.app(id)).collect();
        match pin {
            Pin::App(app) => self.app(app).into_iter().collect(),
            Pin::Pair(apps) => known(apps),
            Pin::Group { apps, .. } => known(apps),
            Pin::Category(category) => {
                let own = self.kinds.iter().find(|(kind, _)| kind == category);
                own.map(|(_, apps)| apps.clone()).unwrap_or_default()
            }
        }
    }

    /// The apps in a pinned group.
    pub fn members(&self, pin: usize) -> Vec<usize> {
        let pin = self.pins.get(pin);
        pin.map(|pin| self.apps_of(pin)).unwrap_or_default()
    }

    pub fn name_of(&self, pin: &Pin) -> String {
        let names = |apps: Vec<usize>| {
            let names = apps.iter().map(|app| tapdraw::tidy(&self.apps[*app].name));
            names.collect::<Vec<_>>().join(" + ")
        };
        match pin {
            Pin::App(_) | Pin::Pair(_) => names(self.apps_of(pin)),
            Pin::Group { name, .. } => name.clone(),
            Pin::Category(category) => category.name().into(),
        }
    }

    pub fn popup(&self) -> Option<&Popup> {
        self.popup.as_ref().map(|(popup, _)| popup)
    }

    /// Whether letters are for the name of a group.
    pub fn is_naming(&self) -> bool {
        matches!(self.popup(), Some(Popup::Group { name: Some(_), .. }))
    }

    /// What stands out.
    pub fn is_lit(&self, thing: Thing) -> bool {
        let touched = self.finger.as_ref().map(|finger| finger.grab);
        self.pointed == Some(thing) || touched == Some(Grab::Tap(Some(thing)))
    }

    fn thing_at(&self, places: &Places, pos: (f64, f64)) -> Option<Thing> {
        let find = |things: &[(Thing, Rect)]| {
            let mut things = things.iter();
            things.find(|(_, place)| place.contains(pos)).map(|it| it.0)
        };
        if places.popup.is_some() {
            return find(&places.popup_things);
        }
        for (place, thing) in [
            (places.all_apps, Thing::AllApps),
            (places.categories, Thing::Categories),
            (places.search, Thing::Search),
            (places.pad, Thing::Pad),
        ] {
            if place.contains(pos) {
                return Some(thing);
            }
        }
        let is_shown = places.main.contains(pos) || places.recents_list.contains(pos);
        is_shown.then(|| find(&places.things)).flatten()
    }

    /// What this can be as a pin, and where it is now.
    fn subject(&self, thing: Thing) -> Option<(Pin, From)> {
        let app = |app: usize| Pin::App(self.apps[app].id.clone());
        match thing {
            Thing::App(index) => Some((app(index), From::Elsewhere)),
            Thing::Recent(index) => Some((app(self.recents.get(index)?.0), From::Elsewhere)),
            Thing::Pin(index) => Some((self.pins.get(index)?.clone(), From::Pin(index))),
            Thing::Member(index) => {
                let Some(Popup::Group { pin: group, .. }) = self.popup() else {
                    return None;
                };
                let pin = app(*self.members(*group).get(index)?);
                let from = match (self.pins.get(*group)?, &pin) {
                    (Pin::Group { apps, .. }, Pin::App(id)) => {
                        From::Member(*group, apps.iter().position(|app| app == id)?)
                    }
                    // Nobody can take an app out of its category.
                    _ => From::Elsewhere,
                };
                Some((pin, from))
            }
            _ => None,
        }
    }

    // ---- What shows ----

    /// Whether something is over the lists.
    pub fn is_covered(&self) -> bool {
        self.popup.is_some() || self.carried.is_some() || self.fan.is_some()
    }

    pub fn is_touched(&self) -> bool {
        self.finger.is_some()
    }

    /// How far the lists have moved.
    pub fn scrolls(&self) -> [f64; 2] {
        [self.scroll, self.recents_scroll]
    }

    pub fn versions(&self) -> [u64; 2] {
        self.versions
    }

    /// Whether each of the lists moves or is about to.
    pub fn moves(&self) -> [bool; 2] {
        let grab = self.finger.as_ref().map(|finger| finger.grab);
        let has = |is_it: fn(Grab) -> bool| grab.is_some_and(is_it);
        [
            self.speed.0 != 0.0 || self.goal.is_some() || has(|g| matches!(g, Grab::Scroll(_))),
            self.speed.1 != 0.0 || has(|g| matches!(g, Grab::ScrollRecents(_))),
        ]
    }

    // ---- Fingers and the mouse ----

    pub fn down(&mut self, id: i32, pos: (f64, f64), at: f64, now: Duration) -> Vec<Act> {
        if self.finger.is_some() {
            return Vec::new();
        }
        // A finger on a list that still moves only stops it.
        let was_still = std::mem::take(&mut self.speed) == (0.0, 0.0);
        self.goal = None;
        let places = self.places();
        let thing = self.thing_at(&places, pos).filter(|_| was_still);
        let is_beside = places.popup.is_some_and(|place| !place.contains(pos));
        let mut grab = Grab::Tap(thing);
        let mut acts = vec![Act::Redraw];
        if is_beside {
            acts.extend(self.close_popup());
            grab = Grab::Nothing;
        } else if thing == Some(Thing::Pad) {
            self.fan = Some(Fan::new(pos, self.size(), self.kinds.clone()));
            grab = Grab::Fan;
        }
        self.finger = Some(Finger {
            id,
            start: pos,
            since: now,
            grab,
            trail: vec![(at, pos)],
        });
        acts
    }

    pub fn motion(&mut self, id: i32, pos: (f64, f64), at: f64) -> Vec<Act> {
        let Some(finger) = self.finger.as_mut().filter(|finger| finger.id == id) else {
            return Vec::new();
        };
        finger.trail.retain(|(time, _)| at - time <= TRAIL);
        finger.trail.push((at, pos));
        let (x, y) = (pos.0 - finger.start.0, pos.1 - finger.start.1);
        let (start, mut grab) = (finger.start, finger.grab);
        let mut acts = Vec::new();
        if matches!(grab, Grab::Tap(_)) && x.hypot(y) > SLOP {
            let places = self.places();
            let is_upright = x.abs() <= y.abs();
            grab = if self.popup.is_some() {
                Grab::Nothing
            } else if is_upright && places.main.contains(start) {
                Grab::Scroll(self.scroll)
            } else if is_upright && places.recents.contains(start) {
                Grab::ScrollRecents(self.recents_scroll)
            } else if is_upright {
                Grab::Nothing
            } else {
                acts.push(Act::Grab);
                Grab::Strip
            };
            if let Some(finger) = &mut self.finger {
                (finger.grab, finger.start) = (grab, pos);
            }
            acts.push(Act::Redraw);
            return acts;
        }
        match grab {
            Grab::Scroll(from) => self.scroll = from + start.1 - pos.1,
            Grab::ScrollRecents(from) => self.recents_scroll = from + start.1 - pos.1,
            Grab::Strip => return vec![Act::Drag(x)],
            Grab::Fan => self.fan.iter_mut().for_each(|fan| fan.motion(pos)),
            Grab::Carry => self.carry(pos, x.hypot(y) > SLOP),
            Grab::Tap(_) | Grab::Nothing => return Vec::new(),
        }
        self.stay_inside();
        vec![Act::Redraw]
    }

    pub fn up(&mut self, id: i32, at: f64) -> Vec<Act> {
        let Some(mut finger) = self.finger.take_if(|finger| finger.id == id) else {
            return Vec::new();
        };
        finger.trail.retain(|(time, _)| at - time <= TRAIL);
        let speed = match (finger.trail.first(), finger.trail.last()) {
            (Some((then, from)), Some((_, to))) if at > *then => {
                let seconds = (at - then) / 1000.0;
                ((to.0 - from.0) / seconds, (to.1 - from.1) / seconds)
            }
            _ => (0.0, 0.0),
        };
        let mut acts = vec![Act::Redraw];
        match finger.grab {
            Grab::Scroll(_) => self.speed.0 = -speed.1,
            Grab::ScrollRecents(_) => self.speed.1 = -speed.1,
            Grab::Strip => acts.push(Act::Fling(speed.0)),
            Grab::Fan => {
                let pick = self.fan.take().and_then(|fan| fan.pick);
                acts.extend(pick.map(Act::Start));
            }
            Grab::Carry => acts.extend(self.put_down()),
            Grab::Tap(Some(thing)) => acts.extend(self.tap(thing)),
            Grab::Tap(None) | Grab::Nothing => {}
        }
        acts
    }

    pub fn cancel(&mut self) -> Vec<Act> {
        (self.carried, self.fan) = (None, None);
        match self.finger.take().map(|finger| finger.grab) {
            Some(Grab::Strip) => vec![Act::Fling(0.0)],
            _ => vec![Act::Redraw],
        }
    }

    pub fn point(&mut self, pos: Option<(f64, f64)>) -> Vec<Act> {
        let pointed = pos.and_then(|pos| self.thing_at(&self.places(), pos));
        let is_new = std::mem::replace(&mut self.pointed, pointed) != pointed;
        is_new.then_some(Act::Redraw).into_iter().collect()
    }

    pub fn second_button(&mut self, pos: (f64, f64)) -> Vec<Act> {
        if self.finger.is_some() {
            return Vec::new();
        }
        let places = self.places();
        let things = places.things.iter().chain(&places.popup_things);
        let thing = self.thing_at(&places, pos);
        let place = things.clone().find(|(own, _)| Some(*own) == thing);
        let subject = thing.and_then(|thing| self.subject(thing));
        let mut acts = vec![Act::Redraw];
        acts.extend(self.close_popup());
        if let (Some(subject), Some((_, place))) = (subject, place) {
            self.open_menu(subject, *place);
        }
        acts
    }

    /// The list under the mouse moves.
    pub fn wheel(&mut self, way: f64, pos: (f64, f64)) -> Vec<Act> {
        if self.popup.is_some() {
            return Vec::new();
        }
        self.goal = None;
        if self.places().recents.contains(pos) {
            self.recents_scroll += 4.0 * way;
        } else {
            self.scroll += 4.0 * way;
        }
        self.stay_inside();
        vec![Act::Redraw]
    }

    fn stay_inside(&mut self) {
        let places = self.places();
        let (main, recents) = most(&places);
        self.scroll = self.scroll.clamp(0.0, main);
        self.recents_scroll = self.recents_scroll.clamp(0.0, recents);
    }

    fn tap(&mut self, thing: Thing) -> Vec<Act> {
        match thing {
            Thing::App(app) => vec![Act::Start(app)],
            Thing::Recent(index) => {
                let app = self.recents.get(index).map(|(app, _)| Act::Start(*app));
                app.into_iter().collect()
            }
            Thing::Pin(index) => match self.pins.get(index) {
                Some(Pin::App(app)) => self.app(app).map(Act::Start).into_iter().collect(),
                Some(pin @ Pin::Pair(_)) => match self.apps_of(pin)[..] {
                    [first, second] => vec![Act::Pair([first, second])],
                    _ => Vec::new(),
                },
                Some(_) => {
                    let places = self.places();
                    let mut things = places.things.iter();
                    let place = things.find(|(own, _)| *own == thing);
                    let group = Popup::Group {
                        pin: index,
                        name: None,
                    };
                    self.popup = place.map(|(_, place)| (group, *place));
                    Vec::new()
                }
                None => Vec::new(),
            },
            Thing::Member(index) => {
                let Some(Popup::Group { pin, .. }) = self.popup() else {
                    return Vec::new();
                };
                let app = self.members(*pin).get(index).copied();
                let mut acts = self.close_popup();
                acts.extend(app.map(Act::Start));
                acts
            }
            Thing::GroupName => {
                let pins = self.pins.clone();
                if let Some((Popup::Group { pin, name }, _)) = &mut self.popup {
                    if let Some(Pin::Group { name: old, .. }) = pins.get(*pin) {
                        name.get_or_insert_with(|| old.clone());
                        return vec![Act::Type];
                    }
                }
                Vec::new()
            }
            Thing::Choice(index) => {
                let choice = match self.popup() {
                    Some(Popup::Menu(choices)) => choices.get(index).copied(),
                    _ => None,
                };
                self.popup = None;
                let subject = self.subject.take();
                let done = choice.zip(subject);
                let done = done.map(|(choice, (pin, from))| self.choose(choice, &pin, from));
                done.map(Act::Pins).into_iter().collect()
            }
            Thing::AllApps | Thing::Categories => {
                self.by_category = thing == Thing::Categories;
                let places = self.places();
                self.goal = Some(places.apps_top.min(most(&places).0));
                Vec::new()
            }
            Thing::PinCategory(category) => {
                let pin = Pin::Category(category);
                let mut pins = self.pins.to_vec();
                if let Some(index) = pins.iter().position(|known| *known == pin) {
                    pins.remove(index);
                } else {
                    pins.push(pin);
                }
                vec![Act::Pins(pins)]
            }
            Thing::Search => vec![Act::Search],
            Thing::Pad => Vec::new(),
        }
    }

    // ---- Menus ----

    fn open_menu(&mut self, (pin, from): (Pin, From), by: Rect) {
        let is_pinned = || self.pins.contains(&pin);
        let choices = match (&pin, from) {
            (_, From::Member(..)) => vec![Choice::Remove],
            (_, From::Elsewhere) if is_pinned() => vec![Choice::Unpin],
            (_, From::Elsewhere) => vec![Choice::Pin],
            (Pin::Pair(_), _) => vec![Choice::SwapSides, Choice::Separate, Choice::Unpin],
            (Pin::Group { .. }, _) => vec![Choice::Ungroup, Choice::Unpin],
            _ => vec![Choice::Unpin],
        };
        self.popup = Some((Popup::Menu(choices), by));
        self.subject = Some((pin, from));
    }

    fn choose(&self, choice: Choice, pin: &Pin, from: From) -> Vec<Pin> {
        let own = self.pins.iter().position(|known| known == pin);
        let index = match from {
            From::Pin(index) => index,
            _ => own.unwrap_or(self.pins.len()),
        };
        let subject = (pin, from);
        let apps = |apps: &[String]| apps.iter().cloned().map(Pin::App).collect::<Vec<_>>();
        match (choice, pin) {
            (Choice::Pin, _) => pins::dropped(&self.pins, subject, Drop::At(index), ""),
            (Choice::Remove, _) => pins::dropped(&self.pins, subject, Drop::Unpin, ""),
            (Choice::SwapSides, Pin::Pair([first, second])) => {
                let swapped = Pin::Pair([second.clone(), first.clone()]);
                pins::replaced(&self.pins, index, [swapped])
            }
            (Choice::Separate, Pin::Pair(both)) => {
                pins::replaced(&self.pins, index, self.not_pinned(apps(both)))
            }
            (Choice::Ungroup, Pin::Group { apps: all, .. }) => {
                pins::replaced(&self.pins, index, self.not_pinned(apps(all)))
            }
            _ => pins::replaced(&self.pins, index, []),
        }
    }

    fn not_pinned(&self, mut pins: Vec<Pin>) -> Vec<Pin> {
        pins.retain(|pin| !self.pins.contains(pin));
        pins
    }

    /// A new name for a group counts, too.
    fn close_popup(&mut self) -> Vec<Act> {
        let popup = self.popup.take().map(|(popup, _)| popup);
        self.subject = None;
        let Some(Popup::Group {
            pin,
            name: Some(name),
        }) = popup
        else {
            return Vec::new();
        };
        let mut pins = self.pins.to_vec();
        let mut acts = vec![Act::StopTyping];
        if let Some(Pin::Group { name: old, .. }) = pins.get_mut(pin) {
            if !name.trim().is_empty() && name.trim() != old {
                *old = name.trim().into();
                acts.push(Act::Pins(pins));
            }
        }
        acts
    }

    // ---- Moving something ----

    /// When a finger has held still for long enough to pick something up.
    pub fn deadline(&self) -> Option<Duration> {
        let finger = self.finger.as_ref()?;
        let Grab::Tap(Some(thing)) = finger.grab else {
            return None;
        };
        self.subject(thing)?;
        Some(finger.since + HOLD)
    }

    /// Returns whether that changes anything.
    pub fn wait(&mut self, now: Duration) -> bool {
        if self.deadline().is_none_or(|deadline| now < deadline) {
            return false;
        }
        let Some(finger) = &mut self.finger else {
            return false;
        };
        let (Grab::Tap(Some(thing)), at) = (finger.grab, finger.start) else {
            return false;
        };
        finger.grab = Grab::Carry;
        let places = self.places();
        let mut things = places.things.iter().chain(&places.popup_things);
        let place = things.find(|(own, _)| *own == thing);
        if let (Some((pin, from)), Some((_, by))) = (self.subject(thing), place) {
            self.carried = Some(Carried {
                pin,
                from,
                at,
                has_moved: false,
                drop: None,
                by: *by,
            });
        }
        true
    }

    fn carry(&mut self, pos: (f64, f64), is_away: bool) {
        let Some(mut carried) = self.carried.take() else {
            return;
        };
        carried.at = pos;
        if is_away && !carried.has_moved {
            // Now it needs the pins, and not what was open.
            carried.has_moved = true;
            (self.popup, self.scroll) = (None, 0.0);
        }
        if carried.has_moved {
            let main = self.places().main;
            if main.contains(pos) {
                if pos.1 < main.y + NEAR_END {
                    self.scroll -= ALONG;
                } else if pos.1 > main.y + main.h - NEAR_END {
                    // Only the pins are of any use.
                    let places = self.places();
                    let over = places.pinned_end - main.y - main.h;
                    self.scroll += ALONG.min(over.max(0.0));
                }
                self.stay_inside();
            }
            carried.drop = self.drop_at(pos, &carried);
        }
        self.carried = Some(carried);
    }

    fn drop_at(&self, pos: (f64, f64), carried: &Carried) -> Option<Drop> {
        let places = self.places();
        let main = places.main;
        let is_inside = pos.0 > main.x - 20.0
            && pos.0 < main.right() + 20.0
            && pos.1 > main.y - 20.0
            && pos.1 < places.pinned_end.min(main.y + main.h) + 20.0;
        if !is_inside {
            return (carried.from != From::Elsewhere).then_some(Drop::Unpin);
        }
        let mut tiles = places.things.iter().filter_map(|(thing, place)| {
            let Thing::Pin(index) = thing else {
                return None;
            };
            let is_on = pos.0 >= place.x - 3.0
                && pos.0 <= place.right() + 3.0
                && pos.1 >= place.y - 3.0
                && pos.1 <= place.y + place.h + 3.0;
            is_on.then_some((*index, *place))
        });
        let Some((index, place)) = tiles.next() else {
            return Some(Drop::At(self.pins.len()));
        };
        if carried.from == From::Pin(index) {
            return None;
        }
        let across = (pos.0 - place.x) / place.w;
        let down = (pos.1 - place.y) / place.h;
        let own = &carried.pin;
        let is_app = matches!(own, Pin::App(_));
        let is_middle = across > BESIDE && across < 1.0 - BESIDE;
        match &self.pins[index] {
            Pin::Group { .. } if is_app && is_middle => Some(Drop::Into(index)),
            other @ Pin::App(_) if is_app && is_middle && other != own => {
                if down > 0.5 {
                    Some(Drop::Pair(index))
                } else {
                    Some(Drop::Group(index))
                }
            }
            _ => Some(Drop::At(index + usize::from(across > 0.5))),
        }
    }

    fn put_down(&mut self) -> Vec<Act> {
        let Some(carried) = self.carried.take() else {
            return Vec::new();
        };
        let subject = (carried.pin.clone(), carried.from);
        if !carried.has_moved {
            let acts = self.close_popup();
            self.open_menu(subject, carried.by);
            return acts;
        }
        let Some(drop) = carried.drop else {
            return Vec::new();
        };
        // Apps of one kind say what the group is.
        let kind = |id: &str| self.app(id).map(|app| Category::of(&self.apps[app]));
        let name = match (drop, &carried.pin) {
            (Drop::Group(index), Pin::App(own)) => match &self.pins[index] {
                Pin::App(other) if kind(own) == kind(other) => kind(own),
                _ => None,
            },
            _ => None,
        };
        let name = name.filter(|kind| *kind != Category::Other);
        let name = name.map_or("Group", Category::name);
        let pins = pins::dropped(&self.pins, (&carried.pin, carried.from), drop, name);
        vec![Act::Pins(pins)]
    }

    /// What letting go now would do, in words.
    pub fn hint(&self) -> Option<String> {
        let carried = self.carried.as_ref().filter(|carried| carried.has_moved)?;
        let own = self.name_of(&carried.pin);
        let other = |index: usize| self.name_of(&self.pins[index]);
        Some(match carried.drop? {
            Drop::At(_) if matches!(carried.from, From::Pin(_)) => format!("Move {own}"),
            Drop::At(_) => format!("Pin {own}"),
            Drop::Into(index) => format!("Add {own} to {}", other(index)),
            Drop::Group(index) => format!("Group {} and {own}", other(index)),
            Drop::Pair(index) => format!("Pair {} and {own}", other(index)),
            Drop::Unpin if matches!(carried.from, From::Pin(_)) => format!("Unpin {own}"),
            Drop::Unpin => format!("Remove {own} from group"),
        })
    }

    // ---- Movements that go on by themselves ----

    pub fn is_coasting(&self) -> bool {
        self.speed != (0.0, 0.0) || self.goal.is_some()
    }

    pub fn coast(&mut self, passed: Duration) {
        let passed = passed.as_secs_f64().min(0.04);
        if let Some(goal) = self.goal {
            self.scroll += (goal - self.scroll) * (1.0 - (-GLIDE * passed).exp());
            if (goal - self.scroll).abs() < 0.5 {
                self.scroll = goal;
                self.goal = None;
            }
        }
        let (main, recents) = most(&self.places());
        for (scroll, speed, most) in [
            (&mut self.scroll, &mut self.speed.0, main),
            (&mut self.recents_scroll, &mut self.speed.1, recents),
        ] {
            let wanted = *scroll + *speed * passed;
            *scroll = wanted.clamp(0.0, most);
            *speed *= (-FRICTION * passed).exp();
            if *scroll != wanted || speed.abs() < SLOW {
                *speed = 0.0;
            }
        }
    }

    // ---- Keys, while a popup is open ----

    pub fn key(&mut self, key: Key) -> Vec<Act> {
        if matches!(key, Key::Enter | Key::Escape) {
            if let (Key::Escape, Some((Popup::Group { name, .. }, _))) = (&key, &mut self.popup) {
                // The old name stays.
                if name.take().is_some() {
                    return vec![Act::Redraw, Act::StopTyping];
                }
            }
            let mut acts = self.close_popup();
            acts.push(Act::Redraw);
            return acts;
        }
        if let Some((
            Popup::Group {
                name: Some(name), ..
            },
            _,
        )) = &mut self.popup
        {
            match key {
                Key::Text(text) => name.push_str(&text),
                Key::Back => {
                    name.pop();
                }
                Key::BackWord => {
                    let end = name.trim_end().rfind(char::is_whitespace);
                    name.truncate(end.map_or(0, |end| end + 1));
                }
                _ => {}
            }
            *name = name.chars().take(LONGEST_NAME).collect();
        }
        vec![Act::Redraw]
    }
}

/// How far both lists can go.
fn most(places: &Places) -> (f64, f64) {
    (
        (places.main_height - places.main.h).max(0.0),
        (places.recents_height - places.recents_list.h).max(0.0),
    )
}
