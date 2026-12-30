//! What fingers and the mouse do on the bar.
//!
//! This knows nothing about Wayland. Positions are in logical pixels on the bar's surface.
//! `at` is the time of an event in milliseconds, as the compositor has it, which is what
//! speeds and flicks are measured by. `now` is the time here, for things that happen while a
//! finger keeps still.

use std::time::Duration;

use crate::map::{self, Look, Piece, Strip};

/// Movement before a finger does something other than tap.
const SLOP: f64 = 8.0;
/// The same while the previews are open.
const OPEN_SLOP: f64 = 12.0;
/// The previews open after this long.
pub const HOLD_TIME: Duration = Duration::from_millis(500);
/// A slide that is over by then is a flick: exactly one window, and the bar stays small.
const FLICK_TIME: Duration = Duration::from_millis(190);
/// The same from when the finger landed, in milliseconds.
const FLICK_WHOLE: f64 = 230.0;
/// A flick has to go this far.
const FLICK_DISTANCE: f64 = 18.0;
/// How far the strip goes along with a finger while that could be a flick, in windows.
const FLICK_PEEK: f64 = 0.6;
/// Finger movement for one window: with short slides, and before others grow the bar.
const SHORT_STEP: f64 = 44.0;
/// The same for fingers that hold on to the windows, and the space that they need at the sides.
const HOLD_STEP: f64 = 84.0;
const HOLD_EDGE: f64 = 70.0;
const PEEK_STEP: f64 = 90.0;
/// Shortest step near the edge of the screen, and the space left there.
const LEAST_STEP: f64 = 12.0;
const EDGE: f64 = 12.0;
/// Letting go at this speed goes one window on, in pixels per second.
const NUDGE: f64 = 100.0;
/// How far up a finger has to go, or how fast (in pixels per second).
const UP_DISTANCE: f64 = 40.0;
const UP_SPEED: f64 = 400.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Overview,
    Keyboard,
}

/// What the bar should do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    /// Move the strip to here, in pages.
    Slide(f64),
    /// Go to a page and let go of the strip.
    Page(usize),
    /// Go to a window, by its number.
    Window(u32),
    /// Make the bar large, and bring it to the finger if this says where that is.
    Grow(Option<f64>),
    /// Make it thin again.
    Shrink,
    /// Show or hide the previews.
    Open(Option<f64>),
    Close,
    Run(Command),
    /// Go to the empty page, to start something.
    New(usize),
    /// Look for an app or a window.
    Search,
    /// Open the menu of a window, by its number.
    Menu(u32),
}

/// From the settings and backend capabilities.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    pub start_anywhere: bool,
    pub short_slides: bool,
    pub strip_physics: bool,
    pub live_previews: bool,
    pub show_keys: bool,
    pub compositor_edge_gestures: bool,
}

/// What is on the bar at the moment.
pub struct Scene<'a> {
    pub strip: &'a Strip,
    pub needs: &'a [f64],
    pub pieces: &'a [Piece],
    pub look: &'a Look,
    pub options: Options,
    /// The previews are open or opening.
    pub open: bool,
}

impl Scene<'_> {
    /// Whether slides count from where they begin.
    fn is_relative(&self) -> bool {
        !self.look.desktop && (self.options.start_anywhere || self.options.short_slides)
    }

    fn last(&self) -> f64 {
        self.strip.pages as f64
    }

    /// Where a slide goes that began at `from` pages with the finger at `x0`.
    fn slide(&self, x: f64, x0: f64, from: f64) -> f64 {
        if !self.is_relative() {
            return map::pointed_at(self.strip, self.needs, self.look, x);
        }
        let way = x - x0;
        let step = if self.options.short_slides {
            SHORT_STEP
        } else {
            let large = Look {
                grown: 1.0,
                ..*self.look
            };
            map::frame(&large).w / (self.last() + 1.0)
        };
        self.stepped(way, x0, from, step, EDGE)
    }

    /// How far `way` goes in steps of this size, or shorter ones so that all windows on that
    /// side are in reach before the screen ends.
    fn stepped(&self, way: f64, x0: f64, from: f64, step: f64, edge: f64) -> f64 {
        let (windows, room) = if way < 0.0 {
            (from, x0 - edge)
        } else {
            (self.last() - from, self.look.width - x0 - edge)
        };
        let step = if windows > 0.0 {
            (room / windows).clamp(LEAST_STEP, step.max(LEAST_STEP))
        } else {
            step
        };
        (from + way / step).clamp(0.0, self.last())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    /// It has not moved.
    None,
    Sideways,
    /// Up, down, or it has done what it was for.
    Other,
}

#[derive(Debug, Clone)]
struct Finger {
    id: i32,
    landed: (f64, f64),
    landed_at: f64,
    /// When, by the clock here.
    down: Duration,
    way: Way,
    /// Where the finger was when it began to slide, and the page then.
    x0: f64,
    from: f64,
    /// When the slide began.
    slide: Option<Duration>,
    /// The bar is large, so this is no flick.
    big: bool,
    /// Where the strip was last sent.
    to: f64,
    last: (f64, f64),
    /// Recent positions for release velocity, in pixels per second.
    trail: tap_gesture::VelocityTracker2D,
    /// The previews were open when it landed.
    was_open: bool,
    /// It landed on a piece, or near one.
    on_map: bool,
}

/// Fingers that hold on to the windows, not the bar.
#[derive(Debug, Clone, Copy)]
struct Hold {
    x: f64,
    /// How far they had gone when they began to slide, and the page then.
    slide: Option<(f64, f64)>,
    /// Where the strip was last sent.
    to: f64,
}

/// Follows the first finger, or the mouse.
#[derive(Debug, Default)]
pub struct Touch {
    hold: Option<Hold>,
    finger: Option<Finger>,
    /// A second one is there, too.
    second: Option<i32>,
}

impl Touch {
    pub fn is_down(&self) -> bool {
        self.finger.is_some() || self.hold.is_some()
    }

    /// Whether this finger has only touched the bar so far.
    pub fn is_tap(&self, id: i32) -> bool {
        let is_it = |finger: &Finger| finger.id == id && finger.way == Way::None;
        self.finger.as_ref().is_some_and(is_it) && self.second.is_none()
    }

    /// The page that a finger selects while the previews are open.
    #[cfg(test)]
    pub fn selected(&self) -> Option<f64> {
        let hold = self.hold.filter(|hold| hold.slide.is_some());
        let finger = self
            .finger
            .as_ref()
            .filter(|finger| finger.way == Way::Sideways);
        hold.map(|hold| hold.to).or(finger.map(|finger| finger.to))
    }

    /// Fingers hold still on the windows. This opens the previews.
    pub fn hold(&mut self, x: f64, scene: &Scene) -> Vec<Act> {
        if !scene.options.live_previews {
            return Vec::new();
        }
        self.finger = None;
        self.second = None;
        self.hold = Some(Hold {
            x,
            slide: None,
            to: scene.strip.focus as f64,
        });
        if scene.open {
            return Vec::new();
        }
        let comes = scene.options.start_anywhere && !scene.look.desktop;
        vec![Act::Open(comes.then_some(x))]
    }

    /// They went so far sideways since.
    pub fn hold_to(&mut self, distance: f64, scene: &Scene) -> Vec<Act> {
        let Some(hold) = self.hold.as_mut().filter(|_| scene.open) else {
            return Vec::new();
        };
        if hold.slide.is_none() && distance.abs() > OPEN_SLOP {
            hold.slide = Some((distance, scene.strip.focus as f64));
        }
        let Some((began, from)) = hold.slide else {
            return Vec::new();
        };
        let x = hold.x + began;
        hold.to = scene.stepped(distance - began, x, from, HOLD_STEP, HOLD_EDGE);
        vec![Act::Slide(hold.to)]
    }

    /// They let go. Without a slide the previews stay open, to tap one.
    pub fn hold_end(&mut self, scene: &Scene) -> Vec<Act> {
        let hold = self.hold.take().filter(|hold| hold.slide.is_some());
        match hold {
            Some(hold) if scene.open => vec![Act::Page(hold.to.round() as usize), Act::Close],
            _ => Vec::new(),
        }
    }

    /// The hold was cancelled. Discard it without switching pages, and close previews if open.
    pub fn hold_cancel(&mut self, scene: &Scene) -> Vec<Act> {
        if self.hold.take().is_some() && scene.open {
            vec![Act::Close]
        } else {
            Vec::new()
        }
    }

    /// The bar's surface got higher by this much. It grows at the top, so everything on it is
    /// further down now.
    pub fn moved_down(&mut self, by: f64) {
        if let Some(finger) = &mut self.finger {
            finger.landed.1 += by;
            finger.last.1 += by;
            finger.trail.shift((0.0, by));
        }
    }

    pub fn down(
        &mut self,
        id: i32,
        pos: (f64, f64),
        at: f64,
        now: Duration,
        scene: &Scene,
    ) -> Vec<Act> {
        if self.hold.is_some() {
            return Vec::new();
        }
        if let Some(finger) = &mut self.finger {
            if finger.way == Way::None && !scene.open {
                self.second = Some(id);
            }
            return Vec::new();
        }
        self.second = None;
        let map = map::frame(scene.look);
        let on_map = (map.x - 8.0..map.right() + 8.0).contains(&pos.0);
        if scene.open {
            if map::search(scene.look).contains(pos) {
                return vec![Act::Close, Act::Search];
            }
            if !on_map || pos.1 < map.y {
                return vec![Act::Close];
            }
        }
        let from = scene.strip.focus as f64;
        let mut trail = tap_gesture::VelocityTracker2D::new();
        trail.reset(tap_gesture::duration_from_millis(at), pos);
        self.finger = Some(Finger {
            id,
            landed: pos,
            landed_at: at,
            down: now,
            way: Way::None,
            x0: pos.0,
            from,
            slide: None,
            big: false,
            to: from,
            last: pos,
            trail,
            was_open: scene.open,
            on_map,
        });
        Vec::new()
    }

    pub fn motion(
        &mut self,
        id: i32,
        pos: (f64, f64),
        at: f64,
        now: Duration,
        scene: &Scene,
    ) -> Vec<Act> {
        let Some(finger) = self.finger.as_mut().filter(|finger| finger.id == id) else {
            return Vec::new();
        };
        finger
            .trail
            .push(tap_gesture::duration_from_millis(at), pos);
        finger.last = pos;
        let (dx, dy) = (pos.0 - finger.landed.0, pos.1 - finger.landed.1);
        if scene.open {
            if finger.way == Way::None && dx.abs() > OPEN_SLOP {
                finger.way = Way::Sideways;
                finger.x0 = pos.0;
                finger.from = scene.strip.focus as f64;
            }
            if finger.way == Way::Sideways {
                finger.to = scene.slide(pos.0, finger.x0, finger.from);
                return vec![Act::Slide(finger.to)];
            }
            return Vec::new();
        }
        if finger.way == Way::None && dx.hypot(dy) > SLOP {
            finger.way = Way::Other;
            if scene.options.strip_physics && dx.abs() > dy.abs() && self.second.is_none() {
                let anywhere = scene.options.start_anywhere && !scene.look.desktop;
                if finger.on_map || anywhere {
                    finger.way = Way::Sideways;
                    finger.x0 = pos.0;
                    finger.slide = Some(now);
                }
            }
        }
        match finger.way {
            Way::Sideways => vec![Act::Slide(aim(finger, pos.0, scene))],
            Way::Other
                if !scene.options.compositor_edge_gestures
                    && dy < -UP_DISTANCE
                    && dy.abs() > dx.abs() =>
            {
                self.swiped_up(scene.options)
            }
            _ => Vec::new(),
        }
    }

    fn swiped_up(&mut self, options: Options) -> Vec<Act> {
        let (command, allowed) = if self.second.is_some() {
            (Command::Keyboard, options.show_keys)
        } else {
            (Command::Overview, options.strip_physics)
        };
        self.finger = None;
        allowed.then_some(Act::Run(command)).into_iter().collect()
    }

    pub fn up(&mut self, id: i32, at: f64, scene: &Scene) -> Vec<Act> {
        let Some(finger) = self.finger.as_ref().filter(|finger| finger.id == id) else {
            return Vec::new();
        };
        let (dx, dy) = (
            finger.last.0 - finger.landed.0,
            finger.last.1 - finger.landed.1,
        );
        let speed = finger.trail.velocity(tap_gesture::duration_from_millis(at));
        if !scene.options.compositor_edge_gestures
            && finger.way == Way::Other
            && dy < -SLOP
            && speed.1 < -UP_SPEED
        {
            return self.swiped_up(scene.options);
        }
        let Some(finger) = self.finger.take() else {
            return Vec::new();
        };
        if scene.open {
            return match finger.way {
                Way::Sideways => vec![Act::Page(finger.to.round() as usize), Act::Close],
                // A finger that only opened them can let go.
                Way::None if finger.was_open => {
                    if let Some(window) = menu_at(finger.landed, scene) {
                        return vec![Act::Menu(window)];
                    }
                    let mut acts = tapped(finger.landed, scene);
                    acts.insert(acts.len().min(1), Act::Close);
                    acts
                }
                _ => Vec::new(),
            };
        }
        match finger.way {
            Way::None => tapped(finger.landed, scene),
            Way::Other => Vec::new(),
            Way::Sideways => {
                let quick = !finger.big || at - finger.landed_at < FLICK_WHOLE;
                let one = if dx.abs() > FLICK_DISTANCE {
                    dx.signum()
                } else {
                    0.0
                };
                let mut page = finger.to.round();
                if quick {
                    page = finger.from + one;
                } else if page == finger.from && speed.0 * one > NUDGE {
                    page += one;
                }
                let page = page.clamp(0.0, scene.last()) as usize;
                vec![Act::Page(page), Act::Shrink]
            }
        }
    }

    /// The compositor took the fingers away.
    pub fn cancel(&mut self, scene: &Scene) -> Vec<Act> {
        self.second = None;
        match self.finger.take() {
            Some(finger) if finger.way == Way::Sideways => {
                vec![Act::Page(scene.strip.focus), Act::Close, Act::Shrink]
            }
            Some(_) if scene.open => vec![Act::Close],
            _ => Vec::new(),
        }
    }

    /// When to call `wait` if nothing else happens.
    pub fn deadline(&self, open: bool, options: Options) -> Option<Duration> {
        let finger = self.finger.as_ref().filter(|_| !open)?;
        match finger.way {
            Way::None if options.live_previews && self.second.is_none() => {
                Some(finger.down + HOLD_TIME)
            }
            Way::Sideways if options.strip_physics && !finger.big => {
                Some(finger.slide? + FLICK_TIME)
            }
            _ => None,
        }
    }

    /// The time is up.
    pub fn wait(&mut self, now: Duration, scene: &Scene) -> Vec<Act> {
        if self
            .deadline(scene.open, scene.options)
            .is_none_or(|time| now < time)
        {
            return Vec::new();
        }
        let Some(finger) = &mut self.finger else {
            return Vec::new();
        };
        let come = scene.options.start_anywhere && !scene.look.desktop;
        let come = come.then_some(finger.last.0);
        if finger.way == Way::None {
            return vec![Act::Open(come)];
        }
        finger.big = true;
        let to = aim(finger, finger.last.0, scene);
        vec![Act::Grow(come), Act::Slide(to)]
    }
}

/// Where the strip should go for a finger that slides.
fn aim(finger: &mut Finger, x: f64, scene: &Scene) -> f64 {
    let mut to = scene.slide(x, finger.x0, finger.from);
    if !finger.big {
        if !scene.is_relative() {
            to = finger.from + (x - finger.landed.0) / PEEK_STEP;
        }
        to = to.clamp(finger.from - FLICK_PEEK, finger.from + FLICK_PEEK);
    }
    finger.to = to.clamp(0.0, scene.last());
    finger.to
}

/// The window whose menu button is here. Those are only on previews.
fn menu_at(pos: (f64, f64), scene: &Scene) -> Option<u32> {
    let piece = &scene.pieces[map::piece_at(scene.pieces, pos)?];
    let window = &scene.strip.windows[piece.window?];
    let button = map::menu_button(piece.place)?;
    (window.in_tray && button.contains(pos)).then_some(window.id)
}

/// Go to what is under a finger. The empty screen is for opening something.
fn tapped(pos: (f64, f64), scene: &Scene) -> Vec<Act> {
    let Some(hit) = map::piece_at(scene.pieces, pos) else {
        return Vec::new();
    };
    let piece = &scene.pieces[hit];
    match piece.window {
        Some(window) => vec![Act::Window(scene.strip.windows[window].id)],
        None => vec![Act::New(piece.page)],
    }
}

/// Follows a finger on the windows above the previews, which move along with it.
#[derive(Debug)]
pub struct Drag {
    finger: Option<i32>,
    gate: tap_gesture::DragGate,
    trail: tap_gesture::VelocityTracker,
}

impl Default for Drag {
    fn default() -> Self {
        Self {
            finger: None,
            gate: tap_gesture::DragGate::new((0.0, 0.0), OPEN_SLOP),
            trail: tap_gesture::VelocityTracker::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DragAct {
    /// Stop the windows.
    Grab,
    /// Distance since then.
    Move(f64),
    /// Let go at this speed, in pixels per second.
    Fling(f64),
    Tap(f64, f64),
}

impl Drag {
    pub fn down(&mut self, id: i32, pos: (f64, f64), at: f64) -> Vec<DragAct> {
        if self.finger.is_some() {
            return Vec::new();
        }
        let mut trail = tap_gesture::VelocityTracker::new();
        trail.push(tap_gesture::duration_from_millis(at), pos.0);
        *self = Self {
            finger: Some(id),
            gate: tap_gesture::DragGate::new(pos, OPEN_SLOP),
            trail,
        };
        Vec::new()
    }

    pub fn motion(&mut self, id: i32, pos: (f64, f64), at: f64) -> Vec<DragAct> {
        if self.finger != Some(id) {
            return Vec::new();
        }
        self.trail
            .push(tap_gesture::duration_from_millis(at), pos.0);
        let mut acts = Vec::new();
        let was_moving = self.gate.is_dragging();
        if self.gate.update((pos.0, self.gate.origin().1)).is_some() {
            if !was_moving {
                self.gate.set_origin(pos);
                acts.push(DragAct::Grab);
            }
            acts.push(DragAct::Move(self.gate.delta(pos).0));
        }
        acts
    }

    pub fn up(&mut self, id: i32, at: f64) -> Vec<DragAct> {
        if self.finger != Some(id) {
            return Vec::new();
        }
        self.finger = None;
        if !self.gate.is_dragging() {
            let start = self.gate.origin();
            return vec![DragAct::Tap(start.0, start.1)];
        }
        let speed = self.trail.velocity(tap_gesture::duration_from_millis(at));
        vec![DragAct::Fling(speed)]
    }

    pub fn cancel(&mut self) -> Vec<DragAct> {
        self.finger = None;
        if self.gate.is_dragging() {
            self.gate.reset(self.gate.origin());
            vec![DragAct::Fling(0.0)]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::tests::{look, strip};

    const NEEDS: [f64; 9] = [120.0; 9];
    const Y: f64 = 25.0;

    struct Bar {
        touch: Touch,
        strip: Strip,
        look: Look,
        options: Options,
        open: bool,
        time: f64,
    }

    impl Bar {
        /// Eight windows, with the fourth showing.
        fn new(start_anywhere: bool, short_slides: bool) -> Self {
            let mut strip = strip(&[0, 1, 2, 3, 4, 5, 6, 7]);
            (strip.focus, strip.position) = (3, 3.0);
            Self {
                touch: Touch::default(),
                strip,
                look: look(),
                options: Options {
                    start_anywhere,
                    short_slides,
                    strip_physics: true,
                    live_previews: true,
                    show_keys: true,
                    compositor_edge_gestures: false,
                },
                open: false,
                time: 0.0,
            }
        }

        fn with(&mut self, what: impl FnOnce(&mut Touch, &Scene) -> Vec<Act>) -> Vec<Act> {
            let pieces = map::pieces(&self.strip, &NEEDS, &self.look);
            let scene = Scene {
                strip: &self.strip,
                needs: &NEEDS,
                pieces: &pieces,
                look: &self.look,
                options: self.options,
                open: self.open,
            };
            what(&mut self.touch, &scene)
        }

        fn down(&mut self, x: f64, y: f64) -> Vec<Act> {
            let (time, now) = (self.time, self.now());
            self.with(|touch, scene| touch.down(0, (x, y), time, now, scene))
        }

        /// Move there in this many milliseconds.
        fn go(&mut self, from: (f64, f64), to: (f64, f64), millis: f64) -> Vec<Act> {
            let mut acts = Vec::new();
            let steps = (millis / 8.0).max(1.0) as u32;
            for step in 1..=steps {
                self.time += millis / f64::from(steps);
                let part = f64::from(step) / f64::from(steps);
                let pos = (
                    from.0 + (to.0 - from.0) * part,
                    from.1 + (to.1 - from.1) * part,
                );
                let (time, now) = (self.time, self.now());
                acts.extend(self.with(|touch, scene| touch.wait(now, scene)));
                acts.extend(self.with(|touch, scene| touch.motion(0, pos, time, now, scene)));
            }
            acts
        }

        fn up(&mut self) -> Vec<Act> {
            let time = self.time;
            self.with(|touch, scene| touch.up(0, time, scene))
        }

        fn now(&self) -> Duration {
            Duration::from_secs_f64(self.time / 1000.0)
        }

        fn middle_of(&self, page: usize) -> f64 {
            let pieces = map::pieces(&self.strip, &NEEDS, &self.look);
            let place = pieces.iter().find(|p| p.page == page).unwrap().place;
            place.x + place.w / 2.0
        }
    }

    const ALL_OPTIONS: [(bool, bool); 4] =
        [(true, true), (true, false), (false, true), (false, false)];

    #[test]
    fn a_flick_goes_one_window_and_the_bar_stays_small() {
        for (anywhere, short) in ALL_OPTIONS {
            for (dx, page) in [(30.0, 4), (130.0, 4), (-60.0, 2), (12.0, 3)] {
                let mut bar = Bar::new(anywhere, short);
                bar.down(684.0, Y);
                let acts = bar.go((684.0, Y), (684.0 + dx, Y), 120.0);
                assert!(acts.iter().all(|act| match act {
                    Act::Slide(to) => (to - 3.0).abs() <= FLICK_PEEK + 0.01,
                    _ => false,
                }));
                assert_eq!(bar.up(), [Act::Page(page), Act::Shrink], "{dx}");
            }
        }
    }

    #[test]
    fn a_short_slide_goes_from_window_to_window() {
        let mut bar = Bar::new(true, true);
        // Far from the bar itself.
        bar.down(1000.0, Y);
        let acts = bar.go((1000.0, Y), (1000.0 + 9.0 + 2.0 * 44.0, Y), 600.0);
        assert!(acts.iter().any(|act| matches!(act, Act::Grow(Some(_)))));
        let Some(Act::Slide(to)) = acts.last() else {
            panic!("{acts:?}");
        };
        assert!((to - 5.0).abs() < 0.2, "{to}");
        assert_eq!(bar.up(), [Act::Page(5), Act::Shrink]);

        // All windows are in reach, however close the edge of the screen is.
        for (x, end, page) in [(120.0, 5.0, 0), (1250.0, 1363.0, 8)] {
            let mut bar = Bar::new(true, true);
            bar.down(x, Y);
            bar.go((x, Y), (end, Y), 600.0);
            assert_eq!(bar.up()[0], Act::Page(page));
        }
    }

    #[test]
    fn fingers_on_the_windows_can_hold_the_bar() {
        let hold = |bar: &mut Bar, x: f64| {
            let acts = bar.with(|touch, scene| touch.hold(x, scene));
            bar.open = true;
            acts
        };
        let mut bar = Bar::new(true, true);
        assert_eq!(hold(&mut bar, 600.0), [Act::Open(Some(600.0))]);
        // Without a slide, the previews stay for a tap.
        assert_eq!(bar.with(|touch, scene| touch.hold_to(9.0, scene)), []);
        assert_eq!(bar.with(|touch, scene| touch.hold_end(scene)), []);
        assert!(!bar.touch.is_down());

        // They can go on from there.
        assert_eq!(hold(&mut bar, 600.0), []);
        bar.with(|touch, scene| touch.hold_to(13.0, scene));
        let to = 13.0 + 2.0 * HOLD_STEP;
        let acts = bar.with(|touch, scene| touch.hold_to(to, scene));
        assert_eq!(acts, [Act::Slide(5.0)]);
        assert_eq!(bar.touch.selected(), Some(5.0));
        let acts = bar.with(|touch, scene| touch.hold_end(scene));
        assert_eq!(acts, [Act::Page(5), Act::Close]);

        // All windows are in reach.
        for (x, end, page) in [(200.0, 60.0, 0), (1100.0, 1310.0, 8)] {
            let mut bar = Bar::new(true, true);
            hold(&mut bar, x);
            let side = f64::copysign(13.0, end - x);
            bar.with(|touch, scene| touch.hold_to(side, scene));
            bar.with(|touch, scene| touch.hold_to(end - x, scene));
            let acts = bar.with(|touch, scene| touch.hold_end(scene));
            assert_eq!(acts[0], Act::Page(page));
        }

        // The bar stays where it is when it should.
        let mut bar = Bar::new(false, true);
        assert_eq!(hold(&mut bar, 600.0), [Act::Open(None)]);

        // Cancelling a hold after sliding closes previews without switching pages.
        let mut bar = Bar::new(true, true);
        assert_eq!(hold(&mut bar, 600.0), [Act::Open(Some(600.0))]);
        bar.with(|touch, scene| touch.hold_to(13.0, scene));
        assert_eq!(
            bar.with(|touch, scene| touch.hold_to(13.0 + 2.0 * HOLD_STEP, scene)),
            [Act::Slide(5.0)]
        );
        assert_eq!(
            bar.with(|touch, scene| touch.hold_cancel(scene)),
            [Act::Close]
        );
        assert!(!bar.touch.is_down());
        assert_eq!(bar.with(|touch, scene| touch.hold_cancel(scene)), []);

        // Cancelling a hold that has not started sliding still closes previews if open.
        assert_eq!(hold(&mut bar, 600.0), []);
        assert_eq!(
            bar.with(|touch, scene| touch.hold_cancel(scene)),
            [Act::Close]
        );
        bar.open = false;
        assert_eq!(bar.with(|touch, scene| touch.hold_cancel(scene)), []);
    }

    #[test]
    fn without_the_options_a_finger_points_at_windows() {
        let mut bar = Bar::new(false, false);
        bar.down(1000.0, Y);
        assert_eq!(bar.go((1000.0, Y), (900.0, Y), 400.0), []);
        assert_eq!(bar.up(), []);

        let from = bar.middle_of(3);
        bar.down(from, Y);
        bar.look.grown = 1.0;
        // Where it is once it is the active one.
        bar.strip.position = 6.0;
        let to = bar.middle_of(6);
        bar.strip.position = 3.0;
        bar.go((from, Y), (to, Y), 600.0);
        assert_eq!(bar.up(), [Act::Page(6), Act::Shrink]);
    }

    #[test]
    fn a_tap_goes_to_that_window_or_opens_something() {
        let mut bar = Bar::new(true, true);
        let (x, last) = (bar.middle_of(1), bar.middle_of(8));
        assert_eq!(bar.down(x, Y), []);
        assert_eq!(bar.up(), [Act::Window(2)]);
        bar.down(last, Y);
        assert_eq!(bar.up(), [Act::New(8)]);
        // There is nothing beside the bar.
        bar.down(100.0, Y);
        assert_eq!(bar.up(), []);
    }

    #[test]
    fn swiping_up_works_from_anywhere() {
        for x in [100.0, 684.0] {
            let mut bar = Bar::new(true, true);
            bar.down(x, Y);
            let acts = bar.go((x, Y), (x + 5.0, Y - 60.0), 200.0);
            assert_eq!(acts, [Act::Run(Command::Overview)]);
            assert_eq!(bar.up(), []);
            // A quick one is enough if it is short.
            bar.down(x, Y);
            assert_eq!(bar.go((x, Y), (x, Y - 24.0), 40.0), []);
            assert_eq!(bar.up(), [Act::Run(Command::Overview)]);
            // One that goes slowly, or down, does nothing.
            for y in [Y - 24.0, Y + 18.0] {
                bar.down(x, Y);
                bar.go((x, Y), (x, y), 400.0);
                assert_eq!(bar.up(), []);
            }
        }
        let mut bar = Bar::new(true, true);
        bar.down(600.0, Y);
        let (time, now) = (bar.time, bar.now());
        bar.with(|touch, scene| touch.down(1, (700.0, Y), time, now, scene));
        let acts = bar.go((600.0, Y), (600.0, Y - 60.0), 200.0);
        assert_eq!(acts, [Act::Run(Command::Keyboard)]);
    }

    #[test]
    fn holding_opens_previews_to_choose_from() {
        let mut bar = Bar::new(true, true);
        bar.down(684.0, Y);
        assert_eq!(bar.touch.deadline(false, bar.options), Some(HOLD_TIME));
        bar.time = 500.0;
        let now = bar.now();
        let acts = bar.with(|touch, scene| touch.wait(now, scene));
        assert_eq!(acts, [Act::Open(Some(684.0))]);
        (bar.open, bar.look.open, bar.look.height) = (true, 1.0, 250.0);
        // It can let go and tap one.
        assert_eq!(bar.up(), []);
        let x = bar.middle_of(6);
        bar.down(x, 150.0);
        assert_eq!(bar.up(), [Act::Window(7), Act::Close]);
        // Or slide to one.
        bar.down(x, 150.0);
        bar.go((x, 150.0), (x - 13.0 - 44.0, 150.0), 300.0);
        assert_eq!(bar.up(), [Act::Page(2), Act::Close]);

        let search = map::search(&bar.look);
        let (x, y) = (search.x + 10.0, search.y + 10.0);
        assert_eq!(bar.down(x, y), [Act::Close, Act::Search]);
        assert_eq!(bar.down(20.0, 150.0), [Act::Close]);
    }

    #[test]
    fn absent_capabilities_disable_corresponding_gestures() {
        let mut bar = Bar::new(true, true);
        bar.options.strip_physics = false;
        bar.options.live_previews = false;
        bar.options.show_keys = false;

        bar.down(684.0, Y);
        assert_eq!(bar.touch.deadline(false, bar.options), None);
        assert_eq!(
            bar.with(|touch, scene| touch.wait(HOLD_TIME, scene)),
            Vec::new()
        );
        assert_eq!(bar.go((684.0, Y), (684.0 + 120.0, Y), 120.0), Vec::new());
        assert_eq!(bar.up(), Vec::new());

        assert_eq!(
            bar.with(|touch, scene| touch.hold(600.0, scene)),
            Vec::new()
        );

        // Swiping up (one or two fingers) does nothing without strip_physics / show_keys.
        bar.down(600.0, Y);
        assert_eq!(bar.go((600.0, Y), (600.0, Y - 60.0), 200.0), Vec::new());
        assert_eq!(bar.up(), Vec::new());

        bar.down(600.0, Y);
        let (time, now) = (bar.time, bar.now());
        bar.with(|touch, scene| touch.down(1, (700.0, Y), time, now, scene));
        assert_eq!(bar.go((600.0, Y), (600.0, Y - 60.0), 200.0), Vec::new());
        assert_eq!(bar.up(), Vec::new());

        // Direct window taps still work.
        let x = bar.middle_of(1);
        assert_eq!(bar.down(x, Y), Vec::new());
        assert_eq!(bar.up(), [Act::Window(2)]);
    }

    #[test]
    fn windows_follow_a_finger_and_keep_its_speed() {
        let mut drag = Drag::default();
        drag.down(3, (600.0, 300.0), 0.0);
        assert_eq!(drag.motion(3, (595.0, 300.0), 10.0), []);
        assert_eq!(
            drag.motion(3, (580.0, 300.0), 20.0),
            [DragAct::Grab, DragAct::Move(0.0)]
        );
        assert_eq!(drag.motion(3, (560.0, 300.0), 30.0), [DragAct::Move(-20.0)]);
        let [DragAct::Fling(speed)] = drag.up(3, 30.0)[..] else {
            panic!("no fling");
        };
        assert!((-1400.0..-1200.0).contains(&speed), "{speed}");
        // After a rest there is no speed left.
        drag.down(3, (600.0, 300.0), 0.0);
        drag.motion(3, (500.0, 300.0), 20.0);
        assert_eq!(drag.up(3, 500.0), [DragAct::Fling(0.0)]);
        drag.down(3, (600.0, 300.0), 0.0);
        assert_eq!(drag.up(3, 50.0), [DragAct::Tap(600.0, 300.0)]);
    }

    #[test]
    fn compositor_edge_gestures_suppress_bar_swipe_up_only() {
        let mut bar = Bar::new(true, true);
        bar.options.compositor_edge_gestures = true;

        // 1-finger slow/distance swipe up does not trigger Overview.
        bar.down(600.0, Y);
        assert_eq!(bar.go((600.0, Y), (600.0, Y - 60.0), 200.0), []);
        assert_eq!(bar.up(), []);

        // 1-finger fast swipe up does not trigger Overview.
        bar.down(600.0, Y);
        assert_eq!(bar.go((600.0, Y), (600.0, Y - 24.0), 40.0), []);
        assert_eq!(bar.up(), []);

        // 2-finger swipe up does not trigger Keyboard.
        bar.down(600.0, Y);
        let (time, now) = (bar.time, bar.now());
        bar.with(|touch, scene| touch.down(1, (700.0, Y), time, now, scene));
        assert_eq!(bar.go((600.0, Y), (600.0, Y - 60.0), 200.0), []);
        assert_eq!(bar.up(), []);

        // Taps and horizontal flicks stay immediate and unaffected.
        let x = bar.middle_of(1);
        assert_eq!(bar.down(x, Y), []);
        assert_eq!(bar.up(), [Act::Window(2)]);

        bar.down(684.0, Y);
        bar.go((684.0, Y), (720.0, Y), 30.0);
        assert_eq!(bar.up(), [Act::Page(4), Act::Shrink]);
    }

    #[test]
    fn velocity_tracker_handles_short_flicks_slow_drags_and_pauses() {
        // Fast 20ms single-sample flick still goes one window on.
        let mut bar = Bar::new(true, true);
        bar.down(684.0, Y);
        bar.time += 20.0;
        let (time, now) = (bar.time, bar.now());
        bar.with(|touch, scene| touch.motion(0, (708.0, Y), time, now, scene));
        assert_eq!(bar.up(), [Act::Page(4), Act::Shrink]);

        // Tiny 12px flick stays on the current window.
        let mut bar = Bar::new(true, true);
        bar.down(684.0, Y);
        bar.go((684.0, Y), (696.0, Y), 30.0);
        assert_eq!(bar.up(), [Act::Page(3), Act::Shrink]);

        // Slow drag past FLICK_WHOLE (230ms) with < 0.5 page displacement does not nudge.
        let mut bar = Bar::new(true, true);
        bar.down(684.0, Y);
        bar.go((684.0, Y), (713.0, Y), 600.0);
        assert_eq!(bar.up(), [Act::Page(3), Act::Shrink]);

        // Slow start past FLICK_TIME followed by a fast tail nudges one window on.
        let mut bar = Bar::new(true, true);
        bar.down(684.0, Y);
        bar.go((684.0, Y), (694.0, Y), 100.0);
        bar.go((694.0, Y), (694.0, Y), 250.0);
        bar.go((694.0, Y), (712.0, Y), 40.0);
        assert_eq!(bar.up(), [Act::Page(4), Act::Shrink]);

        // Pausing past VELOCITY_WINDOW before lifting clears nudge velocity.
        let mut bar = Bar::new(true, true);
        bar.down(684.0, Y);
        bar.go((684.0, Y), (694.0, Y), 100.0);
        bar.go((694.0, Y), (694.0, Y), 250.0);
        bar.go((694.0, Y), (712.0, Y), 40.0);
        bar.time += 100.0;
        assert_eq!(bar.up(), [Act::Page(3), Act::Shrink]);
    }
}
