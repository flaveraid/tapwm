//! Tells programs such as swayidle when nobody has used the tablet for a while
//! (the ext-idle-notify protocol), and lets apps such as video players prevent
//! that (the idle-inhibit protocol). It also does what the settings say for that time.

use std::time::{Duration, Instant};

use smithay::{
    delegate_idle_inhibit, delegate_idle_notify,
    reexports::{
        calloop::{
            timer::{TimeoutAction, Timer},
            LoopHandle, RegistrationToken,
        },
        wayland_server::{protocol::wl_surface::WlSurface, DisplayHandle},
    },
    utils::IsAlive,
    wayland::{
        compositor::get_parent,
        idle_inhibit::{IdleInhibitHandler, IdleInhibitManagerState},
        idle_notify::{IdleNotifierHandler, IdleNotifierState},
        seat::WaylandFocus,
    },
};

use tracing::warn;

use crate::{config::WhenUnused, state::App};

pub struct Idle {
    notifier: IdleNotifierState<App>,
    _inhibit_manager: IdleInhibitManagerState,
    /// Surfaces that keep the tablet awake while they can be seen.
    inhibitors: Vec<WlSurface>,
    inhibited: bool,
    /// When someone used the tablet last.
    used: Instant,
    /// What the settings want after this long without use, or sooner, is done.
    done: Duration,
    /// It can be too early, as using the tablet does not change it.
    timer: Option<RegistrationToken>,
}

/// What the tablet does by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Lock,
    ScreenOff,
    Sleep,
}

impl WhenUnused {
    fn steps(self) -> impl Iterator<Item = (Duration, Step)> {
        let steps = [
            (self.lock, Step::Lock),
            (self.screen_off, Step::ScreenOff),
            (self.sleep, Step::Sleep),
        ];
        steps
            .into_iter()
            .filter_map(|(after, step)| Some((after?, step)))
    }
}

impl Idle {
    pub fn new(display: &DisplayHandle, loop_handle: LoopHandle<'static, App>) -> Self {
        Self {
            notifier: IdleNotifierState::new(display, loop_handle),
            _inhibit_manager: IdleInhibitManagerState::new::<App>(display),
            inhibitors: Vec::new(),
            inhibited: false,
            used: Instant::now(),
            done: Duration::ZERO,
            timer: None,
        }
    }

    fn start_over(&mut self) {
        self.used = Instant::now();
        self.done = Duration::ZERO;
    }
}

impl App {
    /// Someone touched, moved or typed something.
    pub fn notify_activity(&mut self) {
        if !self.lock.is_locked() {
            let seat = self.seat.clone();
            self.idle.notifier.notify_activity(&seat);
        }
        self.idle.start_over();
    }

    /// Run after every batch of events.
    pub fn update_idle(&mut self) {
        self.idle.inhibitors.retain(IsAlive::alive);
        let mut inhibited = false;
        self.on_each(|app| inhibited |= app.shows_inhibitor());
        self.idle.notifier.set_is_inhibited(inhibited);
        if std::mem::replace(&mut self.idle.inhibited, inhibited) && !inhibited {
            self.idle.start_over();
        }
        self.wait_for_next_step();
    }

    /// The settings changed.
    pub fn plan_steps_anew(&mut self) {
        if let Some(timer) = self.idle.timer.take() {
            self.loop_handle.remove(timer);
        }
    }

    fn wait_for_next_step(&mut self) {
        if self.idle.timer.is_some() {
            return;
        }
        let steps = self.config.when_unused.steps().map(|(after, _)| after);
        let Some(next) = steps.filter(|after| *after > self.idle.done).min() else {
            return;
        };
        let timer = Timer::from_deadline(self.idle.used + next);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.idle.timer = None;
            app.take_steps();
            TimeoutAction::Drop
        });
        self.idle.timer = timer
            .inspect_err(|err| warn!(%err, "cannot notice that the tablet is not in use"))
            .ok();
    }

    /// Do everything that it is time for. `update_idle` runs after this, and waits for the rest.
    fn take_steps(&mut self) {
        if self.idle.inhibited {
            self.idle.start_over();
            return;
        }
        let unused = self.idle.used.elapsed();
        let done = std::mem::replace(&mut self.idle.done, unused);
        for (after, step) in self.config.when_unused.steps() {
            if after <= done || after > unused {
                continue;
            }
            match step {
                Step::Lock => self.start_lock_program(),
                Step::ScreenOff => self.switch_screen(false),
                Step::Sleep => self.ask_logind("Suspend"),
            }
        }
    }

    /// Whether this screen shows something that keeps the tablet awake.
    fn shows_inhibitor(&self) -> bool {
        !self.lock.is_locked()
            && self.idle.inhibitors.iter().any(|surface| {
                let mut root = surface.clone();
                while let Some(parent) = get_parent(&root) {
                    root = parent;
                }
                let on_strip = self.strip.visible().map(|placed| placed.item);
                let floating = self.visible_floats().map(|float| float.window);
                let mut pips = self.visible_pips();
                on_strip
                    .chain(floating)
                    .any(|window| window.wl_surface().as_deref() == Some(&root))
                    || pips.any(|pip| *pip.surface == root)
            })
    }
}

impl IdleNotifierHandler for App {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        &mut self.idle.notifier
    }
}

impl IdleInhibitHandler for App {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle.inhibitors.push(surface);
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        let index = self.idle.inhibitors.iter().position(|s| *s == surface);
        if let Some(index) = index {
            self.idle.inhibitors.swap_remove(index);
        }
    }
}

delegate_idle_notify!(App);
delegate_idle_inhibit!(App);
