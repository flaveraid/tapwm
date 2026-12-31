//! What a screen shows: all that drawing may know about the rest of the state.

use std::time::Duration;

use smithay::{
    backend::renderer::element::{memory::MemoryRenderBuffer, Id},
    desktop::{LayerSurface, Window},
    input::pointer::CursorImageStatus,
    utils::{Logical, Point},
};

use crate::{
    animation::Animations,
    backend::Backend,
    colors::Colors,
    input::Input,
    labels::{Labels, Style},
    monitors::{Monitor, MonitorId, Monitors},
    render::{Cursor, OverviewParts},
    state::App,
};

/// A screen at one moment. Nothing here can be changed.
pub struct Scene<'a> {
    pub monitor: &'a Monitor,
    pub now: Duration,
    /// Nothing shows at all.
    pub is_off: bool,
    /// Panels that show over the lock screen, topmost first. `None` while the windows show.
    pub over_lock: Option<Vec<(LayerSurface, Point<f64, Logical>)>>,
    /// Shown above all else but the mouse pointer, topmost first.
    pub notes: Vec<Note<'a>>,

    /// Where the pointer of the mouse or a pen is, if it is on this screen and not hidden.
    pub pointer: Option<Point<f64, Logical>>,
    /// What the app below it wants it to look like.
    pub cursor_image: &'a CursorImageStatus,
    pub cursor: &'a Cursor,

    pub colors: &'a Colors,
    pub animations: &'a Animations,
    pub separator_width: i32,
    pub active_line_width: i32,
    /// Marks the active one of two windows.
    pub active_line: &'a Id,

    /// How the overview looks.
    pub overview: &'a Style,
    pub overview_parts: &'a OverviewParts,
    pub labels: &'a Labels,
    /// Windows in the overview with another one of the same page below them.
    pub above_another: Vec<&'a Window>,
}

/// A small picture of tapwm's own, such as a dot below a finger.
pub struct Note<'a> {
    pub picture: &'a MemoryRenderBuffer,
    /// Its top left corner.
    pub corner: Point<f64, Logical>,
    pub alpha: f64,
}

/// Where the pointer shows on a screen, if it does, and what it looks like. A pen has its own one on
/// apps that asked for pens.
pub fn pointer_on<'a>(
    monitor: &Monitor,
    monitors: &Monitors,
    input: &'a Input,
    cursor: &'a Cursor,
) -> (Option<Point<f64, Logical>>, &'a CursorImageStatus) {
    let pen = input.pen.cursor();
    if let Some((pos, image)) = pen.filter(|_| monitor.id == monitors.tablet().id) {
        return (Some(pos), image);
    }
    let is_here = cursor.visible && monitors.with_pointer().id == monitor.id;
    let pos = is_here.then(|| input.pointer.current_location() - monitor.origin());
    (pos, &cursor.status)
}

impl App {
    /// What a screen shows, and the backend to draw it with. `None` if the screen is gone or
    /// there is no backend yet.
    pub fn scene(&mut self, id: MonitorId, now: Duration) -> Option<(&mut Backend, Scene<'_>)> {
        let monitor = self.monitors.get(id)?;
        let is_covered = self.lock.is_covered();
        let over_lock = is_covered.then(|| self.layers_over_lock(monitor));

        let mut notes = Vec::new();
        // Locking takes them away, but make sure.
        if !self.lock.is_locked() {
            if id == self.monitors.tablet().id {
                notes.extend(self.input.touches.shown(now));
                notes.extend(self.shortcut_label.shown(monitor, now));
            }
            notes.extend(self.problems.shown(monitor));
        }

        let (pointer, cursor_image) =
            pointer_on(monitor, &self.monitors, &self.input, &self.cursor);
        let above_another = if monitor.overview.is_showing() {
            self.monitors.above_another().collect()
        } else {
            Vec::new()
        };
        let scene = Scene {
            monitor,
            now,
            is_off: self.screen.is_off(),
            over_lock,
            notes,
            pointer,
            cursor_image,
            cursor: &self.cursor,
            colors: &self.settings.colors,
            animations: &self.settings.config.animations,
            separator_width: self.settings.config.separator_width,
            active_line_width: self.settings.config.active_line_width,
            active_line: &self.active_line,
            overview: &self.settings.config.overview,
            overview_parts: &self.overview_parts,
            labels: &self.labels,
            above_another,
        };
        Some((self.backend.as_mut()?, scene))
    }
}
