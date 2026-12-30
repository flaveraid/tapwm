//! Home: search bar, pinned apps, and a flat grid of installed apps.
//!
//! Tap launches an app; hold or right-click opens a Pin/Unpin action.
//! All layout and input logic is pure arithmetic so it can be tested without a compositor.

use std::{rc::Rc, time::Duration};

use tap_gesture::{duration_from_millis, Axis, DragGate, Momentum, VelocityTracker2D};
use tapdraw::App;

mod pins;
mod places;
#[cfg(test)]
mod tests;

pub use pins::Pins;
pub use places::{Item, Places, Sizes};

use crate::{
    finder::{Act, Key},
    map::Rect,
};

const HOLD: Duration = tap_gesture::HOLD_CONTEXT;

/// Something interactive on Home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    Search,
    Pinned(usize),
    App(usize),
    MenuAction,
}

/// Pin/Unpin context menu opened by hold or right-click.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Popup {
    pub app: String,
    pub pinned: bool,
}

impl Popup {
    pub fn label(&self) -> &'static str {
        if self.pinned {
            "Unpin"
        } else {
            "Pin"
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    Tap(Option<Thing>),
    Scroll(f64),
    Strip,
    Nothing,
}

#[derive(Debug, Clone)]
struct Finger {
    id: i32,
    gate: DragGate,
    since: Duration,
    grab: Grab,
    trail: VelocityTracker2D,
}

#[derive(Debug, Default)]
pub struct Home {
    pub apps: Rc<Vec<App>>,
    pub pins: Rc<Vec<String>>,
    room: (f64, f64),
    pub scroll: f64,
    speed: Momentum,
    finger: Option<Finger>,
    pointed: Option<Thing>,
    popup: Option<(Popup, Rect)>,
}

impl Home {
    pub fn new(apps: Rc<Vec<App>>, pins: Rc<Vec<String>>) -> Self {
        Self {
            apps,
            pins,
            ..Self::default()
        }
    }

    pub fn set_pins(&mut self, pins: &Rc<Vec<String>>) -> bool {
        let is_new = self.pins != *pins;
        if is_new {
            self.pins = pins.clone();
            self.popup = None;
            self.clamp_scroll();
        }
        is_new
    }

    pub fn set_room(&mut self, room: (f64, f64)) -> bool {
        let is_new = std::mem::replace(&mut self.room, room) != room;
        if is_new {
            self.clamp_scroll();
        }
        is_new
    }

    pub fn start_over(&mut self) {
        self.scroll = 0.0;
        self.speed.stop();
        self.finger = None;
        self.pointed = None;
        self.popup = None;
    }

    pub fn app(&self, id: &str) -> Option<usize> {
        self.apps.iter().position(|app| app.id == id)
    }

    /// Installed pinned apps as `(pin_index, app_index)`.
    pub fn pinned_apps(&self) -> Vec<(usize, usize)> {
        self.pins
            .iter()
            .enumerate()
            .filter_map(|(pin_index, id)| Some((pin_index, self.app(id)?)))
            .collect()
    }

    pub fn popup(&self) -> Option<&Popup> {
        self.popup.as_ref().map(|(popup, _)| popup)
    }

    pub fn is_lit(&self, thing: Thing) -> bool {
        let touched = self.finger.as_ref().and_then(|finger| match finger.grab {
            Grab::Tap(hit) => hit,
            _ => None,
        });
        self.pointed == Some(thing) || touched == Some(thing)
    }

    pub fn is_touched(&self) -> bool {
        self.finger.is_some()
    }

    pub fn is_coasting(&self) -> bool {
        self.speed.is_moving()
    }

    pub fn coast(&mut self, passed: Duration) {
        let most = self.places().max_scroll;
        self.scroll = self.speed.step(self.scroll, most, passed);
    }

    fn clamp_scroll(&mut self) {
        let most = self.places().max_scroll;
        self.scroll = self.scroll.clamp(0.0, most);
    }

    fn hit_at(&self, places: &Places, pos: (f64, f64)) -> Option<Thing> {
        if places.popup.is_some() {
            return places
                .menu_button
                .filter(|rect| rect.contains(pos))
                .map(|_| Thing::MenuAction);
        }
        if places.search.contains(pos) {
            return Some(Thing::Search);
        }
        if !places.list.contains(pos) {
            return None;
        }
        places.items.iter().find_map(|(item, rect)| match item {
            Item::Thing(thing) if rect.contains(pos) => Some(*thing),
            _ => None,
        })
    }

    fn rect_of(&self, places: &Places, thing: Thing) -> Option<Rect> {
        match thing {
            Thing::Search => Some(places.search),
            Thing::MenuAction => places.menu_button,
            _ => places.items.iter().find_map(|(item, rect)| match item {
                Item::Thing(known) if *known == thing => Some(*rect),
                _ => None,
            }),
        }
    }

    fn app_id_for(&self, thing: Thing) -> Option<String> {
        match thing {
            Thing::Pinned(index) => self.pins.get(index).cloned(),
            Thing::App(index) => self.apps.get(index).map(|app| app.id.clone()),
            Thing::Search | Thing::MenuAction => None,
        }
    }

    fn open_popup_for(&mut self, thing: Thing) -> bool {
        let places = self.places();
        let (Some(app), Some(rect)) = (self.app_id_for(thing), self.rect_of(&places, thing)) else {
            return false;
        };
        let pinned = self.pins.contains(&app);
        self.popup = Some((Popup { app, pinned }, rect));
        true
    }

    fn toggle_pin(&mut self, app: &str) -> Vec<String> {
        let mut next = self.pins.as_ref().clone();
        if let Some(pos) = next.iter().position(|id| id == app) {
            next.remove(pos);
        } else {
            next.push(app.to_string());
        }
        next
    }

    fn tap(&mut self, thing: Thing) -> Vec<Act> {
        match thing {
            Thing::Search => vec![Act::Search],
            Thing::Pinned(index) => {
                let Some(id) = self.pins.get(index) else {
                    return Vec::new();
                };
                self.app(id).map(Act::Start).into_iter().collect()
            }
            Thing::App(index) => (index < self.apps.len())
                .then_some(Act::Start(index))
                .into_iter()
                .collect(),
            Thing::MenuAction => {
                let Some((popup, _)) = self.popup.take() else {
                    return Vec::new();
                };
                let next = self.toggle_pin(&popup.app);
                vec![Act::Pins(next)]
            }
        }
    }

    pub fn down(&mut self, id: i32, pos: (f64, f64), at: f64, now: Duration) -> Vec<Act> {
        if self.finger.is_some() {
            return Vec::new();
        }
        let was_still = self.speed.stop() == 0.0;
        let places = self.places();
        let hit = self.hit_at(&places, pos).filter(|_| was_still);
        let is_beside = places.popup.is_some_and(|rect| !rect.contains(pos));
        let grab = if is_beside {
            self.popup = None;
            Grab::Nothing
        } else {
            Grab::Tap(hit)
        };
        let mut trail = VelocityTracker2D::new();
        trail.push(duration_from_millis(at), pos);
        self.finger = Some(Finger {
            id,
            gate: DragGate::standard(pos),
            since: now,
            grab,
            trail,
        });
        vec![Act::Redraw]
    }

    pub fn motion(&mut self, id: i32, pos: (f64, f64), at: f64) -> Vec<Act> {
        let Some(finger) = self.finger.as_mut().filter(|finger| finger.id == id) else {
            return Vec::new();
        };
        finger.trail.push(duration_from_millis(at), pos);
        let (dx, _) = finger.gate.delta(pos);
        let (start, mut grab) = (finger.gate.origin(), finger.grab);
        let mut acts = Vec::new();
        if let Grab::Tap(_) = grab {
            if let Some(axis) = finger.gate.update(pos) {
                let places = self.places();
                grab = if self.popup.is_some() {
                    Grab::Nothing
                } else if axis == Axis::Vertical && places.max_scroll > 0.0 {
                    Grab::Scroll(self.scroll)
                } else if axis == Axis::Horizontal {
                    acts.push(Act::Grab);
                    Grab::Strip
                } else {
                    Grab::Nothing
                };
                if let Some(finger) = &mut self.finger {
                    finger.grab = grab;
                    finger.gate.reset(pos);
                }
                acts.push(Act::Redraw);
                return acts;
            }
        }
        match grab {
            Grab::Scroll(from) => {
                self.scroll = from + start.1 - pos.1;
                self.clamp_scroll();
                vec![Act::Redraw]
            }
            Grab::Strip => vec![Act::Drag(dx)],
            Grab::Tap(_) | Grab::Nothing => Vec::new(),
        }
    }

    pub fn up(&mut self, id: i32, at: f64) -> Vec<Act> {
        let Some(finger) = self.finger.take_if(|finger| finger.id == id) else {
            return Vec::new();
        };
        let speed = finger.trail.velocity(duration_from_millis(at));
        let mut acts = vec![Act::Redraw];
        match finger.grab {
            Grab::Scroll(_) => self.speed.speed = -speed.1,
            Grab::Strip => acts.push(Act::Fling(speed.0)),
            Grab::Tap(Some(thing)) => acts.extend(self.tap(thing)),
            Grab::Tap(None) | Grab::Nothing => {}
        }
        acts
    }

    pub fn cancel(&mut self) -> Vec<Act> {
        match self.finger.take().map(|finger| finger.grab) {
            Some(Grab::Strip) => vec![Act::Fling(0.0)],
            _ => vec![Act::Redraw],
        }
    }

    pub fn point(&mut self, pos: Option<(f64, f64)>) -> Vec<Act> {
        let places = self.places();
        let pointed = pos.and_then(|pos| self.hit_at(&places, pos));
        let is_new = std::mem::replace(&mut self.pointed, pointed) != pointed;
        is_new.then_some(Act::Redraw).into_iter().collect()
    }

    pub fn second_button(&mut self, pos: (f64, f64)) -> Vec<Act> {
        if self.popup.is_some() {
            self.popup = None;
            return vec![Act::Redraw];
        }
        let places = self.places();
        let Some(hit) = self.hit_at(&places, pos) else {
            return Vec::new();
        };
        self.open_popup_for(hit)
            .then_some(Act::Redraw)
            .into_iter()
            .collect()
    }

    pub fn wheel(&mut self, way: f64) -> Vec<Act> {
        let most = self.places().max_scroll;
        let to = (self.scroll + 4.0 * way).clamp(0.0, most);
        let is_new = std::mem::replace(&mut self.scroll, to) != to;
        is_new.then_some(Act::Redraw).into_iter().collect()
    }

    pub fn key(&mut self, key: Key) -> Vec<Act> {
        if key == Key::Escape && self.popup.take().is_some() {
            return vec![Act::Redraw];
        }
        Vec::new()
    }

    pub fn deadline(&self) -> Option<Duration> {
        let finger = self.finger.as_ref()?;
        let Grab::Tap(Some(thing)) = finger.grab else {
            return None;
        };
        matches!(thing, Thing::App(_) | Thing::Pinned(_)).then_some(finger.since + HOLD)
    }

    pub fn wait(&mut self, now: Duration) -> bool {
        if self.deadline().is_none_or(|time| now < time) {
            return false;
        }
        let Some(finger) = &mut self.finger else {
            return false;
        };
        let Grab::Tap(Some(thing)) = finger.grab else {
            return false;
        };
        finger.grab = Grab::Nothing;
        self.open_popup_for(thing)
    }
}
