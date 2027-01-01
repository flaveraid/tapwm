//! All screens, and which of them has the keyboard, is the tablet's own or has the mouse pointer.

use smithay::{
    desktop::Window,
    output::Output,
    reexports::wayland_server::protocol::wl_output::WlOutput,
    utils::{Logical, Point},
};

use super::{Away, Identity, Monitor, MonitorId};
use crate::presentation::Waiting;

/// The screens. There is always at least one.
#[derive(Debug)]
pub struct Monitors {
    /// In the order in which they were connected.
    all: Vec<Monitor>,
    in_use: MonitorId,
    tablet: MonitorId,
    with_pointer: MonitorId,
    /// The number for the next one.
    next: MonitorId,
    /// Windows of those that are unplugged.
    away: Vec<Away>,
}

impl Monitors {
    /// Only the tablet's own screen, without an output yet.
    pub fn new(separator_width: i32) -> Self {
        Self {
            all: vec![Monitor::blank(0, separator_width)],
            in_use: 0,
            tablet: 0,
            with_pointer: 0,
            next: 1,
            away: Vec::new(),
        }
    }

    // ---- One of them ----

    pub fn get(&self, id: MonitorId) -> Option<&Monitor> {
        self.iter().find(|monitor| monitor.id == id)
    }

    pub fn get_mut(&mut self, id: MonitorId) -> Option<&mut Monitor> {
        self.iter_mut().find(|monitor| monitor.id == id)
    }

    /// One that has a role, see [`Self::remove`].
    fn known(&self, id: MonitorId) -> &Monitor {
        self.get(id).expect("a role never stays with a lost screen")
    }

    fn known_mut(&mut self, id: MonitorId) -> &mut Monitor {
        self.get_mut(id)
            .expect("a role never stays with a lost screen")
    }

    /// The screen that has the keyboard and gets new windows.
    pub fn in_use(&self) -> &Monitor {
        self.known(self.in_use)
    }

    pub fn in_use_mut(&mut self) -> &mut Monitor {
        self.known_mut(self.in_use)
    }

    /// The screen that fingers touch.
    pub fn tablet(&self) -> &Monitor {
        self.known(self.tablet)
    }

    pub fn tablet_mut(&mut self) -> &mut Monitor {
        self.known_mut(self.tablet)
    }

    /// The screen that the mouse pointer is on.
    pub fn with_pointer(&self) -> &Monitor {
        self.known(self.with_pointer)
    }

    pub fn with_pointer_mut(&mut self) -> &mut Monitor {
        self.known_mut(self.with_pointer)
    }

    /// The screen that a program means.
    pub fn with_output(&self, output: &WlOutput) -> Option<&Monitor> {
        let output = Output::from_resource(output)?;
        self.iter()
            .find(|monitor| monitor.output.as_ref() == Some(&output))
    }

    pub fn output_of(&self, id: MonitorId) -> Option<&Output> {
        self.get(id)?.output.as_ref()
    }

    /// The screen that has this window.
    pub fn holding(&self, window: &Window) -> Option<&Monitor> {
        self.iter().find(|monitor| monitor.holds(window))
    }

    pub fn holding_mut(&mut self, window: &Window) -> Option<&mut Monitor> {
        self.iter_mut().find(|monitor| monitor.holds(window))
    }

    /// The screen at a point, as the mouse pointer has it.
    pub fn at(&self, point: Point<f64, Logical>) -> Option<MonitorId> {
        let has_it = |monitor: &&Monitor| {
            let place = monitor.place();
            place.is_some_and(|place| place.to_f64().contains(point))
        };
        self.enabled_iter().find(has_it).map(|monitor| monitor.id)
    }

    /// The screen after the one in use, if there is another enabled one.
    pub fn next(&self) -> Option<MonitorId> {
        let ids = self.enabled_ids();
        let next = ids.iter().find(|id| **id > self.in_use).or(ids.first());
        next.copied().filter(|id| *id != self.in_use)
    }

    /// First enabled monitor, preferring the tablet if enabled.
    pub fn preferred_enabled(&self) -> Option<MonitorId> {
        if self.tablet().enabled {
            Some(self.tablet)
        } else {
            self.enabled_iter().next().map(|monitor| monitor.id)
        }
    }

    /// Whether an enabled screen other than the tablet's is active.
    pub fn has_external_enabled(&self) -> bool {
        self.enabled_iter().any(|monitor| monitor.id != self.tablet)
    }

    // ---- All of them ----

    /// In the order in which they were connected.
    pub fn iter(&self) -> impl Iterator<Item = &Monitor> {
        self.all.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Monitor> {
        self.all.iter_mut()
    }

    /// Enabled monitors, in connection order.
    pub fn enabled_iter(&self) -> impl Iterator<Item = &Monitor> {
        self.all.iter().filter(|monitor| monitor.enabled)
    }

    /// The one in use, and then the others.
    pub fn from_in_use(&self) -> impl Iterator<Item = &Monitor> {
        let others = self.iter().filter(|monitor| monitor.id != self.in_use);
        std::iter::once(self.in_use()).chain(others)
    }

    /// For going through them while something else changes as well.
    pub fn ids(&self) -> Vec<MonitorId> {
        self.iter().map(|monitor| monitor.id).collect()
    }

    pub fn enabled_ids(&self) -> Vec<MonitorId> {
        self.enabled_iter().map(|monitor| monitor.id).collect()
    }

    /// Every open window on all screens.
    pub fn windows(&self) -> impl Iterator<Item = &Window> {
        self.iter().flat_map(Monitor::windows_here)
    }

    /// The windows that share a page with another one below them.
    pub fn above_another(&self) -> impl Iterator<Item = &Window> {
        self.iter().flat_map(|monitor| {
            let windows = monitor.windows_here();
            windows.filter(|window| monitor.strip.is_above_another(window))
        })
    }

    // ---- Frames ----

    pub fn redraw(&mut self, id: MonitorId) {
        if let Some(monitor) = self.get_mut(id) {
            monitor.needs_redraw = true;
        }
    }

    pub fn redraw_all(&mut self) {
        for monitor in self.iter_mut() {
            if monitor.enabled {
                monitor.needs_redraw = true;
            }
        }
    }

    /// Those that show the overview, which has windows of all screens.
    pub fn redraw_overviews(&mut self) {
        for monitor in self.iter_mut() {
            if monitor.enabled {
                monitor.needs_redraw |= monitor.overview.is_open();
            }
        }
    }

    /// Note whether a frame is on its way to a screen.
    pub fn set_frame_pending(&mut self, id: MonitorId, pending: bool) {
        if let Some(monitor) = self.get_mut(id) {
            monitor.frame_pending = pending;
        }
    }

    /// No frame that is on its way will show.
    pub fn forget_waiting(&mut self) {
        for monitor in self.iter_mut() {
            monitor.waiting = Waiting::default();
        }
    }

    /// The screens go off or come back on, and will not refresh when they would have.
    pub fn forget_refreshes(&mut self) {
        for monitor in self.iter_mut() {
            monitor.refreshed = None;
        }
    }

    // ---- What changes ----

    /// Give this screen the keyboard and new windows.
    pub fn use_one(&mut self, id: MonitorId) {
        if id != self.in_use && self.get(id).is_some_and(|m| m.enabled) {
            self.in_use = id;
            // What marks the window that has the keyboard changes on both.
            self.redraw_all();
        }
    }

    /// The mouse pointer is on this screen now.
    pub fn put_pointer_on(&mut self, id: MonitorId) {
        if id != self.with_pointer && self.get(id).is_some_and(|m| m.enabled) {
            self.with_pointer_mut().needs_redraw = true;
            self.with_pointer = id;
        }
    }

    /// Move `in_use` and `with_pointer` away from a disabled monitor to another enabled one.
    /// Returns false if no other enabled monitor exists.
    pub fn shift_roles_from(&mut self, id: MonitorId) -> Option<MonitorId> {
        let fallback = self.enabled_iter().find(|m| m.id != id)?.id;
        for role in [&mut self.in_use, &mut self.with_pointer] {
            if *role == id {
                *role = fallback;
            }
        }
        Some(fallback)
    }

    /// Add a screen without windows.
    pub(super) fn add(&mut self, separator_width: i32) -> &mut Monitor {
        let id = self.next;
        self.next += 1;
        self.all.push(Monitor::blank(id, separator_width));
        self.known_mut(id)
    }

    /// Take a screen away. If it was the tablet's, the first one that is left is that now, and
    /// the tablet's takes over what else it was. Returns `None` if it is the only one, which
    /// stays.
    pub(super) fn remove(&mut self, id: MonitorId) -> Option<Monitor> {
        let rest = self
            .enabled_iter()
            .find(|monitor| monitor.id != id)
            .or_else(|| self.iter().find(|monitor| monitor.id != id))?
            .id;
        let index = self.all.iter().position(|monitor| monitor.id == id)?;
        if self.tablet == id {
            self.tablet = rest;
        }
        let fallback = self
            .enabled_iter()
            .find(|monitor| monitor.id != id)
            .map(|m| m.id)
            .unwrap_or(self.tablet);
        for role in [&mut self.in_use, &mut self.with_pointer] {
            if *role == id {
                *role = fallback;
            }
        }
        Some(self.all.remove(index))
    }

    /// Keep in mind which windows a screen had, for when it comes back.
    pub(super) fn remember(&mut self, away: Away) {
        self.away.retain(|known| known.identity != away.identity);
        self.away.push(away);
    }

    /// What this screen had when it was unplugged.
    pub(super) fn take_away(&mut self, identity: &Identity) -> Option<Away> {
        let index = identity.find(self.away.iter().map(|away| &away.identity))?;
        Some(self.away.swap_remove(index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_lost_screen_was_goes_to_the_tablet() {
        let mut monitors = Monitors::new(0);
        let (first, second) = (monitors.add(0).id, monitors.add(0).id);
        monitors.use_one(second);
        monitors.put_pointer_on(first);
        assert_eq!(monitors.next(), Some(0));
        assert_eq!(monitors.from_in_use().next().map(|m| m.id), Some(second));

        assert!(monitors.remove(second).is_some());
        assert_eq!(
            (monitors.in_use().id, monitors.with_pointer().id),
            (0, first)
        );
        // The tablet's own.
        assert!(monitors.remove(0).is_some());
        assert_eq!((monitors.tablet().id, monitors.in_use().id), (first, first));
        // The last one stays, and lost ones cannot be used.
        assert!(monitors.remove(first).is_none());
        monitors.use_one(second);
        monitors.put_pointer_on(second);
        assert_eq!(
            (monitors.in_use().id, monitors.with_pointer().id),
            (first, first)
        );
        assert_eq!(monitors.next(), None);
        // Numbers are not used again.
        assert_eq!(monitors.add(0).id, second + 1);
    }
}
