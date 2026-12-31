//! What the control panel needs from everything else, and the other way around.

use std::{error::Error, time::Duration};

use wayland_client::QueueHandle;

use super::{is_panel, State};
use crate::{
    brightness,
    notices::Entry,
    panel::{Act, Deed, Line, Page, Panel, Place, Plan, Status},
    show_keys, sound,
    system::{Change, System},
    view::Part,
};

/// What opens the panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Opener {
    Clock,
    Command,
    /// It pulls the panel down at this place.
    Finger(f64),
}

impl State {
    pub(super) fn toggle_panel(
        &mut self,
        view: u32,
        by: Opener,
        now: Duration,
        qh: &QueueHandle<Self>,
    ) {
        match &mut self.panel {
            Some(panel) if !panel.is_closing() => panel.close(),
            _ => self.open_panel(view, by, now, qh),
        }
    }

    pub(super) fn toggle_power_menu(&mut self, view: u32, now: Duration, qh: &QueueHandle<Self>) {
        let is_there = |panel: &Panel| !panel.is_closing() && panel.plan.page() == Page::Power;
        if let Some(panel) = self.panel.as_mut().filter(|panel| is_there(panel)) {
            return panel.close();
        }
        self.open_panel(view, Opener::Command, now, qh);
        if let Some(panel) = &mut self.panel {
            panel.plan.open(Page::Power);
        }
    }

    pub(super) fn open_panel(
        &mut self,
        id: u32,
        by: Opener,
        now: Duration,
        qh: &QueueHandle<Self>,
    ) {
        self.drop_panel();
        self.drop_search();
        for view in &mut self.views {
            view.close_popup();
        }
        let Some(view) = self.views.iter().find(|view| view.id == id) else {
            return;
        };
        let is_dense = view.is_desktop(&self.config);
        let middle = view.screen().0 / 2.0;
        let (place, x) = match by {
            Opener::Finger(x) => (Place::Top, x),
            Opener::Command if !is_dense => (Place::Top, middle),
            Opener::Clock | Opener::Command => (Place::Corner { is_dense }, middle),
        };
        self.brightness = brightness::Service::start(&self.sources)
            .inspect_err(|err| eprintln!("tap-shell: the panel lacks brightness: {err}"))
            .ok();
        self.screens.keep(self.brightness.as_ref());
        let status = Status {
            screens: self.screens.clone(),
            levels: self.levels.clone().unwrap_or_default(),
            sound: self.sound_state.clone().unwrap_or_default(),
            notes: self.has_notes().then(Vec::new),
            can_rotate: true,
            can_session: true,
            ..Status::default()
        };
        let plan = Plan::new(status, place, view.screen());
        let screen = (id, &view.output, view.scale);
        let mut panel = Panel::new(screen, plan, x, now, &self.globals, qh);
        view.mark_self_animated(&panel.cover.surface);
        if !panel.plan.is_corner() {
            view.mark_self_animated(&panel.card.surface);
        }
        if self.levels.is_some() && self.sound_state.is_some() {
            panel.is_ready();
        }
        self.panel = Some(panel);
        self.sound = sound::Service::start()
            .inspect_err(|err| eprintln!("tap-shell: the panel lacks sound: {err}"))
            .ok();
        self.system = System::start(self.sources.clone())
            .inspect_err(|err| eprintln!("tap-shell: the panel lacks its controls: {err}"))
            .ok();
    }

    pub(super) fn drop_panel(&mut self) {
        self.system = None;
        self.brightness = None;
        self.sound = None;
        self.bar_backend.panel_dropped();
        if let Some(panel) = self.panel.take() {
            self.screens = panel.plan.status.screens.clone();
            panel.destroy();
            self.fingers.retain(|_, (_, part)| !is_panel(*part));
            self.mouse_on = self.mouse_on.filter(|(_, part)| !is_panel(*part));
        }
    }

    /// Show what is new on the panel.
    pub(super) fn update_panel(
        &mut self,
        now: Duration,
        qh: &QueueHandle<Self>,
    ) -> Result<(), Box<dyn Error>> {
        if self.panel.as_ref().is_some_and(Panel::is_gone) {
            self.drop_panel();
        }
        self.hide_bubble();
        let line = |entry: &Entry| Line {
            note: entry.note.clone(),
            age: entry.age(now),
        };
        let has_notes = self.has_notes();
        let bluetooth = self.bluetooth.as_mut().and_then(|it| it.state().cloned());
        let profiles = self.profiles.as_mut().and_then(|it| it.state().cloned());
        let notes = has_notes.then(|| self.board.entries.iter().map(line).collect());
        let Some(panel) = &mut self.panel else {
            return Ok(());
        };
        if let Some(system) = &self.system {
            let mut levels = panel.plan.status.levels.clone();
            if system.update(&mut levels) {
                panel.plan.status.levels = levels.clone();
                panel.redraw();
                self.levels = Some(levels);
            }
        }
        let brightness = self.brightness.as_ref();
        for news in brightness.map_or(Vec::new(), brightness::Service::updates) {
            panel.plan.set_screen(news);
            panel.redraw();
        }
        if let Some(sound) = self.sound.as_ref().and_then(sound::Service::update) {
            panel.plan.set_sound(sound);
            panel.redraw();
            self.sound_state = Some(panel.plan.status.sound.clone());
        }
        if self.levels.is_some() && self.sound_state.is_some() {
            panel.is_ready();
        }
        if let Some(view) = self.views.iter().find(|view| view.id == panel.view) {
            panel.scale = view.scale;
            panel.set_status(Status {
                now: self.clock.as_ref().map(|clock| clock.now.clone()),
                levels: panel.plan.status.levels.clone(),
                screens: panel.plan.status.screens.clone(),
                sound: panel.plan.status.sound.clone(),
                bluetooth,
                profiles,
                rotation_locked: view.strip.rotation_locked,
                show_keys: view.strip.show_keys,
                keyboard: view.strip.keyboard,
                notes,
                is_quiet: self.board.is_quiet,
                can_rotate: true,
                can_session: true,
            });
        }
        let acts = panel.plan.wait(now);
        self.perform(acts);
        if let Some(panel) = &mut self.panel {
            panel.draw(now, &mut self.labels, &self.globals, qh)?;
        }
        if self.panel.as_ref().is_some_and(Panel::is_gone) {
            self.drop_panel();
        }
        Ok(())
    }

    /// Do what a finger on the panel wants.
    fn perform(&mut self, acts: Vec<Act>) {
        let Some(panel) = &mut self.panel else {
            return;
        };
        let id = panel.view;
        for act in panel.follow(acts) {
            let Some(panel) = &mut self.panel else { break };
            match act {
                Act::Change(change) => {
                    if let Some(system) = &self.system {
                        system.change(change);
                    }
                }
                Act::Brightness(screen, level) => {
                    if let Some(brightness) = &self.brightness {
                        brightness.change(screen, level);
                    }
                }
                Act::Sound(change) => {
                    if let Some(sound) = &self.sound {
                        sound.change(change);
                    }
                }
                Act::Deed(deed) => {
                    panel.close();
                    let system = |change| {
                        if let Some(system) = &self.system {
                            system.change(change);
                        }
                    };
                    let view = self.views.iter().find(|view| view.id == id);
                    match (deed, view) {
                        (Deed::Sleep, _) => system(Change::Sleep),
                        (Deed::Reboot, _) => system(Change::Reboot),
                        (Deed::PowerOff, _) => system(Change::PowerOff),
                        (Deed::Lock, Some(view)) => view.lock(),
                        (Deed::LogOut, Some(view)) => view.log_out(),
                        (_, None) => {}
                    }
                }
                Act::Rotation => {
                    if let Some(view) = self.view(id) {
                        view.toggle_rotation_lock();
                    }
                }
                Act::ShowKeys => {
                    let path = self.sources.show_keys.as_deref();
                    let view = self.views.iter().find(|view| view.id == id);
                    if let Some((view, now)) = view.and_then(|it| Some((it, it.strip.show_keys?))) {
                        view.set_show_keys(show_keys::flip(now, path));
                    }
                }
                Act::Quiet => self.board.is_quiet ^= true,
                Act::Bluetooth => {
                    if let Some(bluetooth) = &mut self.bluetooth {
                        bluetooth.flip();
                    }
                }
                Act::Profile => {
                    if let Some(profiles) = &mut self.profiles {
                        profiles.advance();
                    }
                }
                Act::Open(id) => {
                    panel.close();
                    if let Some(note) = self.board.get(id).map(|entry| entry.note.clone()) {
                        self.open_note(&note);
                    }
                }
                Act::Dismiss(id) => self.dismiss(id),
                Act::Clear => self.dismiss_all(),
                Act::Redraw | Act::Pull(_) | Act::LetGo(_) => {}
            }
        }
    }

    /// A finger on the panel, or beside it.
    pub(super) fn on_panel(&mut self, part: Part, what: impl FnOnce(&mut Plan) -> Vec<Act>) {
        let Some(panel) = &mut self.panel else { return };
        if part == Part::PanelCover {
            return panel.close();
        }
        let acts = what(&mut panel.plan);
        self.perform(acts);
    }
}
