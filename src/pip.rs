//! Picture-in-picture: small windows, mostly with a video, that stay in a corner of the
//! screen and on top of all others while those come and go. Each screen has its own.
//!
//! Apps say that a window is one with a protocol of its own, see `pip_shell`.

use std::time::Duration;

use smithay::{
    backend::{input::TouchSlot, renderer::element::Id},
    desktop::{
        utils::{bbox_from_surface_tree, under_from_surface_tree, with_surfaces_surface_tree},
        PopupManager, WindowSurfaceType,
    },
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_surface::XdgSurface,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{IsAlive, Logical, Point, Rectangle, Serial, Size, SERIAL_COUNTER},
    wayland::{compositor::with_states, seat::WaylandFocus, shell::xdg::SurfaceCachedState},
};
use tracing::info;

use crate::{
    animation::Kind,
    floating::is_on_handle,
    input::{Holder, TouchOwner},
    layers::{has_content, ABOVE},
    monitors::MonitorId,
    pip_shell::protocol::xx_pip_v1::XxPipV1,
    state::App,
};

/// Between the window and the edges of the screen. The handle fits in there.
const MARGIN: i32 = 16;
/// They cannot be made smaller than this.
const SMALLEST: (f64, f64) = (120.0, 68.0);
/// How far beside one a finger may land to pinch it.
const REACH: f64 = 40.0;

/// Where on the screen it stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Corner {
    TopLeft,
    TopRight,
    #[default]
    BottomRight,
    BottomLeft,
}

impl Corner {
    /// Clockwise.
    fn next(self) -> Self {
        match self {
            Self::TopLeft => Self::TopRight,
            Self::TopRight => Self::BottomRight,
            Self::BottomRight => Self::BottomLeft,
            Self::BottomLeft => Self::TopLeft,
        }
    }

    fn nearest(point: Point<f64, Logical>, area: Rectangle<f64, Logical>) -> Self {
        let from_middle = point - area.loc - area.size.downscale(2.0).to_point();
        match (from_middle.x < 0.0, from_middle.y < 0.0) {
            (true, true) => Self::TopLeft,
            (false, true) => Self::TopRight,
            (false, false) => Self::BottomRight,
            (true, false) => Self::BottomLeft,
        }
    }

    /// Where something of this size goes.
    fn place(self, size: Size<i32, Logical>, area: Rectangle<i32, Logical>) -> Point<i32, Logical> {
        let place = |size: i32, area: i32, far: bool| {
            let most = (area - size - MARGIN).max(0);
            if far {
                most
            } else {
                MARGIN.min(most)
            }
        };
        let right = matches!(self, Self::TopRight | Self::BottomRight);
        let bottom = matches!(self, Self::BottomLeft | Self::BottomRight);
        let x = place(size.w, area.size.w, right);
        area.loc + Point::from((x, place(size.h, area.size.h, bottom)))
    }
}

/// The sides of a window that are being dragged to resize it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edges {
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
}

impl Edges {
    /// From the numbers that the protocol has for them.
    pub fn from_bits(bits: u32) -> Self {
        Self {
            top: bits & 1 != 0,
            bottom: bits & 2 != 0,
            left: bits & 4 != 0,
            right: bits & 8 != 0,
        }
    }

    /// The size after dragging them this far. Corners keep the shape of the window.
    fn resize(
        self,
        size: Size<i32, Logical>,
        moved: Point<f64, Logical>,
        room: Size<i32, Logical>,
    ) -> Size<i32, Logical> {
        let grown = |low: bool, high: bool, moved: f64| match (low, high) {
            (true, _) => -moved,
            (_, true) => moved,
            _ => 0.0,
        };
        let from = size.to_f64();
        let w = from.w + grown(self.left, self.right, moved.x);
        let h = from.h + grown(self.top, self.bottom, moved.y);
        let (least, most) = (Size::<f64, Logical>::from(SMALLEST), room.to_f64());
        if (self.left || self.right) && (self.top || self.bottom) {
            return zoomed(size, (w / from.w).max(h / from.h), room);
        }
        let size =
            Size::<f64, Logical>::from((w.max(least.w).min(most.w), h.max(least.h).min(most.h)));
        size.to_i32_round()
    }

    /// Where a window goes whose other sides stay where they were.
    fn place(
        self,
        before: Rectangle<f64, Logical>,
        size: Size<f64, Logical>,
    ) -> Point<f64, Logical> {
        let grown = before.size.to_point() - size.to_point();
        let x = if self.left { grown.x } else { 0.0 };
        let y = if self.top { grown.y } else { 0.0 };
        before.loc + Point::from((x, y))
    }
}

/// The largest that they can be.
fn room(area: Size<i32, Logical>) -> Size<i32, Logical> {
    let room = |area: i32| (area - 2 * MARGIN).max(1);
    (room(area.w), room(area.h)).into()
}

/// Shrink something to fit, without changing its shape.
fn fit(size: Size<i32, Logical>, most: Size<i32, Logical>) -> Size<i32, Logical> {
    let zoom = |size: i32, most: i32| f64::from(most) / f64::from(size.max(1));
    let zoom = zoom(size.w, most.w).min(zoom(size.h, most.h));
    if zoom >= 1.0 {
        return size;
    }
    let small = |size: i32| ((f64::from(size) * zoom).floor() as i32).max(1);
    (small(size.w), small(size.h)).into()
}

#[derive(Debug)]
pub struct Pip {
    role: XxPipV1,
    xdg: XdgSurface,
    surface: WlSurface,
    app_id: String,
    /// When it showed up. Before that, it has nothing to show.
    opened: Option<Duration>,
    /// It is not to be shown any more. The app will take it away.
    closed: bool,
    corner: Corner,
    /// How far from its corner it was when it set off to go there, and when that was.
    away: Point<f64, Logical>,
    since: Duration,
    /// The size that the app or the user chose.
    natural: Option<Size<i32, Logical>>,
    /// The sizes that were sent and not answered yet.
    sent: Vec<(Serial, Size<i32, Logical>)>,
    /// The last one that was sent, and the last one that the app has seen. Zero lets it
    /// choose.
    asked: Size<i32, Logical>,
    seen: Option<Size<i32, Logical>>,
    /// The window in its surface, without shadows, and all that it draws.
    geometry: Rectangle<i32, Logical>,
    everything: Rectangle<i32, Logical>,
    outline: [Id; 4],
    handle: [Id; 2],
}

impl Pip {
    fn is_showing(&self) -> bool {
        self.opened.is_some() && !self.closed && self.surface.alive()
    }

    fn configure(&mut self, size: Size<i32, Logical>, bounds: Size<i32, Logical>) {
        let serial = SERIAL_COUNTER.next_serial();
        self.role.configure_bounds(bounds.w, bounds.h);
        self.role.configure_size(size.w, size.h);
        self.xdg.configure(serial.into());
        self.sent.push((serial, size));
        self.asked = size;
    }

    /// Forget everything, as the protocol wants when the app hides it.
    fn reset(&mut self) {
        self.opened = None;
        self.natural = None;
        self.sent.clear();
        self.asked = Size::default();
        self.seen = None;
    }
}

/// The part of a surface that its app calls the window.
fn geometry(surface: &WlSurface, all: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
    let own = with_states(surface, |states| {
        let mut state = states.cached_state.get::<SurfaceCachedState>();
        state.current().geometry
    });
    own.and_then(|own| own.intersection(all)).unwrap_or(all)
}

/// One that is on the screen, and where.
pub struct Shown<'a> {
    pub surface: &'a WlSurface,
    pub place: Rectangle<f64, Logical>,
    /// From the corner of the surface to that of the window.
    pub inset: Point<i32, Logical>,
    /// How much there is to see of it, from 0 to 1.
    pub shown: f64,
    /// It has no shadow to stand out by.
    pub is_plain: bool,
    pub is_held: bool,
    pub outline: &'a [Id; 4],
    pub handle: &'a [Id; 2],
}

#[derive(Debug)]
enum Holding {
    /// From the corner of the window to where it is held.
    Move(Point<f64, Logical>),
    /// Where it was held first, and where the window was then.
    Resize(Edges, Point<f64, Logical>, Rectangle<f64, Logical>),
    Pinch(PinchedPip),
}

/// Two fingers resize one while it stays in its corner.
#[derive(Debug)]
struct PinchedPip {
    fingers: [(TouchSlot, Point<f64, Logical>); 2],
    /// How far apart the fingers were at first, and how large the window was then.
    apart: f64,
    before: Size<i32, Logical>,
}

impl PinchedPip {
    fn apart(&self) -> f64 {
        let [(_, a), (_, b)] = self.fingers;
        distance(a, b)
    }

    /// How large the window should be now.
    fn size(&self, most: Size<i32, Logical>) -> Size<i32, Logical> {
        zoomed(self.before, self.apart() / self.apart, most)
    }
}

fn distance(a: Point<f64, Logical>, b: Point<f64, Logical>) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// A size that many times as large, as far as that is allowed, with the same shape.
fn zoomed(from: Size<i32, Logical>, zoom: f64, most: Size<i32, Logical>) -> Size<i32, Logical> {
    let (from, most) = (from.to_f64(), most.to_f64());
    let least = (SMALLEST.0 / from.w).max(SMALLEST.1 / from.h);
    let most = (most.w / from.w).min(most.h / from.h);
    from.upscale(zoom.max(least).min(most)).to_i32_round()
}

#[derive(Debug)]
struct Drag {
    holder: Holder,
    surface: WlSurface,
    holding: Holding,
    /// Where the finger or mouse is.
    pos: Point<f64, Logical>,
}

impl Drag {
    fn is_held_by(&self, holder: Holder) -> bool {
        match &self.holding {
            Holding::Pinch(pinch) => pinch.fingers.iter().any(|f| Holder::Finger(f.0) == holder),
            _ => self.holder == holder,
        }
    }
}

#[derive(Debug, Default)]
pub struct Pips {
    /// Topmost last.
    pips: Vec<Pip>,
    closing: crate::animation::ClosingList<WlSurface>,
    drag: Option<Drag>,
    /// The one that gets the keyboard, and the window that would have it otherwise.
    focused: Option<(WlSurface, Option<WlSurface>)>,
    /// Where the user put the last one. New ones go there as well.
    corner: Corner,
    /// The part of the screen that they were last placed in.
    area: Rectangle<i32, Logical>,
    /// The time of the last tick.
    now: Duration,
}

impl Pips {
    fn get(&self, surface: &WlSurface) -> Option<&Pip> {
        self.pips.iter().find(|pip| pip.surface == *surface)
    }

    fn get_mut(&mut self, surface: &WlSurface) -> Option<&mut Pip> {
        self.pips.iter_mut().find(|pip| pip.surface == *surface)
    }

    pub fn is_closing(&self, surface: &WlSurface) -> bool {
        self.closing.contains(surface)
    }

    /// Note that an app has seen the size with this serial. Returns false if it was never
    /// sent.
    fn acknowledged(&mut self, surface: &WlSurface, serial: Serial) -> bool {
        let Some(pip) = self.get_mut(surface) else {
            return true;
        };
        let Some(index) = pip.sent.iter().position(|(sent, _)| *sent == serial) else {
            // It was hidden or closed in the meantime.
            return pip.closed || pip.opened.is_none();
        };
        pip.seen = Some(pip.sent[index].1);
        pip.sent.drain(..=index);
        true
    }

    /// The first corner without one, starting at the usual one.
    fn free_corner(&self) -> Corner {
        let taken = |corner| {
            self.pips
                .iter()
                .any(|p| p.is_showing() && p.corner == corner)
        };
        let corners = std::iter::successors(Some(self.corner), |corner| Some(corner.next()));
        let free = corners.take(4).find(|corner| !taken(*corner));
        free.unwrap_or(self.corner)
    }
}

impl App {
    /// Those of every screen.
    fn all_pips(&self) -> impl Iterator<Item = (MonitorId, &Pip)> {
        self.monitors()
            .flat_map(|monitor| monitor.pips.pips.iter().map(move |pip| (monitor.id, pip)))
    }

    pub fn is_pip(&self, surface: &WlSurface) -> bool {
        self.monitor_of_pip(surface).is_some()
    }

    pub fn monitor_of_pip(&self, surface: &WlSurface) -> Option<MonitorId> {
        let mut pips = self.all_pips();
        pips.find(|(_, pip)| pip.surface == *surface)
            .map(|(id, _)| id)
    }

    pub fn pip_surface(&self, role: &XxPipV1) -> Option<&WlSurface> {
        let mut pips = self.all_pips();
        pips.find(|(_, pip)| pip.role == *role)
            .map(|(_, pip)| &pip.surface)
    }

    /// Do something on the screen that has this one. Returns `None` if there is none.
    fn where_pip_is<O>(
        &mut self,
        surface: &WlSurface,
        what: impl FnOnce(&mut Self) -> O,
    ) -> Option<O> {
        self.on(self.monitor_of_pip(surface)?, what)
    }

    /// Take one off this screen, for another one.
    pub fn take_pip(&mut self, surface: &WlSurface) -> Option<Pip> {
        let index = self
            .monitor
            .pips
            .pips
            .iter()
            .position(|p| p.surface == *surface)?;
        self.monitor
            .pips
            .drag
            .take_if(|drag| drag.surface == *surface);
        self.monitor
            .pips
            .focused
            .take_if(|(focused, _)| focused == surface);
        let pip = self.monitor.pips.pips.remove(index);
        if let (Some(output), true) = (&self.monitor.output, surface.alive()) {
            with_surfaces_surface_tree(surface, |surface, _| output.leave(surface));
        }
        self.monitor.needs_redraw = true;
        Some(pip)
    }

    /// Take all of them off this screen.
    pub fn take_pips(&mut self) -> Vec<Pip> {
        let surfaces = self.monitor.pips.pips.iter().map(|pip| pip.surface.clone());
        let surfaces: Vec<_> = surfaces.collect();
        surfaces.iter().filter_map(|s| self.take_pip(s)).collect()
    }

    /// Put some from another screen on this one, in corners that are free if possible.
    pub fn put_pips(&mut self, pips: Vec<Pip>) {
        for mut pip in pips {
            pip.corner = self.monitor.pips.free_corner();
            pip.away = Point::default();
            if let (Some(output), true) = (&self.monitor.output, pip.surface.alive()) {
                with_surfaces_surface_tree(&pip.surface, |surface, states| {
                    output.enter(surface);
                    self.send_scale(states);
                });
            }
            self.monitor.pips.pips.push(pip);
        }
        self.monitor.pips.area = self.monitor.usable;
        self.monitor.needs_redraw = true;
    }

    pub fn new_pip(&mut self, role: XxPipV1, xdg: XdgSurface, surface: WlSurface) {
        self.monitor.pips.pips.push(Pip {
            role,
            xdg,
            surface,
            app_id: String::new(),
            opened: None,
            closed: false,
            corner: Corner::default(),
            away: Point::default(),
            since: Duration::ZERO,
            natural: None,
            sent: Vec::new(),
            asked: Size::default(),
            seen: None,
            geometry: Rectangle::default(),
            everything: Rectangle::default(),
            outline: std::array::from_fn(|_| Id::new()),
            handle: std::array::from_fn(|_| Id::new()),
        });
    }

    pub fn name_pip(&mut self, role: &XxPipV1, app_id: String) {
        let Some(surface) = self.pip_surface(role).cloned() else {
            return;
        };
        self.where_pip_is(&surface, |app| {
            if let Some(pip) = app.monitor.pips.get_mut(&surface) {
                pip.app_id = app_id;
            }
        });
    }

    /// The app took it away.
    pub fn remove_pip(&mut self, role: &XxPipV1) {
        if let Some(surface) = self.pip_surface(role).cloned() {
            self.where_pip_is(&surface, |app| {
                app.hide_pip(&surface);
                app.monitor.pips.pips.retain(|pip| pip.role != *role);
            });
        }
    }

    /// Returns false if this was never sent.
    pub fn pip_acknowledged(&mut self, surface: &WlSurface, serial: Serial) -> bool {
        let known = self.where_pip_is(surface, |app| {
            app.monitor.pips.acknowledged(surface, serial)
        });
        known.unwrap_or(true)
    }

    /// Something was drawn. Returns false if it is not part of a picture-in-picture window.
    pub fn commit_pip(&mut self, root: &WlSurface) -> bool {
        let is_one = self.where_pip_is(root, |app| app.commit_pip_here(root));
        is_one == Some(true)
    }

    fn commit_pip_here(&mut self, root: &WlSurface) -> bool {
        let bounds = room(self.monitor.usable.size);
        let (corner, now) = (self.monitor.pips.free_corner(), self.now());
        let Some(pip) = self.monitor.pips.get_mut(root) else {
            return false;
        };
        if pip.closed {
            return true;
        }
        if !has_content(root) {
            if pip.opened.is_some() {
                self.hide_pip(root);
                self.monitor.pips.get_mut(root).map(Pip::reset);
            } else if pip.sent.is_empty() && pip.seen.is_none() {
                pip.configure(Size::default(), bounds);
            }
            return true;
        }
        pip.everything = bbox_from_surface_tree(root, (0, 0));
        pip.geometry = geometry(root, pip.everything);
        let size = pip.geometry.size;
        // Once it is asked for a size, one that differs may just be late. Firefox even draws
        // before it has answered the first time, which the protocol does not allow. As it
        // chooses the size then, that does no harm.
        if pip.asked.is_empty() {
            pip.natural = Some(size);
        }
        if pip.opened.is_none() {
            pip.opened = Some(now);
            pip.corner = corner;
            let app_id = pip.app_id.clone();
            self.monitor.pips.closing.remove(root);
            let program = self.program_of(root);
            info!(app_id, program, ?size, "New picture-in-picture window");
            self.report("Picture-in-picture opened");
        }
        if let Some(output) = &self.monitor.output {
            with_surfaces_surface_tree(root, |surface, _| output.enter(surface));
        }
        true
    }

    /// Take it off the screen.
    fn hide_pip(&mut self, surface: &WlSurface) {
        self.monitor
            .pips
            .drag
            .take_if(|drag| drag.surface == *surface);
        self.monitor
            .pips
            .focused
            .take_if(|(focused, _)| focused == surface);
        let Some(pip) = self.monitor.pips.get(surface) else {
            return;
        };
        if pip.opened.is_none() || pip.closed {
            return;
        }
        let place = self.pip_place(pip);
        self.monitor
            .pips
            .closing
            .push(surface.clone(), place, self.now());
        if let (Some(output), true) = (&self.monitor.output, surface.alive()) {
            with_surfaces_surface_tree(surface, |surface, _| output.leave(surface));
        }
        self.report("Picture-in-picture closed");
        self.monitor.needs_redraw = true;
    }

    /// Close the one that has the keyboard. Returns false if none has.
    pub fn close_pip(&mut self) -> bool {
        let Some(surface) = self.focused_pip().cloned() else {
            return false;
        };
        self.hide_pip(&surface);
        if let Some(pip) = self.monitor.pips.get_mut(&surface) {
            pip.closed = true;
            pip.role.closed();
        }
        true
    }

    /// Where it is on the screen.
    fn pip_place(&self, pip: &Pip) -> Rectangle<f64, Logical> {
        let size = pip.geometry.size;
        let drag = self.monitor.pips.drag.as_ref();
        let drag = drag.filter(|drag| drag.surface == pip.surface);
        let at_rest = || {
            let timing = self.config.animations.timing(Kind::Slide);
            let left = 1.0 - timing.progress(pip.since, self.monitor.pips.now);
            let rest = pip.corner.place(size, self.monitor.pips.area);
            rest.to_f64() + pip.away.upscale(left)
        };
        let corner = match drag.map(|drag| (&drag.holding, drag.pos)) {
            Some((Holding::Move(held_at), pos)) => {
                let area = self.monitor.usable.to_f64();
                let corner = pos - *held_at - area.loc;
                let most = (self.monitor.usable.size - size).to_f64();
                let x = corner.x.min(most.w).max(0.0);
                let y = corner.y.min(most.h).max(0.0);
                area.loc + Point::from((x, y))
            }
            Some((Holding::Resize(edges, _, before), _)) => edges.place(*before, size.to_f64()),
            Some((Holding::Pinch(_), _)) | None => at_rest(),
        };
        Rectangle::new(corner, size.to_f64())
    }

    /// Where one is on the screen.
    pub fn place_of_pip(&self, surface: &WlSurface) -> Option<Rectangle<f64, Logical>> {
        let pip = self
            .monitor
            .pips
            .get(surface)
            .filter(|pip| pip.is_showing())?;
        Some(self.pip_place(pip))
    }

    /// Those on the screen, topmost first.
    pub fn visible_pips(&self) -> impl Iterator<Item = Shown<'_>> {
        let timing = self.config.animations.timing(Kind::WindowOpen);
        let pips = self.monitor.pips.pips.iter().rev();
        pips.filter(|pip| pip.is_showing()).map(move |pip| {
            let drag = self.monitor.pips.drag.as_ref();
            Shown {
                surface: &pip.surface,
                place: self.pip_place(pip),
                inset: pip.geometry.loc,
                shown: timing.progress(pip.opened.unwrap_or_default(), self.monitor.pips.now),
                is_plain: pip.geometry == pip.everything,
                is_held: drag.is_some_and(|drag| drag.surface == pip.surface),
                outline: &pip.outline,
                handle: &pip.handle,
            }
        })
    }

    /// Closed ones that are still showing, with how much there is to see of them.
    pub fn closing_pips(&self) -> impl Iterator<Item = (&WlSurface, Rectangle<f64, Logical>, f64)> {
        let timing = self.config.animations.timing(Kind::WindowClose);
        self.monitor
            .pips
            .closing
            .iter(timing, self.monitor.pips.now)
    }

    /// The surface under a point on screen, and where it starts.
    pub fn pip_surface_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let all = WindowSurfaceType::ALL;
        self.visible_pips().find_map(|pip| {
            let menus = PopupManager::popups_for_surface(pip.surface);
            let menu = menus.into_iter().find_map(|(popup, offset)| {
                let origin = pip.place.loc + (offset - popup.geometry().loc).to_f64();
                let under =
                    under_from_surface_tree(popup.wl_surface(), point - origin, (0, 0), all);
                under.map(|(surface, offset)| (surface, origin + offset.to_f64()))
            });
            menu.or_else(|| {
                if !pip.place.contains(point) {
                    return None;
                }
                let origin = pip.place.loc - pip.inset.to_f64();
                let under = under_from_surface_tree(pip.surface, point - origin, (0, 0), all);
                under.map(|(surface, offset)| (surface, origin + offset.to_f64()))
            })
        })
    }

    pub fn is_on_pip(&self, point: Point<f64, Logical>) -> bool {
        self.visible_pips().any(|pip| pip.place.contains(point))
    }

    /// Start dragging one if its handle is at this point.
    pub fn grab_pip(&mut self, holder: Holder, pos: Point<f64, Logical>) -> bool {
        if self.monitor.pips.drag.is_some()
            || self.lock.is_locked()
            || self.layer_surface_under(&ABOVE, pos).is_some()
        {
            return false;
        }
        let found = self.visible_pips().find_map(|pip| {
            if pip.place.contains(pos) {
                return Some(None);
            }
            let on_handle = is_on_handle(holder, pos - self.handle_of(pip.place));
            on_handle.then(|| Some((pip.surface.clone(), pip.place.loc)))
        });
        let Some((surface, corner)) = found.flatten() else {
            return false;
        };
        self.start_pip_drag(holder, surface, Holding::Move(pos - corner), pos);
        true
    }

    /// A second finger landed. If the two are for a picture-in-picture window, they resize it.
    pub fn pinch_pip(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: Duration) -> bool {
        let finger = Holder::Finger(slot);
        if let Some(Drag {
            holding: Holding::Pinch(pinch),
            ..
        }) = &mut self.monitor.pips.drag
        {
            // If both were held back at the edge of the screen until now, this is where the
            // second one landed. It may be further by now.
            let mut fingers = pinch.fingers.iter_mut();
            let Some(landed) = fingers.find(|(held, _)| *held == slot) else {
                return false;
            };
            landed.1 = pos;
            pinch.apart = pinch.apart().max(1.0);
            return true;
        }
        let Some((other, other_pos)) = self.other_touch_for_pip(slot) else {
            return false;
        };
        let fingers = [(other, other_pos), (slot, pos)];
        let is_covered = |pos| self.layer_surface_under(&ABOVE, pos).is_some();
        if self.lock.is_locked() || fingers.iter().any(|(_, pos)| is_covered(*pos)) {
            return false;
        }
        // It is small, so one of them may be a little beside it.
        let found = self.visible_pips().find(|pip| {
            let mut around = pip.place;
            around.loc -= Point::from((REACH, REACH));
            around.size += Size::from((2.0 * REACH, 2.0 * REACH));
            fingers.iter().any(|(_, pos)| pip.place.contains(*pos))
                && fingers.iter().all(|(_, pos)| around.contains(*pos))
        });
        let Some(surface) = found.map(|pip| pip.surface.clone()) else {
            return false;
        };
        // The first finger is no longer the app's, and does not drag it by its handle.
        self.cancel_app_touches(slot, time);
        self.focus_touched_pip(&surface);
        let Some(pip) = self.monitor.pips.get(&surface) else {
            return false;
        };
        let size = pip.natural.unwrap_or(pip.geometry.size);
        let pinch = PinchedPip {
            fingers,
            apart: distance(fingers[0].1, fingers[1].1).max(1.0),
            before: fit(size, room(self.monitor.usable.size)),
        };
        self.set_touch_owner(other, TouchOwner::Pip);
        self.start_pip_drag(finger, surface, Holding::Pinch(pinch), pos);
        true
    }

    fn start_pip_drag(
        &mut self,
        holder: Holder,
        surface: WlSurface,
        holding: Holding,
        pos: Point<f64, Logical>,
    ) {
        self.report("Picture-in-picture grabbed");
        self.monitor.pips.drag = Some(Drag {
            holder,
            surface,
            holding,
            pos,
        });
        self.monitor.needs_redraw = true;
    }

    /// The app wants its window to follow the finger or mouse that is on it.
    pub fn pip_move_requested(&mut self, role: &XxPipV1, serial: Serial) {
        self.pip_drag_requested(role, serial, |start, place| {
            Holding::Move(start - place.loc)
        });
    }

    /// The same for some of its edges.
    pub fn pip_resize_requested(&mut self, role: &XxPipV1, serial: Serial, edges: Edges) {
        self.pip_drag_requested(role, serial, |start, place| {
            Holding::Resize(edges, start, place)
        });
    }

    fn pip_drag_requested(
        &mut self,
        role: &XxPipV1,
        serial: Serial,
        holding: impl FnOnce(Point<f64, Logical>, Rectangle<f64, Logical>) -> Holding,
    ) {
        let Some(surface) = self.pip_surface(role).cloned() else {
            return;
        };
        self.where_pip_is(&surface, |app| {
            let Some(place) = app.place_of_pip(&surface) else {
                return;
            };
            if app.monitor.pips.drag.is_some() || app.lock.is_locked() {
                return;
            }
            if let Some(drag) = app.take_app_drag(&surface, serial) {
                if let Holder::Finger(slot) = drag.holder {
                    app.set_touch_owner(slot, TouchOwner::Pip);
                }
                let holding = holding(drag.start, place);
                app.start_pip_drag(drag.holder, surface.clone(), holding, drag.start);
                app.drag_pip(drag.holder, drag.pos);
            }
        });
    }

    /// Returns false if this is not what holds one.
    pub fn drag_pip(&mut self, holder: Holder, pos: Point<f64, Logical>) -> bool {
        let most = room(self.monitor.usable.size);
        let Some(drag) = self
            .monitor
            .pips
            .drag
            .as_mut()
            .filter(|d| d.is_held_by(holder))
        else {
            return false;
        };
        drag.pos = pos;
        let size = match &mut drag.holding {
            Holding::Move(_) => None,
            Holding::Resize(edges, start, before) => {
                Some(edges.resize(before.size.to_i32_round(), pos - *start, most))
            }
            Holding::Pinch(pinch) => {
                let mut fingers = pinch.fingers.iter_mut();
                if let Some(finger) = fingers.find(|f| Holder::Finger(f.0) == holder) {
                    finger.1 = pos;
                }
                Some(pinch.size(most))
            }
        };
        if let Some(size) = size {
            let surface = drag.surface.clone();
            if let Some(pip) = self.monitor.pips.get_mut(&surface) {
                pip.natural = Some(size);
            }
        }
        self.monitor.needs_redraw = true;
        true
    }

    /// Let it go to the nearest corner. One that is there already takes its old place.
    pub fn release_pip(&mut self, holder: Holder) -> bool {
        let Some(drag) = self
            .monitor
            .pips
            .drag
            .as_ref()
            .filter(|d| d.is_held_by(holder))
        else {
            return false;
        };
        let surface = drag.surface.clone();
        let moved = matches!(drag.holding, Holding::Move(_));
        let place = self.place_of_pip(&surface);
        self.monitor.pips.drag = None;
        if let Some(place) = place {
            let middle = place.loc + place.size.downscale(2.0).to_point();
            let corner = match self.monitor.pips.get(&surface) {
                Some(pip) if !moved => pip.corner,
                _ => Corner::nearest(middle, self.monitor.usable.to_f64()),
            };
            self.send_pip_to(&surface, corner, place.loc);
        }
        self.report("Picture-in-picture released");
        true
    }

    /// Let one slide to a corner, starting at `from`.
    fn send_pip_to(&mut self, surface: &WlSurface, corner: Corner, from: Point<f64, Logical>) {
        let (area, now) = (self.monitor.pips.area, self.now());
        let Some(before) = self.monitor.pips.get(surface).map(|pip| pip.corner) else {
            return;
        };
        let mut others = self.monitor.pips.pips.iter();
        let other = others.find(|p| p.is_showing() && p.surface != *surface && p.corner == corner);
        let other = other.map(|pip| (pip.surface.clone(), self.pip_place(pip).loc));
        let mut set_off = |surface: &WlSurface, corner: Corner, from: Point<f64, Logical>| {
            if let Some(pip) = self.monitor.pips.get_mut(surface) {
                pip.corner = corner;
                pip.away = from - corner.place(pip.geometry.size, area).to_f64();
                pip.since = now;
            }
        };
        set_off(surface, corner, from);
        if let Some((other, from)) = other.filter(|_| corner != before) {
            set_off(&other, before, from);
        }
        self.monitor.pips.corner = corner;
        self.monitor.needs_redraw = true;
    }

    /// Send the one with the keyboard, or else the topmost one, to the next corner.
    pub fn move_pip_on(&mut self) {
        let surface = self.focused_pip().cloned().or_else(|| {
            let mut pips = self.monitor.pips.pips.iter().rev();
            pips.find(|p| p.is_showing()).map(|p| p.surface.clone())
        });
        let Some(surface) = surface else {
            return;
        };
        if let (Some(pip), None) = (self.monitor.pips.get(&surface), &self.monitor.pips.drag) {
            let (corner, from) = (pip.corner.next(), self.pip_place(pip).loc);
            self.send_pip_to(&surface, corner, from);
        }
    }

    /// The one that gets the keyboard.
    pub fn focused_pip(&self) -> Option<&WlSurface> {
        self.monitor
            .pips
            .focused
            .as_ref()
            .map(|(surface, _)| surface)
    }

    /// Note what was touched. A picture-in-picture window has the keyboard from then on,
    /// until something else is touched or comes to the front.
    pub fn focus_touched_pip(&mut self, root: &WlSurface) {
        if self.monitor.pips.get(root).is_none() {
            self.monitor.pips.focused = None;
            return;
        }
        let window = self.window_surface_in_front();
        self.monitor.pips.focused = Some((root.clone(), window));
        if let Some(index) = self
            .monitor
            .pips
            .pips
            .iter()
            .position(|p| p.surface == *root)
        {
            let pip = self.monitor.pips.pips.remove(index);
            self.monitor.pips.pips.push(pip);
        }
        self.monitor.needs_redraw = true;
    }

    fn window_surface_in_front(&self) -> Option<WlSurface> {
        let window = self.focused_window()?;
        window.wl_surface().map(|surface| surface.into_owned())
    }

    /// Keep them up to date. Run after every batch of events.
    pub fn update_pips(&mut self) {
        if self.monitor.pips.pips.is_empty() {
            self.monitor.pips.area = self.monitor.usable;
            return;
        }
        if let Some((_, before)) = &self.monitor.pips.focused {
            if *before != self.window_surface_in_front() {
                self.monitor.pips.focused = None;
            }
        }
        if self.monitor.pips.area != self.monitor.usable {
            // From where they are now to where they go.
            let showing = self.monitor.pips.pips.iter().filter(|pip| pip.is_showing());
            let places: Vec<_> = showing
                .map(|pip| (pip.surface.clone(), self.pip_place(pip).loc))
                .collect();
            self.monitor.pips.area = self.monitor.usable;
            let (area, now) = (self.monitor.usable, self.now());
            for (surface, from) in places {
                if let Some(pip) = self.monitor.pips.get_mut(&surface) {
                    let rest = pip.corner.place(pip.geometry.size, area);
                    pip.away = from - rest.to_f64();
                    pip.since = now;
                }
            }
            self.monitor.needs_redraw = true;
        }
        let most = room(self.monitor.usable.size);
        for pip in &mut self.monitor.pips.pips {
            // While one is being resized, let slow apps finish one size before asking for
            // the next.
            if !pip.is_showing() || !pip.sent.is_empty() || pip.seen != Some(pip.asked) {
                continue;
            }
            let Some(natural) = pip.natural else {
                continue;
            };
            let wanted = fit(natural, most);
            let has_it = if pip.asked.is_empty() {
                pip.geometry.size == wanted
            } else {
                pip.asked == wanted
            };
            if !has_it {
                pip.configure(wanted, most);
            }
        }
    }

    /// Whether the next frame will differ even if nothing else happens.
    pub fn pips_are_moving(&self) -> bool {
        let pips = &self.monitor.pips;
        let opening = self.config.animations.timing(Kind::WindowOpen);
        let slide = self.config.animations.timing(Kind::Slide);
        let moving = |pip: &Pip| {
            let is_opening = pip.opened.is_some_and(|o| !opening.is_over(o, pips.now));
            let is_away = pip.away != Point::default() && !slide.is_over(pip.since, pips.now);
            pip.is_showing() && (is_opening || is_away)
        };
        !pips.closing.is_empty() || pips.pips.iter().any(moving)
    }

    /// Advance the animations to `now`.
    pub fn tick_pips(&mut self, now: Duration) {
        let timing = self.config.animations.timing(Kind::WindowClose);
        self.monitor.pips.now = now;
        self.monitor.pips.closing.tick(timing, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Rectangle<i32, Logical> {
        Rectangle::new((0, 40).into(), (600, 360).into())
    }

    #[test]
    fn they_stay_in_the_nearest_corner_of_the_free_part_of_the_screen() {
        let place = |corner: Corner, w, h| {
            let place = corner.place((w, h).into(), area());
            (place.x, place.y)
        };
        assert_eq!(place(Corner::TopLeft, 200, 100), (16, 56));
        assert_eq!(place(Corner::TopRight, 200, 100), (384, 56));
        assert_eq!(place(Corner::BottomRight, 200, 100), (384, 284));
        assert_eq!(place(Corner::BottomLeft, 200, 100), (16, 284));
        // The app may not have shrunk yet.
        assert_eq!(place(Corner::BottomRight, 700, 100), (0, 284));

        let nearest = |x, y| Corner::nearest((x, y).into(), area().to_f64());
        assert_eq!(nearest(299.0, 219.0), Corner::TopLeft);
        assert_eq!(nearest(301.0, 219.0), Corner::TopRight);
        assert_eq!(nearest(301.0, 221.0), Corner::BottomRight);
        assert_eq!(nearest(299.0, 221.0), Corner::BottomLeft);
    }

    #[test]
    fn they_shrink_to_fit_but_keep_their_shape() {
        let most = room(area().size);
        assert_eq!(most, (568, 328).into());
        assert_eq!(fit((320, 180).into(), most), (320, 180).into());
        assert_eq!(fit((1136, 400).into(), most), (568, 200).into());
        assert_eq!(fit((400, 656).into(), most), (200, 328).into());
    }

    #[test]
    fn corners_resize_them_without_changing_their_shape() {
        let most = Size::from((568, 328));
        let resize = |bits, x, y| {
            let size = Edges::from_bits(bits).resize((200, 100).into(), (x, y).into(), most);
            (size.w, size.h)
        };
        let (left, bottom_right, top_left) = (4, 10, 5);
        assert_eq!(resize(left, -50.0, 30.0), (250, 100));
        assert_eq!(resize(bottom_right, 100.0, 0.0), (300, 150));
        assert_eq!(resize(top_left, -100.0, -60.0), (320, 160));
        assert_eq!(resize(bottom_right, 900.0, 0.0), (568, 284));
        assert_eq!(resize(bottom_right, -190.0, -90.0), (136, 68));

        // The opposite corner stays where it is.
        let before = Rectangle::new((384.0, 284.0).into(), (200.0, 100.0).into());
        let place = Edges::from_bits(top_left).place(before, (300.0, 150.0).into());
        assert_eq!(place, (284.0, 234.0).into());
    }
}
