//! Home: a rearrangeable 12-column widget grid with Clock, Weather, Search, Fan, Buttons, and
//! Apps containers (Pinned, All apps with custom groups, Categories, single Category, Recents) in
//! icon view or list view.
//!
//! All layout and interaction logic is pure arithmetic so it can be tested without a compositor.
//! All lengths are in logical pixels.

use std::{collections::HashMap, rc::Rc, time::Duration};

use tap_gesture::{duration_from_millis, Axis, DragGate, Momentum, VelocityTracker2D};
use tapdraw::App;

mod category;
mod fan;
mod layout;
mod pins;
mod places;
#[cfg(test)]
mod tests;

pub use category::Category;
pub use fan::Fan;
pub use layout::{
    default_widgets, AppGroup, AppsSource, ButtonAction, HomeStore, Layout, ViewMode, Widget,
    WidgetKind, DEFAULT_ROWS, GRID_COLS,
};
pub use pins::{Drop, From, Pin, Pins};
pub use places::{EditBar, GridMetrics, ListLayout, PlacedWidget, Places, Title, What};

use crate::{
    clock::Now,
    finder::{Act, Key},
    map::Rect,
    weather::WeatherState,
};

/// How long to hold something until it can be moved or opens its menu.
const HOLD: Duration = tap_gesture::HOLD_CONTEXT;
/// The part of the way to where a list glides that completes after a second.
const GLIDE: f64 = 12.0;
/// At the horizontal sides of a pinned tile, a drop goes beside it instead of onto it.
const BESIDE: f64 = 0.2;
/// This close to the upper or lower edge, a list scrolls along with a dragged item.
const NEAR_END: f64 = 36.0;
const ALONG: f64 = 7.0;
const LONGEST_NAME: usize = 40;

/// Something interactive on Home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    App(usize),
    Pin(usize),
    /// A custom group (folder) in the All apps container.
    AllGroup(usize),
    Recent(usize),
    /// A member inside the open group popup.
    Member(usize),
    GroupName,
    /// An entry inside a context menu popup.
    Choice(usize),
    PinCategory(Category),
    Search,
    Pad,
    Clock,
    Weather,
    Button(u32),
    // ---- Edit mode controls ----
    EditAdd,
    EditReset,
    EditDone,
    Widget(u32),
    WidgetRemove(u32),
    WidgetResize(u32),
    WidgetView(u32),
    AddOption(usize),
    OptionItem(usize),
}

/// What a context menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Pin,
    Unpin,
    SwapSides,
    Separate,
    Ungroup,
    Remove,
    EditHome,
    RefreshWeather,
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
            Self::EditHome => "Edit Home",
            Self::RefreshWeather => "Refresh weather",
        }
    }
}

/// Which group an open group popup represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKind {
    Pin(usize),
    All(usize),
}

/// An option inside the Edit mode widget options popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WidgetOption {
    SetView(ViewMode),
    SetSource(AppsSource),
    SetAction(ButtonAction),
    RemoveWidget,
}

impl WidgetOption {
    pub fn label(&self) -> String {
        match self {
            Self::SetView(view) => format!("View: {}", view.label()),
            Self::SetSource(source) => format!("Show: {}", source.label()),
            Self::SetAction(action) => format!("Action: {}", action.label()),
            Self::RemoveWidget => "Remove widget".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Popup {
    Menu(Vec<Choice>),
    Group {
        kind: GroupKind,
        /// The new name while someone is typing it.
        name: Option<String>,
    },
    AddWidget(Vec<WidgetKind>),
    WidgetOptions {
        widget: u32,
        items: Vec<WidgetOption>,
    },
}

/// What a context menu acts on.
#[derive(Debug, Clone, PartialEq)]
enum Subject {
    Pin(Pin, From),
    AllApp(String),
    AllGroup(usize),
    AllMember { group: usize, app: String },
    Home,
    Weather,
}

/// Where a dragged app/pin originated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarryOrigin {
    Pin(From),
    AllGroupMember(usize, usize),
    Elsewhere,
}

/// What letting go of a dragged app/pin would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropTarget {
    Pinned(Drop),
    AllGroupNew { target_app: String },
    AllGroupInto { group: usize },
    AllGroupRemove { group: usize },
}

/// Something picked up by a finger in normal mode.
#[derive(Debug, Clone, PartialEq)]
pub struct Carried {
    pub pin: Pin,
    pub origin: CarryOrigin,
    pub at: (f64, f64),
    pub has_moved: bool,
    pub target: Option<DropTarget>,
    by: Rect,
}

impl Carried {
    pub fn from_pin(&self) -> From {
        match self.origin {
            CarryOrigin::Pin(from) => from,
            _ => From::Elsewhere,
        }
    }
}

/// Active drag or resize of a widget in Edit mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EditDrag {
    Move {
        widget: u32,
        /// Cursor offset in cells from the widget's top-left corner.
        offset: (f64, f64),
        target: (usize, usize),
        span: (usize, usize),
    },
    Resize {
        widget: u32,
        origin: (usize, usize),
        target_span: (usize, usize),
    },
}

#[derive(Debug, Default)]
struct ListState {
    scroll: f64,
    speed: Momentum,
    goal: Option<f64>,
    version: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    Tap(Option<(Option<u32>, Thing)>),
    /// Scrolling an Apps container widget.
    ScrollList(u32, f64),
    /// Scrolling the outer Home grid when widgets exceed the screen height.
    ScrollGrid(f64),
    /// Swiping sideways back to the window strip.
    Strip,
    Carry,
    Fan,
    EditMove(u32),
    EditResize(u32),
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
    pub pins: Rc<Vec<Pin>>,
    pub layout: Rc<Layout>,
    /// Installed apps grouped by freedesktop category.
    kinds: Vec<(Category, Vec<usize>)>,
    /// Recently used apps without an open window, and relative age text.
    pub recents: Vec<(usize, String)>,
    pub now: Option<Now>,
    pub weather: WeatherState,
    pub editing: bool,
    pub edit_drag: Option<EditDrag>,
    /// Logical surface size `(width, height)`.
    room: (f64, f64),
    /// Scroll state keyed by widget id.
    lists: HashMap<u32, ListState>,
    grid_scroll: f64,
    grid_speed: Momentum,
    finger: Option<Finger>,
    pointed: Option<(Option<u32>, Thing)>,
    /// Active popup and the rect it anchors near.
    popup: Option<(Popup, Rect)>,
    subject: Option<Subject>,
    pub carried: Option<Carried>,
    pub fan: Option<Fan>,
}

impl Home {
    pub fn new(apps: Rc<Vec<App>>, pins: Rc<Vec<Pin>>, layout: Rc<Layout>) -> Self {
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
            layout,
            ..Self::default()
        }
    }

    // ---- External updates ----

    pub fn set_pins(&mut self, pins: &Rc<Vec<Pin>>) -> bool {
        let is_new = self.pins != *pins;
        if is_new {
            self.pins = pins.clone();
            self.bump_all_versions();
            if matches!(
                self.popup(),
                Some(Popup::Group {
                    kind: GroupKind::Pin(_),
                    ..
                })
            ) {
                self.close_popup();
            }
            self.carried = None;
        }
        is_new
    }

    pub fn set_layout(&mut self, layout: &Rc<Layout>) -> bool {
        let is_new = self.layout != *layout;
        if is_new {
            self.layout = layout.clone();
            self.lists
                .retain(|id, _| self.layout.widgets.iter().any(|w| w.id == *id));
            self.bump_all_versions();
            if matches!(
                self.popup(),
                Some(Popup::Group {
                    kind: GroupKind::All(_),
                    ..
                }) | Some(Popup::WidgetOptions { .. })
            ) {
                self.close_popup();
            }
            self.edit_drag = None;
        }
        is_new
    }

    pub fn set_weather(&mut self, weather: WeatherState) -> bool {
        let is_new = self.weather != weather;
        if is_new {
            self.weather = weather;
        }
        is_new
    }

    pub fn set_recents(&mut self, recents: Vec<(usize, String)>) -> bool {
        let is_new = self.recents != recents;
        if is_new {
            self.recents = recents;
            let ids: Vec<u32> = self
                .layout
                .widgets
                .iter()
                .filter(|w| {
                    matches!(
                        w.kind,
                        WidgetKind::Apps {
                            source: AppsSource::Recents,
                            ..
                        }
                    )
                })
                .map(|w| w.id)
                .collect();
            for id in ids {
                self.bump_version(id);
            }
        }
        is_new
    }

    pub fn set_room(&mut self, room: (f64, f64)) -> bool {
        let is_new = std::mem::replace(&mut self.room, room) != room;
        if is_new {
            self.bump_all_versions();
        }
        is_new
    }

    /// Reset transient state when leaving Home.
    pub fn start_over(&mut self) {
        self.grid_scroll = 0.0;
        self.grid_speed.stop();
        for state in self.lists.values_mut() {
            state.scroll = 0.0;
            state.speed.stop();
            state.goal = None;
        }
        (self.finger, self.pointed) = (None, None);
        (self.popup, self.subject) = (None, None);
        (self.carried, self.fan) = (None, None);
        self.editing = false;
        self.edit_drag = None;
    }

    // ---- Queries ----

    pub fn app(&self, id: &str) -> Option<usize> {
        self.apps.iter().position(|app| app.id == id)
    }

    pub fn category_apps(&self, category: Category) -> Vec<usize> {
        self.kinds
            .iter()
            .find(|(kind, _)| *kind == category)
            .map(|(_, apps)| apps.clone())
            .unwrap_or_default()
    }

    pub(crate) fn shows(&self, pin: &Pin) -> bool {
        match pin {
            Pin::Pair(apps) => apps.iter().all(|app| self.app(app).is_some()),
            pin => !self.apps_of(pin).is_empty(),
        }
    }

    pub fn apps_of(&self, pin: &Pin) -> Vec<usize> {
        let known = |ids: &[String]| ids.iter().filter_map(|id| self.app(id)).collect();
        match pin {
            Pin::App(app) => self.app(app).into_iter().collect(),
            Pin::Pair(apps) => known(apps),
            Pin::Group { apps, .. } => known(apps),
            Pin::Category(category) => self.category_apps(*category),
        }
    }

    /// Visible top-level items in the All apps container (custom groups first, then ungrouped apps).
    pub fn all_items(&self) -> Vec<Thing> {
        let mut items = Vec::new();
        for (index, group) in self.layout.all_groups.iter().enumerate() {
            if group.apps.iter().any(|id| self.app(id).is_some()) {
                items.push(Thing::AllGroup(index));
            }
        }
        for (index, app) in self.apps.iter().enumerate() {
            if self.layout.group_of_app(&app.id).is_none() {
                items.push(Thing::App(index));
            }
        }
        items
    }

    pub fn all_group_apps(&self, group: usize) -> Vec<usize> {
        let Some(entry) = self.layout.all_groups.get(group) else {
            return Vec::new();
        };
        entry.apps.iter().filter_map(|id| self.app(id)).collect()
    }

    pub fn members(&self, kind: GroupKind) -> Vec<usize> {
        match kind {
            GroupKind::Pin(index) => self
                .pins
                .get(index)
                .map(|pin| self.apps_of(pin))
                .unwrap_or_default(),
            GroupKind::All(index) => self.all_group_apps(index),
        }
    }

    pub fn group_name(&self, kind: GroupKind) -> String {
        match kind {
            GroupKind::Pin(index) => self
                .pins
                .get(index)
                .map(|pin| self.name_of(pin))
                .unwrap_or_default(),
            GroupKind::All(index) => self
                .layout
                .all_groups
                .get(index)
                .map(|g| g.name.clone())
                .unwrap_or_default(),
        }
    }

    pub fn can_rename_group(&self, kind: GroupKind) -> bool {
        match kind {
            GroupKind::Pin(index) => matches!(self.pins.get(index), Some(Pin::Group { .. })),
            GroupKind::All(index) => index < self.layout.all_groups.len(),
        }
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

    pub fn is_naming(&self) -> bool {
        matches!(self.popup(), Some(Popup::Group { name: Some(_), .. }))
    }

    pub fn is_lit(&self, thing: Thing) -> bool {
        let touched = self.finger.as_ref().and_then(|finger| match finger.grab {
            Grab::Tap(hit) => hit.map(|(_, t)| t),
            _ => None,
        });
        self.pointed.map(|(_, t)| t) == Some(thing) || touched == Some(thing)
    }

    pub fn is_covered(&self) -> bool {
        self.popup.is_some()
            || self.carried.is_some()
            || self.fan.is_some()
            || self.editing
            || self.edit_drag.is_some()
    }

    pub fn is_touched(&self) -> bool {
        self.finger.is_some()
    }

    pub fn scroll_of(&self, widget: u32) -> f64 {
        self.lists.get(&widget).map_or(0.0, |s| s.scroll)
    }

    pub fn version_of(&self, widget: u32) -> u64 {
        self.lists.get(&widget).map_or(0, |s| s.version)
    }

    pub fn moves_widget(&self, widget: u32) -> bool {
        let grabbed = self
            .finger
            .as_ref()
            .is_some_and(|f| matches!(f.grab, Grab::ScrollList(id, _) if id == widget));
        self.lists
            .get(&widget)
            .is_some_and(|s| s.speed.is_moving() || s.goal.is_some())
            || grabbed
    }

    fn bump_version(&mut self, widget: u32) {
        self.lists.entry(widget).or_default().version += 1;
    }

    fn bump_all_versions(&mut self) {
        for widget in &self.layout.widgets {
            if matches!(widget.kind, WidgetKind::Apps { .. }) {
                self.lists.entry(widget.id).or_default().version += 1;
            }
        }
    }

    fn widget_source(&self, widget: u32) -> Option<AppsSource> {
        match self.layout.widget(widget)?.kind {
            WidgetKind::Apps { source, .. } => Some(source),
            _ => None,
        }
    }

    fn hit_at(&self, places: &Places, pos: (f64, f64)) -> Option<(Option<u32>, Thing)> {
        if places.popup.is_some() {
            return places
                .popup_things
                .iter()
                .find(|(_, r)| r.contains(pos))
                .map(|(t, _)| (None, *t));
        }
        // Widget controls/buttons/handles sit before generic container body hits.
        for (thing, rect) in &places.widget_things {
            if rect.contains(pos) {
                return Some((None, *thing));
            }
        }
        for (widget, thing, rect) in &places.list_things {
            if rect.contains(pos) {
                return Some((Some(*widget), *thing));
            }
        }
        None
    }

    fn rect_of(&self, places: &Places, hit: (Option<u32>, Thing)) -> Option<Rect> {
        if places.popup.is_some() {
            return places
                .popup_things
                .iter()
                .find(|(t, _)| *t == hit.1)
                .map(|(_, r)| *r);
        }
        if let Some(widget) = hit.0 {
            return places
                .list_things
                .iter()
                .find(|(w, t, _)| *w == widget && *t == hit.1)
                .map(|(_, _, r)| *r);
        }
        places
            .widget_things
            .iter()
            .find(|(t, _)| *t == hit.1)
            .map(|(_, r)| *r)
    }

    fn subject_for(&self, (widget, thing): (Option<u32>, Thing)) -> Option<Subject> {
        let app_pin = |idx: usize| Pin::App(self.apps[idx].id.clone());
        match thing {
            Thing::App(index) => {
                let source = widget.and_then(|id| self.widget_source(id));
                if source == Some(AppsSource::All) {
                    Some(Subject::AllApp(self.apps[index].id.clone()))
                } else {
                    Some(Subject::Pin(app_pin(index), From::Elsewhere))
                }
            }
            Thing::Recent(index) => Some(Subject::Pin(
                app_pin(self.recents.get(index)?.0),
                From::Elsewhere,
            )),
            Thing::Pin(index) => Some(Subject::Pin(
                self.pins.get(index)?.clone(),
                From::Pin(index),
            )),
            Thing::AllGroup(index) => {
                (index < self.layout.all_groups.len()).then_some(Subject::AllGroup(index))
            }
            Thing::Member(index) => {
                let Popup::Group { kind, .. } = self.popup()? else {
                    return None;
                };
                let app_idx = *self.members(*kind).get(index)?;
                let app_id = self.apps[app_idx].id.clone();
                match kind {
                    GroupKind::Pin(group) => {
                        let pin = Pin::App(app_id.clone());
                        let from = match self.pins.get(*group)? {
                            Pin::Group { apps, .. } => {
                                From::Member(*group, apps.iter().position(|id| id == &app_id)?)
                            }
                            _ => From::Elsewhere,
                        };
                        Some(Subject::Pin(pin, from))
                    }
                    GroupKind::All(group) => Some(Subject::AllMember {
                        group: *group,
                        app: app_id,
                    }),
                }
            }
            Thing::Weather => Some(Subject::Weather),
            Thing::Clock => Some(Subject::Home),
            _ => None,
        }
    }

    fn is_draggable(&self, hit: (Option<u32>, Thing)) -> bool {
        matches!(
            self.subject_for(hit),
            Some(Subject::Pin(_, _) | Subject::AllApp(_) | Subject::AllMember { .. })
        )
    }

    fn stop_all_motion(&mut self) -> bool {
        let mut was_still = self.grid_speed.stop() == 0.0;
        for state in self.lists.values_mut() {
            was_still &= state.speed.stop() == 0.0;
            state.goal = None;
        }
        was_still
    }

    // ---- Pointer and touch input ----

    pub fn down(&mut self, id: i32, pos: (f64, f64), at: f64, now: Duration) -> Vec<Act> {
        if self.finger.is_some() {
            return Vec::new();
        }
        let was_still = self.stop_all_motion();
        let places = self.places();
        let hit = self.hit_at(&places, pos).filter(|_| was_still);
        let is_beside = places.popup.is_some_and(|place| !place.contains(pos));
        let mut grab = Grab::Tap(hit);
        let mut acts = vec![Act::Redraw];

        if is_beside {
            acts.extend(self.close_popup());
            grab = Grab::Nothing;
        } else if !self.editing {
            if let Some((_, Thing::Pad)) = hit {
                self.fan = Some(Fan::new(pos, self.size(), self.kinds.clone()));
                grab = Grab::Fan;
            }
        }

        let mut trail = VelocityTracker2D::new();
        trail.push(duration_from_millis(at), pos);
        self.finger = Some(Finger {
            id,
            gate: DragGate::standard(pos),
            since: now,
            grab,
            trail,
        });
        acts
    }

    pub fn motion(&mut self, id: i32, pos: (f64, f64), at: f64) -> Vec<Act> {
        let Some(finger) = self.finger.as_mut().filter(|finger| finger.id == id) else {
            return Vec::new();
        };
        finger.trail.push(duration_from_millis(at), pos);
        let (x, _) = finger.gate.delta(pos);
        let (start, mut grab) = (finger.gate.origin(), finger.grab);
        let mut acts = Vec::new();

        if let Grab::Tap(hit) = grab {
            if let Some(axis) = finger.gate.update(pos) {
                let places = self.places();
                let is_upright = axis == Axis::Vertical;
                grab = if self.popup.is_some() {
                    Grab::Nothing
                } else if self.editing {
                    match hit.map(|(_, t)| t) {
                        Some(Thing::WidgetResize(wid)) => {
                            self.begin_edit_resize(wid);
                            self.update_edit_resize(wid, pos);
                            Grab::EditResize(wid)
                        }
                        Some(Thing::Widget(wid)) => {
                            self.begin_edit_move(wid, start, &places);
                            self.update_edit_move(wid, pos);
                            Grab::EditMove(wid)
                        }
                        _ if is_upright && places.grid_max_scroll > 0.0 => {
                            Grab::ScrollGrid(self.grid_scroll)
                        }
                        _ => Grab::Nothing,
                    }
                } else if is_upright {
                    if let Some(list) = places.lists.iter().find(|l| l.card.contains(start)) {
                        Grab::ScrollList(list.widget, self.scroll_of(list.widget))
                    } else if places.grid_max_scroll > 0.0 {
                        Grab::ScrollGrid(self.grid_scroll)
                    } else {
                        Grab::Nothing
                    }
                } else {
                    acts.push(Act::Grab);
                    Grab::Strip
                };
                if let Some(finger) = &mut self.finger {
                    finger.grab = grab;
                    finger.gate.reset(pos);
                }
                acts.push(Act::Redraw);
                return acts;
            }
        }

        let is_away = matches!(grab, Grab::Carry) && finger.gate.update(pos).is_some();
        match grab {
            Grab::ScrollList(widget, from) => {
                let state = self.lists.entry(widget).or_default();
                state.scroll = from + start.1 - pos.1;
            }
            Grab::ScrollGrid(from) => self.grid_scroll = from + start.1 - pos.1,
            Grab::Strip => return vec![Act::Drag(x)],
            Grab::Fan => self.fan.iter_mut().for_each(|fan| fan.motion(pos)),
            Grab::Carry => self.carry(pos, is_away),
            Grab::EditMove(widget) => self.update_edit_move(widget, pos),
            Grab::EditResize(widget) => self.update_edit_resize(widget, pos),
            Grab::Tap(_) | Grab::Nothing => return Vec::new(),
        }
        self.stay_inside();
        vec![Act::Redraw]
    }

    pub fn up(&mut self, id: i32, at: f64) -> Vec<Act> {
        let Some(finger) = self.finger.take_if(|finger| finger.id == id) else {
            return Vec::new();
        };
        let speed = finger.trail.velocity(duration_from_millis(at));
        let mut acts = vec![Act::Redraw];
        match finger.grab {
            Grab::ScrollList(widget, _) => {
                self.lists.entry(widget).or_default().speed.speed = -speed.1;
            }
            Grab::ScrollGrid(_) => self.grid_speed.speed = -speed.1,
            Grab::Strip => acts.push(Act::Fling(speed.0)),
            Grab::Fan => {
                let pick = self.fan.take().and_then(|fan| fan.pick);
                acts.extend(pick.map(Act::Start));
            }
            Grab::Carry => acts.extend(self.put_down()),
            Grab::EditMove(_) | Grab::EditResize(_) => acts.extend(self.finish_edit_drag()),
            Grab::Tap(Some(hit)) => acts.extend(self.tap(hit)),
            Grab::Tap(None) | Grab::Nothing => {}
        }
        acts
    }

    pub fn cancel(&mut self) -> Vec<Act> {
        (self.carried, self.fan, self.edit_drag) = (None, None, None);
        match self.finger.take().map(|finger| finger.grab) {
            Some(Grab::Strip) => vec![Act::Fling(0.0)],
            _ => vec![Act::Redraw],
        }
    }

    pub fn point(&mut self, pos: Option<(f64, f64)>) -> Vec<Act> {
        let pointed = pos.and_then(|pos| self.hit_at(&self.places(), pos));
        let is_new = std::mem::replace(&mut self.pointed, pointed) != pointed;
        is_new.then_some(Act::Redraw).into_iter().collect()
    }

    pub fn second_button(&mut self, pos: (f64, f64)) -> Vec<Act> {
        if self.finger.is_some() {
            return Vec::new();
        }
        let places = self.places();
        let hit = self.hit_at(&places, pos);
        let mut acts = vec![Act::Redraw];
        acts.extend(self.close_popup());
        if self.editing {
            return acts;
        }
        if let Some(hit) = hit {
            if let (Some(subject), Some(rect)) = (self.subject_for(hit), self.rect_of(&places, hit))
            {
                self.open_menu(subject, rect);
                return acts;
            }
        }
        // Right-clicking empty space always offers Edit Home as a failsafe.
        let rect = Rect {
            x: pos.0,
            y: pos.1,
            w: 1.0,
            h: 1.0,
        };
        self.open_menu(Subject::Home, rect);
        acts
    }

    pub fn wheel(&mut self, way: f64, pos: (f64, f64)) -> Vec<Act> {
        if self.popup.is_some() {
            return Vec::new();
        }
        let places = self.places();
        if !self.editing {
            if let Some(list) = places.lists.iter().find(|l| l.card.contains(pos)) {
                let state = self.lists.entry(list.widget).or_default();
                state.goal = None;
                state.scroll += 4.0 * way;
                self.stay_inside();
                return vec![Act::Redraw];
            }
        }
        self.grid_scroll += 4.0 * way;
        self.stay_inside();
        vec![Act::Redraw]
    }

    fn stay_inside(&mut self) {
        let places = self.places();
        self.grid_scroll = self.grid_scroll.clamp(0.0, places.grid_max_scroll);
        for list in &places.lists {
            let max = (list.height - list.list.h).max(0.0);
            if let Some(state) = self.lists.get_mut(&list.widget) {
                state.scroll = state.scroll.clamp(0.0, max);
            }
        }
    }

    fn tap(&mut self, hit: (Option<u32>, Thing)) -> Vec<Act> {
        let (_, thing) = hit;
        match thing {
            Thing::App(app) => vec![Act::Start(app)],
            Thing::Recent(index) => self
                .recents
                .get(index)
                .map(|(app, _)| Act::Start(*app))
                .into_iter()
                .collect(),
            Thing::Pin(index) => match self.pins.get(index) {
                Some(Pin::App(app)) => self.app(app).map(Act::Start).into_iter().collect(),
                Some(pin @ Pin::Pair(_)) => match self.apps_of(pin)[..] {
                    [first, second] => vec![Act::Pair([first, second])],
                    _ => Vec::new(),
                },
                Some(_) => {
                    let places = self.places();
                    let rect = self.rect_of(&places, hit);
                    let group = Popup::Group {
                        kind: GroupKind::Pin(index),
                        name: None,
                    };
                    self.popup = rect.map(|r| (group, r));
                    Vec::new()
                }
                None => Vec::new(),
            },
            Thing::AllGroup(index) => {
                let places = self.places();
                let rect = self.rect_of(&places, hit);
                let group = Popup::Group {
                    kind: GroupKind::All(index),
                    name: None,
                };
                self.popup = rect.map(|r| (group, r));
                Vec::new()
            }
            Thing::Member(index) => {
                let Some(Popup::Group { kind, .. }) = self.popup() else {
                    return Vec::new();
                };
                let app = self.members(*kind).get(index).copied();
                let mut acts = self.close_popup();
                acts.extend(app.map(Act::Start));
                acts
            }
            Thing::GroupName => {
                let Some((Popup::Group { kind, name }, _)) = &self.popup else {
                    return Vec::new();
                };
                let kind = *kind;
                if name.is_some() || !self.can_rename_group(kind) {
                    return Vec::new();
                }
                let current = self.group_name(kind);
                if let Some((Popup::Group { name, .. }, _)) = &mut self.popup {
                    *name = Some(current);
                    return vec![Act::Type];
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
                match (choice, subject) {
                    (Some(Choice::EditHome), _) => {
                        self.toggle_edit();
                        Vec::new()
                    }
                    (Some(Choice::RefreshWeather), _) => vec![Act::RefreshWeather],
                    (Some(choice), Some(subject)) => self.choose(choice, subject),
                    _ => Vec::new(),
                }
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
            Thing::Weather => vec![Act::RefreshWeather],
            Thing::Clock => Vec::new(),
            Thing::Button(id) => {
                let Some(Widget {
                    kind: WidgetKind::Button { action },
                    ..
                }) = self.layout.widget(id)
                else {
                    return Vec::new();
                };
                if *action == ButtonAction::Edit {
                    self.toggle_edit();
                    Vec::new()
                } else {
                    vec![Act::Button(action.clone())]
                }
            }
            Thing::Pad => Vec::new(),
            // ---- Edit mode actions ----
            Thing::EditDone => {
                self.toggle_edit();
                Vec::new()
            }
            Thing::EditReset => {
                let mut layout = (*self.layout).clone();
                layout.reset();
                self.grid_scroll = 0.0;
                self.set_layout(&Rc::new(layout.clone()));
                vec![Act::Layout(layout)]
            }
            Thing::EditAdd => {
                let places = self.places();
                let anchor = places.edit_bar.map(|b| b.add).unwrap_or(Rect {
                    x: 16.0,
                    y: 48.0,
                    w: 120.0,
                    h: 40.0,
                });
                let kinds = self.layout.available_add_kinds();
                self.popup = Some((Popup::AddWidget(kinds), anchor));
                Vec::new()
            }
            Thing::AddOption(index) => {
                let kind = match self.popup() {
                    Some(Popup::AddWidget(kinds)) => kinds.get(index).cloned(),
                    _ => None,
                };
                self.popup = None;
                let Some(kind) = kind else {
                    return Vec::new();
                };
                let mut layout = (*self.layout).clone();
                if let Some(new_id) = layout.add_widget(kind) {
                    self.set_layout(&Rc::new(layout.clone()));
                    let places = self.places();
                    if let Some(rect) = places.widget_rect(new_id) {
                        let (_, height) = self.size();
                        if rect.y + rect.h > height {
                            self.grid_scroll += rect.y + rect.h - height;
                        } else if rect.y < 0.0 {
                            self.grid_scroll += rect.y;
                        }
                        self.stay_inside();
                    }
                    vec![Act::Layout(layout)]
                } else {
                    Vec::new()
                }
            }
            Thing::WidgetRemove(id) => {
                let mut layout = (*self.layout).clone();
                if layout.remove_widget(id) {
                    self.set_layout(&Rc::new(layout.clone()));
                    self.stay_inside();
                    vec![Act::Layout(layout)]
                } else {
                    Vec::new()
                }
            }
            Thing::WidgetView(id) => {
                let Some(Widget {
                    kind: WidgetKind::Apps { view, .. },
                    ..
                }) = self.layout.widget(id)
                else {
                    return Vec::new();
                };
                let next = view.toggle();
                let mut layout = (*self.layout).clone();
                if layout.set_widget_view(id, next) {
                    self.set_layout(&Rc::new(layout.clone()));
                    vec![Act::Layout(layout)]
                } else {
                    Vec::new()
                }
            }
            Thing::Widget(id) => {
                let places = self.places();
                let Some(rect) = places.widget_rect(id) else {
                    return Vec::new();
                };
                let items = self.widget_options(id);
                self.popup = Some((Popup::WidgetOptions { widget: id, items }, rect));
                Vec::new()
            }
            Thing::OptionItem(index) => {
                let (widget, option) = match self.popup() {
                    Some(Popup::WidgetOptions { widget, items }) => {
                        (*widget, items.get(index).cloned())
                    }
                    _ => return Vec::new(),
                };
                self.popup = None;
                let Some(option) = option else {
                    return Vec::new();
                };
                let mut layout = (*self.layout).clone();
                let changed = match option {
                    WidgetOption::SetView(view) => layout.set_widget_view(widget, view),
                    WidgetOption::SetSource(source) => layout.set_widget_source(widget, source),
                    WidgetOption::SetAction(action) => layout.set_button_action(widget, action),
                    WidgetOption::RemoveWidget => layout.remove_widget(widget),
                };
                if changed {
                    self.set_layout(&Rc::new(layout.clone()));
                    vec![Act::Layout(layout)]
                } else {
                    Vec::new()
                }
            }
            Thing::WidgetResize(_) => Vec::new(),
        }
    }

    pub fn toggle_edit(&mut self) {
        self.editing = !self.editing;
        self.edit_drag = None;
        self.carried = None;
        self.fan = None;
        self.close_popup();
        self.bump_all_versions();
    }

    fn widget_options(&self, id: u32) -> Vec<WidgetOption> {
        let Some(widget) = self.layout.widget(id) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        match &widget.kind {
            WidgetKind::Apps { view, .. } => {
                items.push(WidgetOption::SetView(view.toggle()));
                for source in self.layout.unused_sources() {
                    items.push(WidgetOption::SetSource(source));
                }
            }
            WidgetKind::Button { action } => {
                for preset in ButtonAction::presets() {
                    if preset != *action {
                        items.push(WidgetOption::SetAction(preset));
                    }
                }
            }
            _ => {}
        }
        items.push(WidgetOption::RemoveWidget);
        items
    }

    // ---- Menus ----

    fn open_menu(&mut self, subject: Subject, by: Rect) {
        let choices = match &subject {
            Subject::Pin(pin, from) => {
                let is_pinned = self.pins.contains(pin);
                match (pin, from) {
                    (_, From::Member(..)) => vec![Choice::Remove],
                    (_, From::Elsewhere) if is_pinned => vec![Choice::Unpin],
                    (_, From::Elsewhere) => vec![Choice::Pin],
                    (Pin::Pair(_), _) => vec![Choice::SwapSides, Choice::Separate, Choice::Unpin],
                    (Pin::Group { .. }, _) => vec![Choice::Ungroup, Choice::Unpin],
                    _ => vec![Choice::Unpin],
                }
            }
            Subject::AllApp(id) => {
                if self.pins.contains(&Pin::App(id.clone())) {
                    vec![Choice::Unpin]
                } else {
                    vec![Choice::Pin]
                }
            }
            Subject::AllGroup(_) => vec![Choice::Ungroup],
            Subject::AllMember { app, .. } => {
                let pin = Pin::App(app.clone());
                if self.pins.contains(&pin) {
                    vec![Choice::Remove, Choice::Unpin]
                } else {
                    vec![Choice::Remove, Choice::Pin]
                }
            }
            Subject::Home => vec![Choice::EditHome],
            Subject::Weather => vec![Choice::RefreshWeather, Choice::EditHome],
        };
        self.popup = Some((Popup::Menu(choices), by));
        self.subject = Some(subject);
    }

    fn choose(&mut self, choice: Choice, subject: Subject) -> Vec<Act> {
        match subject {
            Subject::Pin(pin, from) => {
                let pins = self.choose_pin(choice, &pin, from);
                vec![Act::Pins(pins)]
            }
            Subject::AllApp(id) => {
                let pin = Pin::App(id);
                let pins = self.choose_pin(choice, &pin, From::Elsewhere);
                vec![Act::Pins(pins)]
            }
            Subject::AllGroup(group) => {
                if choice == Choice::Ungroup {
                    let mut layout = (*self.layout).clone();
                    if layout.ungroup_all_group(group) {
                        self.set_layout(&Rc::new(layout.clone()));
                        return vec![Act::Layout(layout)];
                    }
                }
                Vec::new()
            }
            Subject::AllMember { group, app } => match choice {
                Choice::Remove => {
                    let mut layout = (*self.layout).clone();
                    if layout.remove_from_all_group(group, &app) {
                        self.set_layout(&Rc::new(layout.clone()));
                        return vec![Act::Layout(layout)];
                    }
                    Vec::new()
                }
                Choice::Pin | Choice::Unpin => {
                    let pin = Pin::App(app);
                    let pins = self.choose_pin(choice, &pin, From::Elsewhere);
                    vec![Act::Pins(pins)]
                }
                _ => Vec::new(),
            },
            Subject::Home | Subject::Weather => Vec::new(),
        }
    }

    fn choose_pin(&self, choice: Choice, pin: &Pin, from: From) -> Vec<Pin> {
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

    /// Close the active popup, committing any edited group name.
    fn close_popup(&mut self) -> Vec<Act> {
        let popup = self.popup.take().map(|(popup, _)| popup);
        self.subject = None;
        let Some(Popup::Group {
            kind,
            name: Some(name),
        }) = popup
        else {
            return Vec::new();
        };
        let trimmed = name.trim();
        let mut acts = vec![Act::StopTyping];
        if trimmed.is_empty() {
            return acts;
        }
        match kind {
            GroupKind::Pin(pin) => {
                let mut pins = self.pins.to_vec();
                if let Some(Pin::Group { name: old, .. }) = pins.get_mut(pin) {
                    if trimmed != old {
                        *old = trimmed.into();
                        acts.push(Act::Pins(pins));
                    }
                }
            }
            GroupKind::All(group) => {
                let mut layout = (*self.layout).clone();
                if layout.rename_all_group(group, trimmed) {
                    self.set_layout(&Rc::new(layout.clone()));
                    acts.push(Act::Layout(layout));
                }
            }
        }
        acts
    }

    // ---- Dragging apps / pins / Edit mode widgets ----

    pub fn deadline(&self) -> Option<Duration> {
        let finger = self.finger.as_ref()?;
        let Grab::Tap(hit) = finger.grab else {
            return None;
        };
        if self.editing {
            return match hit.map(|(_, t)| t) {
                Some(Thing::Widget(_)) => Some(finger.since + HOLD),
                _ => None,
            };
        }
        let hit = hit?;
        if self.subject_for(hit).is_some() {
            Some(finger.since + HOLD)
        } else {
            None
        }
    }

    pub fn wait(&mut self, now: Duration) -> bool {
        if self.deadline().is_none_or(|deadline| now < deadline) {
            return false;
        }
        let Some((Grab::Tap(Some(hit)), at)) =
            self.finger.as_ref().map(|f| (f.grab, f.gate.origin()))
        else {
            return false;
        };
        if self.editing {
            if let Thing::Widget(wid) = hit.1 {
                if let Some(finger) = &mut self.finger {
                    finger.grab = Grab::EditMove(wid);
                }
                let places = self.places();
                self.begin_edit_move(wid, at, &places);
                return true;
            }
            return false;
        }
        let places = self.places();
        let Some(by) = self.rect_of(&places, hit) else {
            return false;
        };
        let Some(subject) = self.subject_for(hit) else {
            return false;
        };
        if !self.is_draggable(hit) {
            if let Some(finger) = &mut self.finger {
                finger.grab = Grab::Nothing;
            }
            self.open_menu(subject, by);
            return true;
        }
        let (pin, origin) = match &subject {
            Subject::Pin(pin, from) => (pin.clone(), CarryOrigin::Pin(*from)),
            Subject::AllApp(id) => (Pin::App(id.clone()), CarryOrigin::Elsewhere),
            Subject::AllMember { group, app } => {
                let idx = self
                    .layout
                    .all_groups
                    .get(*group)
                    .and_then(|g| g.apps.iter().position(|id| id == app))
                    .unwrap_or(0);
                (
                    Pin::App(app.clone()),
                    CarryOrigin::AllGroupMember(*group, idx),
                )
            }
            _ => return false,
        };
        if let Some(finger) = &mut self.finger {
            finger.grab = Grab::Carry;
        }
        self.carried = Some(Carried {
            pin,
            origin,
            at,
            has_moved: false,
            target: None,
            by,
        });
        true
    }

    fn begin_edit_move(&mut self, widget: u32, pos: (f64, f64), places: &Places) {
        let (Some(w), Some(grid)) = (self.layout.widget(widget), places.grid) else {
            return;
        };
        let rect = grid.cell_rect(w.col, w.row, w.col_span, w.row_span);
        let step_x = (grid.col_w + grid.gap).max(1.0);
        let step_y = (grid.row_h + grid.gap).max(1.0);
        self.edit_drag = Some(EditDrag::Move {
            widget,
            offset: ((pos.0 - rect.x) / step_x, (pos.1 - rect.y) / step_y),
            target: (w.col, w.row),
            span: (w.col_span, w.row_span),
        });
    }

    fn update_edit_move(&mut self, widget: u32, pos: (f64, f64)) {
        let places = self.places();
        let Some(grid) = places.grid else {
            return;
        };
        let Some(EditDrag::Move {
            widget: active,
            offset,
            target,
            span,
        }) = &mut self.edit_drag
        else {
            return;
        };
        if *active != widget {
            return;
        }
        let step_x = (grid.col_w + grid.gap).max(1.0);
        let step_y = (grid.row_h + grid.gap).max(1.0);
        let col = ((pos.0 - grid.left) / step_x - offset.0).round().max(0.0) as usize;
        let row = ((pos.1 - grid.top) / step_y - offset.1).round().max(0.0) as usize;
        *target = (
            col.min(GRID_COLS - span.0),
            row.min(grid.rows.saturating_sub(1)),
        );
    }

    fn begin_edit_resize(&mut self, widget: u32) {
        let Some(w) = self.layout.widget(widget) else {
            return;
        };
        self.edit_drag = Some(EditDrag::Resize {
            widget,
            origin: (w.col, w.row),
            target_span: (w.col_span, w.row_span),
        });
    }

    fn update_edit_resize(&mut self, widget: u32, pos: (f64, f64)) {
        let places = self.places();
        let Some(grid) = places.grid else {
            return;
        };
        let Some(EditDrag::Resize {
            widget: active,
            origin,
            target_span,
        }) = &mut self.edit_drag
        else {
            return;
        };
        if *active != widget {
            return;
        }
        let (col, row) = grid.cell_at(pos);
        let cs = col
            .saturating_add(1)
            .saturating_sub(origin.0)
            .clamp(1, GRID_COLS - origin.0);
        let rs = row
            .saturating_add(1)
            .saturating_sub(origin.1)
            .clamp(1, layout::MAX_ROW_SPAN);
        *target_span = (cs, rs);
    }

    fn finish_edit_drag(&mut self) -> Vec<Act> {
        let Some(drag) = self.edit_drag.take() else {
            return Vec::new();
        };
        let mut layout = (*self.layout).clone();
        let changed = match drag {
            EditDrag::Move { widget, target, .. } => layout.move_widget(widget, target.0, target.1),
            EditDrag::Resize {
                widget,
                target_span,
                ..
            } => layout.resize_widget(widget, target_span.0, target_span.1),
        };
        if changed {
            self.set_layout(&Rc::new(layout.clone()));
            vec![Act::Layout(layout)]
        } else {
            Vec::new()
        }
    }

    fn carry(&mut self, pos: (f64, f64), is_away: bool) {
        let Some(mut carried) = self.carried.take() else {
            return;
        };
        carried.at = pos;
        if is_away && !carried.has_moved {
            carried.has_moved = true;
            self.popup = None;
        }
        if carried.has_moved {
            let places = self.places();
            for list in &places.lists {
                if list.card.contains(pos) {
                    let delta = if pos.1 < list.list.y + NEAR_END {
                        -ALONG
                    } else if pos.1 > list.list.y + list.list.h - NEAR_END {
                        ALONG
                    } else {
                        0.0
                    };
                    if delta != 0.0 {
                        let state = self.lists.entry(list.widget).or_default();
                        state.scroll += delta;
                    }
                }
            }
            self.stay_inside();
            let places = self.places();
            carried.target = self.drop_at(&places, pos, &carried);
        }
        self.carried = Some(carried);
    }

    fn drop_at(&self, places: &Places, pos: (f64, f64), carried: &Carried) -> Option<DropTarget> {
        let is_app = matches!(&carried.pin, Pin::App(_));

        // 1. Over a Pinned container -> pin/reorder/group/pair/add.
        if let Some(pinned_list) = places
            .lists
            .iter()
            .find(|l| l.source == AppsSource::Pinned && l.card.contains(pos))
        {
            let hit_pin = places.list_things.iter().find_map(|(wid, thing, rect)| {
                let Thing::Pin(index) = thing else {
                    return None;
                };
                if *wid != pinned_list.widget {
                    return None;
                }
                let on = pos.0 >= rect.x - 3.0
                    && pos.0 <= rect.right() + 3.0
                    && pos.1 >= rect.y - 3.0
                    && pos.1 <= rect.y + rect.h + 3.0;
                on.then_some((*index, *rect))
            });
            let Some((index, rect)) = hit_pin else {
                return Some(DropTarget::Pinned(Drop::At(self.pins.len())));
            };
            if carried.from_pin() == From::Pin(index) {
                return None;
            }
            if pinned_list.view == ViewMode::List {
                let down = (pos.1 - rect.y) / rect.h;
                let middle = down > 0.25 && down < 0.75;
                return Some(DropTarget::Pinned(match &self.pins[index] {
                    Pin::Group { .. } if is_app && middle => Drop::Into(index),
                    other @ Pin::App(_) if is_app && middle && other != &carried.pin => {
                        Drop::Group(index)
                    }
                    _ => Drop::At(index + usize::from(down > 0.5)),
                }));
            }
            let across = (pos.0 - rect.x) / rect.w;
            let down = (pos.1 - rect.y) / rect.h;
            let is_middle = across > BESIDE && across < 1.0 - BESIDE;
            return Some(DropTarget::Pinned(match &self.pins[index] {
                Pin::Group { .. } if is_app && is_middle => Drop::Into(index),
                other @ Pin::App(_) if is_app && is_middle && other != &carried.pin => {
                    if down > 0.5 {
                        Drop::Pair(index)
                    } else {
                        Drop::Group(index)
                    }
                }
                _ => Drop::At(index + usize::from(across > 0.5)),
            }));
        }

        // 2. Over an All apps container -> group two apps, add to group, or pull member out.
        if is_app {
            if let Some(all_list) = places
                .lists
                .iter()
                .find(|l| l.source == AppsSource::All && l.card.contains(pos))
            {
                let own_id = match &carried.pin {
                    Pin::App(id) => id.as_str(),
                    _ => "",
                };
                for (wid, thing, rect) in &places.list_things {
                    if *wid != all_list.widget || !rect.contains(pos) {
                        continue;
                    }
                    match thing {
                        Thing::AllGroup(group) => {
                            return Some(DropTarget::AllGroupInto { group: *group });
                        }
                        Thing::App(app_idx) => {
                            let target_id = &self.apps[*app_idx].id;
                            if target_id != own_id {
                                return Some(DropTarget::AllGroupNew {
                                    target_app: target_id.clone(),
                                });
                            }
                            return None;
                        }
                        _ => {}
                    }
                }
                if let CarryOrigin::AllGroupMember(group, _) = carried.origin {
                    return Some(DropTarget::AllGroupRemove { group });
                }
            }
        }

        // 3. Anywhere else: unpin pinned items or remove All apps group members.
        match carried.origin {
            CarryOrigin::Pin(From::Pin(_)) | CarryOrigin::Pin(From::Member(..)) => {
                Some(DropTarget::Pinned(Drop::Unpin))
            }
            CarryOrigin::AllGroupMember(group, _) => Some(DropTarget::AllGroupRemove { group }),
            CarryOrigin::Pin(From::Elsewhere) | CarryOrigin::Elsewhere => None,
        }
    }

    fn put_down(&mut self) -> Vec<Act> {
        let Some(mut carried) = self.carried.take() else {
            return Vec::new();
        };
        if !carried.has_moved {
            let acts = self.close_popup();
            let subject = match carried.origin {
                CarryOrigin::Pin(from) => Subject::Pin(carried.pin, from),
                CarryOrigin::AllGroupMember(group, _) => {
                    let app = match carried.pin {
                        Pin::App(id) => id,
                        _ => return acts,
                    };
                    Subject::AllMember { group, app }
                }
                CarryOrigin::Elsewhere => match carried.pin {
                    Pin::App(id) => Subject::AllApp(id),
                    pin => Subject::Pin(pin, From::Elsewhere),
                },
            };
            self.open_menu(subject, carried.by);
            return acts;
        }
        let Some(target) = carried.target.take() else {
            return Vec::new();
        };
        match target {
            DropTarget::Pinned(drop) => {
                let name = self.auto_group_name_pin(drop, &carried.pin);
                let pins =
                    pins::dropped(&self.pins, (&carried.pin, carried.from_pin()), drop, name);
                vec![Act::Pins(pins)]
            }
            DropTarget::AllGroupNew { target_app } => {
                let Pin::App(own_id) = carried.pin else {
                    return Vec::new();
                };
                let name = self.shared_category_name(&own_id, &target_app);
                let mut layout = (*self.layout).clone();
                if layout.create_all_group(&target_app, &own_id, name) {
                    self.set_layout(&Rc::new(layout.clone()));
                    vec![Act::Layout(layout)]
                } else {
                    Vec::new()
                }
            }
            DropTarget::AllGroupInto { group } => {
                let Pin::App(own_id) = carried.pin else {
                    return Vec::new();
                };
                let mut layout = (*self.layout).clone();
                if layout.add_to_all_group(group, &own_id) {
                    self.set_layout(&Rc::new(layout.clone()));
                    vec![Act::Layout(layout)]
                } else {
                    Vec::new()
                }
            }
            DropTarget::AllGroupRemove { group } => {
                let Pin::App(own_id) = carried.pin else {
                    return Vec::new();
                };
                let mut layout = (*self.layout).clone();
                if layout.remove_from_all_group(group, &own_id) {
                    self.set_layout(&Rc::new(layout.clone()));
                    vec![Act::Layout(layout)]
                } else {
                    Vec::new()
                }
            }
        }
    }

    fn auto_group_name_pin(&self, drop: Drop, own: &Pin) -> &'static str {
        match (drop, own) {
            (Drop::Group(index), Pin::App(own_id)) => match self.pins.get(index) {
                Some(Pin::App(other_id)) => self.shared_category_name(own_id, other_id),
                _ => "Group",
            },
            _ => "Group",
        }
    }

    fn shared_category_name(&self, a: &str, b: &str) -> &'static str {
        let kind = |id: &str| self.app(id).map(|app| Category::of(&self.apps[app]));
        match (kind(a), kind(b)) {
            (Some(ka), Some(kb)) if ka == kb && ka != Category::Other => ka.name(),
            _ => "Group",
        }
    }

    pub fn hint(&self) -> Option<String> {
        let carried = self.carried.as_ref().filter(|carried| carried.has_moved)?;
        let own = self.name_of(&carried.pin);
        Some(match carried.target.as_ref()? {
            DropTarget::Pinned(drop) => {
                let other = |index: usize| {
                    self.pins
                        .get(index)
                        .map(|p| self.name_of(p))
                        .unwrap_or_default()
                };
                match *drop {
                    Drop::At(_) if matches!(carried.from_pin(), From::Pin(_)) => {
                        format!("Move {own}")
                    }
                    Drop::At(_) => format!("Pin {own}"),
                    Drop::Into(index) => format!("Add {own} to {}", other(index)),
                    Drop::Group(index) => format!("Group {} and {own}", other(index)),
                    Drop::Pair(index) => format!("Pair {} and {own}", other(index)),
                    Drop::Unpin if matches!(carried.from_pin(), From::Pin(_)) => {
                        format!("Unpin {own}")
                    }
                    Drop::Unpin => format!("Remove {own} from group"),
                }
            }
            DropTarget::AllGroupNew { target_app } => {
                let other = self
                    .app(target_app)
                    .map(|idx| tapdraw::tidy(&self.apps[idx].name))
                    .unwrap_or_default();
                format!("Group {other} and {own}")
            }
            DropTarget::AllGroupInto { group } => {
                let name = self
                    .layout
                    .all_groups
                    .get(*group)
                    .map(|g| g.name.as_str())
                    .unwrap_or("Group");
                format!("Add {own} to {name}")
            }
            DropTarget::AllGroupRemove { .. } => format!("Remove {own} from group"),
        })
    }

    // ---- Inertia ----

    pub fn is_coasting(&self) -> bool {
        self.grid_speed.is_moving()
            || self
                .lists
                .values()
                .any(|s| s.speed.is_moving() || s.goal.is_some())
    }

    pub fn coast(&mut self, passed: Duration) {
        let secs = passed.min(tap_gesture::MAX_DT).as_secs_f64();
        let places = self.places();
        self.grid_scroll = self
            .grid_speed
            .step(self.grid_scroll, places.grid_max_scroll, passed);
        for list in &places.lists {
            let max = (list.height - list.list.h).max(0.0);
            if let Some(state) = self.lists.get_mut(&list.widget) {
                if let Some(goal) = state.goal {
                    let goal = goal.clamp(0.0, max);
                    state.scroll += (goal - state.scroll) * (1.0 - (-GLIDE * secs).exp());
                    if (goal - state.scroll).abs() < 0.5 {
                        state.scroll = goal;
                        state.goal = None;
                    }
                }
                state.scroll = state.speed.step(state.scroll, max, passed);
            }
        }
    }

    // ---- Keys while popup or edit mode is open ----

    pub fn key(&mut self, key: Key) -> Vec<Act> {
        if matches!(key, Key::Enter | Key::Escape) {
            if let (Key::Escape, Some((Popup::Group { name, .. }, _))) = (&key, &mut self.popup) {
                if name.take().is_some() {
                    return vec![Act::Redraw, Act::StopTyping];
                }
            }
            if self.popup.is_some() {
                let mut acts = self.close_popup();
                acts.push(Act::Redraw);
                return acts;
            }
            if key == Key::Escape && self.editing {
                self.toggle_edit();
                return vec![Act::Redraw];
            }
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
