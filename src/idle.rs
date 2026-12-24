//! Tells programs such as swayidle when nobody has used the tablet for a while
//! (the ext-idle-notify protocol), and lets apps such as video players prevent
//! that (the idle-inhibit protocol).

use smithay::{
    delegate_idle_inhibit, delegate_idle_notify,
    reexports::{
        calloop::LoopHandle,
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

use crate::state::App;

pub struct Idle {
    notifier: IdleNotifierState<App>,
    _inhibit_manager: IdleInhibitManagerState,
    /// Surfaces that keep the tablet awake while they can be seen.
    inhibitors: Vec<WlSurface>,
}

impl Idle {
    pub fn new(display: &DisplayHandle, loop_handle: LoopHandle<'static, App>) -> Self {
        Self {
            notifier: IdleNotifierState::new(display, loop_handle),
            _inhibit_manager: IdleInhibitManagerState::new::<App>(display),
            inhibitors: Vec::new(),
        }
    }
}

impl App {
    /// Someone touched, moved or typed something.
    pub fn notify_activity(&mut self) {
        let seat = self.seat.clone();
        self.idle.notifier.notify_activity(&seat);
    }

    /// Run after every batch of events.
    pub fn update_idle(&mut self) {
        self.idle.inhibitors.retain(IsAlive::alive);
        let mut inhibited = false;
        self.on_each(|app| inhibited |= app.shows_inhibitor());
        self.idle.notifier.set_is_inhibited(inhibited);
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
