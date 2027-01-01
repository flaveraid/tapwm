//! Gestures from the settings file, and the places where they start.

use std::collections::HashSet;

use serde::Deserialize;

use super::{
    check_command, ActionChoice, ActionKind, Command, Direction, Edge, Pinch, Place, Trigger,
};
use crate::shortcuts::Shortcut;

#[derive(Debug, Clone, PartialEq)]
struct Binding {
    fingers: usize,
    trigger: Trigger,
    place: Place,
    command: Command,
}

/// A rectangle in percent of the screen.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Region {
    name: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// All gestures, and the places they refer to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Gestures {
    bindings: Vec<Binding>,
    regions: Vec<Region>,
    pub(super) edge_size: f64,
    /// There is a bar with a control panel and previews. Without that, gestures for them do
    /// not count, so that nothing is kept from apps.
    pub has_panel: bool,
}

impl Gestures {
    /// Edges and regions that contain a point on a screen of the given size.
    pub fn places(&self, (x, y): (f64, f64), (width, height): (f64, f64)) -> Vec<Place> {
        let edges = [
            (Edge::Left, x < self.edge_size),
            (Edge::Right, x >= width - self.edge_size),
            (Edge::Top, y < self.edge_size),
            (Edge::Bottom, y >= height - self.edge_size),
        ];
        let (px, py) = (100.0 * x / width, 100.0 * y / height);
        let regions = self
            .regions
            .iter()
            .filter(|r| (r.x..r.x + r.width).contains(&px) && (r.y..r.y + r.height).contains(&py));
        regions
            .map(|r| Place::Region(r.name.clone()))
            .chain(
                edges
                    .into_iter()
                    .filter(|(_, hit)| *hit)
                    .map(|(edge, _)| Place::Edge(edge)),
            )
            .collect()
    }

    /// The command for a gesture. Regions win over edges, and both win over
    /// gestures that work anywhere.
    pub fn find(&self, fingers: usize, trigger: Trigger, places: &[Place]) -> Option<&Command> {
        let rank = |place: &Place| match place {
            Place::Region(_) => 0,
            Place::Edge(_) => 1,
            Place::Anywhere => 2,
        };
        self.bindings
            .iter()
            .filter(|b| b.fingers == fingers && b.trigger == trigger && self.is_on(b))
            .filter(|b| b.place == Place::Anywhere || places.contains(&b.place))
            .min_by_key(|b| rank(&b.place))
            .map(|b| &b.command)
    }

    /// Whether a one or two finger gesture, with at least this many fingers,
    /// could start in one of these places.
    pub fn may_start(&self, fingers: usize, places: &[Place]) -> bool {
        self.bindings
            .iter()
            .filter(|b| self.is_on(b))
            .any(|b| (fingers..=2).contains(&b.fingers) && places.contains(&b.place))
    }

    /// Whether this many fingers on a touchpad can make a gesture. If not, they are for the app.
    pub fn uses_touchpad(&self, fingers: usize) -> bool {
        self.bindings
            .iter()
            .any(|b| b.fingers == fingers && b.place == Place::Anywhere && self.is_on(b))
    }

    /// Add regions from a settings file.
    pub(super) fn add_regions(&mut self, regions: Vec<Region>, problems: &mut Vec<String>) {
        let mut names = HashSet::new();
        for region in regions {
            let fits = |start: f64, size: f64| start >= 0.0 && size > 0.0 && start + size <= 100.0;
            if !names.insert(region.name.clone()) {
                problems.push(format!("there are two regions called {:?}", region.name));
            } else if !fits(region.x, region.width) || !fits(region.y, region.height) {
                problems.push(format!(
                    "region {:?} does not fit on the screen, which goes from 0 to 100",
                    region.name
                ));
            } else {
                self.regions.push(region);
            }
        }
    }

    /// Add gestures from a settings file. Each replaces an earlier one that is made the same way.
    pub(super) fn add(
        &mut self,
        gestures: Vec<RawGesture>,
        shortcuts: &[Shortcut],
        problems: &mut Vec<String>,
    ) {
        for (index, raw) in gestures.into_iter().enumerate() {
            match raw.check(&self.regions, shortcuts) {
                Ok((fingers, trigger, place, command)) => {
                    self.bindings
                        .retain(|b| (b.fingers, b.trigger, &b.place) != (fingers, trigger, &place));
                    if let Some(command) = command {
                        self.bindings.push(Binding {
                            fingers,
                            trigger,
                            place,
                            command,
                        });
                    }
                }
                Err(problem) => problems.push(format!("gesture {}: {problem}", index + 1)),
            }
        }
    }

    fn is_on(&self, binding: &Binding) -> bool {
        self.has_panel
            || !binding
                .command
                .action_kind()
                .is_some_and(ActionKind::needs_bar)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawGesture {
    fingers: usize,
    swipe: Option<Direction>,
    pinch: Option<Pinch>,
    #[serde(default)]
    tap: bool,
    #[serde(default)]
    hold: bool,
    edge: Option<Edge>,
    region: Option<String>,
    action: Option<ActionChoice>,
    shortcut: Option<String>,
    run: Option<String>,
}

impl RawGesture {
    fn check(
        self,
        regions: &[Region],
        shortcuts: &[Shortcut],
    ) -> Result<(usize, Trigger, Place, Option<Command>), String> {
        let trigger = tap_gesture::validate_trigger(
            self.fingers,
            self.swipe,
            self.pinch,
            self.tap,
            self.hold,
        )?;
        let place = tap_gesture::validate_place(self.fingers, self.edge, self.region)?;
        if let Place::Region(name) = &place {
            if !regions.iter().any(|r| r.name == *name) {
                return Err(format!("there is no usable region called {name:?}"));
            }
        }
        let command = check_command(
            self.action,
            self.shortcut,
            self.run,
            shortcuts,
            Some(trigger),
        )?;
        Ok((self.fingers, trigger, place, command))
    }
}
