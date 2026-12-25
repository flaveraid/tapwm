//! What the control panel needs from everything else, and the other way around.

use std::{error::Error, time::Duration};

use wayland_client::QueueHandle;

use super::{is_panel, State};
use crate::{
    notices::Entry,
    panel::{Act, Line, Panel, Plan, Status},
    radios::{bluetooth, wifi, Radios, Update},
    system::System,
    tray::{self, Item},
    view::{Part, View},
};

impl State {
    pub(super) fn toggle_panel(&mut self, view: u32, now: Duration, qh: &QueueHandle<Self>) {
        match &mut self.panel {
            Some(panel) if !panel.is_closing() => panel.close(),
            _ => self.open_panel(view, None, now, qh),
        }
    }

    /// `x` is where a finger pulls it down.
    pub(super) fn open_panel(
        &mut self,
        id: u32,
        x: Option<f64>,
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
        let is_corner = x.is_none() && view.is_desktop(&self.config);
        let status = Status {
            levels: self.levels.unwrap_or_default(),
            around: self.around.clone(),
            notes: self.has_notes().then(Vec::new),
            ..Status::default()
        };
        let plan = Plan::new(status, is_corner, view.screen());
        let screen = (id, &view.output, view.scale);
        let x = x.unwrap_or(view.screen().0 / 2.0);
        let mut panel = Panel::new(screen, plan, x, now, &self.globals, qh);
        if self.levels.is_some() {
            panel.is_ready();
        }
        self.panel = Some(panel);
        self.radios = Radios::start(self.sources.system_bus.as_deref())
            .inspect_err(|err| eprintln!("tap-shell: the panel lacks Wi-Fi and Bluetooth: {err}"))
            .ok();
        self.system = System::start(self.sources.clone())
            .inspect_err(|err| eprintln!("tap-shell: the panel lacks its controls: {err}"))
            .ok();
    }

    pub(super) fn drop_panel(&mut self) {
        self.system = None;
        self.radios = None;
        self.around.bluetooth.question = None;
        if let Some(panel) = self.panel.take() {
            panel.destroy();
            self.typing.focus = self.typing.focus.filter(|(_, part)| !is_panel(*part));
            if panel.types() {
                self.hide_keys();
                self.stop_listening_if_idle();
            }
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
        let notes = has_notes.then(|| self.board.entries.iter().map(line).collect());
        let Some(panel) = &mut self.panel else {
            return Ok(());
        };
        if let Some(levels) = self.system.as_ref().and_then(System::levels) {
            self.levels = Some(levels);
            panel.plan.set_levels(levels);
            panel.redraw();
        }
        let updates = self.radios.as_ref().map(Radios::updates);
        for update in updates.unwrap_or_default() {
            // What was just touched on the other part stays as it is.
            let mut around = panel.plan.status.around.clone();
            match update {
                Update::Wifi(wifi) => around.wifi = wifi,
                Update::Bluetooth(bluetooth) => around.bluetooth = bluetooth,
            }
            self.known_radios = true;
            self.around = around.clone();
            panel.plan.set_around(around);
            panel.redraw();
        }
        if self.levels.is_some() && self.known_radios {
            panel.is_ready();
        }
        if let Some(view) = self.views.iter().find(|view| view.id == panel.view) {
            let windows = || self.views.iter().flat_map(|view| &view.strip.windows);
            let has_window = |item: &Item| {
                windows().any(|window| item.owner.has_window(&window.app_id, window.process))
            };
            let items = self.items.iter();
            let items = items.filter(|item| item.status != tray::Status::Passive);
            let mut running: Vec<Item> = items.filter(|item| !has_window(item)).cloned().collect();
            running.sort_by_key(|item| item.title.to_lowercase());
            panel.scale = view.scale;
            panel.set_status(Status {
                now: self.clock.as_ref().map(|clock| clock.now.clone()),
                levels: panel.plan.status.levels,
                around: panel.plan.status.around.clone(),
                rotation_locked: view.strip.rotation_locked,
                keyboard: view.strip.keyboard,
                running,
                notes,
                is_quiet: self.board.is_quiet,
            });
        }
        let acts = panel.plan.wait(now);
        self.perform(acts, now, qh)?;
        self.follow_page(qh);
        if let Some(panel) = &mut self.panel {
            panel.draw(now, &mut self.labels, &self.globals, qh)?;
        }
        if self.panel.as_ref().is_some_and(Panel::is_gone) {
            self.drop_panel();
        }
        Ok(())
    }

    /// Look for networks or devices while their page is open, and take keys while there is
    /// something to type in.
    fn follow_page(&mut self, qh: &QueueHandle<Self>) {
        let Some(panel) = self.panel.as_mut().filter(|panel| !panel.is_closing()) else {
            return;
        };
        let looks = panel.plan.looks();
        let before = std::mem::replace(&mut panel.looks, looks);
        if let Some(radios) = &self.radios {
            if looks.0 != before.0 {
                radios.wifi(wifi::Command::Look(looks.0));
            }
            if looks.1 != before.1 {
                radios.bluetooth(bluetooth::Command::Look(looks.1));
            }
        }
        let types = panel.plan.types();
        if types == panel.types() {
            return;
        }
        panel.set_types(types);
        let view = panel.view;
        if types {
            self.listen(qh);
            self.show_keys(view);
        } else {
            self.hide_keys();
            self.stop_listening_if_idle();
        }
    }

    /// Do what a finger on the panel wants.
    pub(super) fn perform(
        &mut self,
        acts: Vec<Act>,
        now: Duration,
        qh: &QueueHandle<Self>,
    ) -> Result<(), Box<dyn Error>> {
        let Some(panel) = &mut self.panel else {
            return Ok(());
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
                Act::Wifi(command) => {
                    if let Some(radios) = &self.radios {
                        radios.wifi(command);
                    }
                }
                Act::Bluetooth(command) => {
                    if let Some(radios) = &self.radios {
                        radios.bluetooth(command);
                    }
                }
                Act::Type => self.show_keys(id),
                Act::Rotation => {
                    if let Some(view) = self.view(id) {
                        view.toggle_rotation_lock();
                    }
                }
                Act::Quiet => self.board.is_quiet ^= true,
                Act::Open(id) => {
                    panel.close();
                    if let Some(note) = self.board.get(id).map(|entry| entry.note.clone()) {
                        self.open_note(&note);
                    }
                }
                Act::Dismiss(id) => self.dismiss(id),
                Act::Clear => self.dismiss_all(),
                Act::Activate(key) => {
                    panel.close();
                    if let Some(tray) = &self.tray {
                        tray.activate(&key);
                    }
                }
                Act::Menu(key, place) => {
                    let view = self.views.iter().find(|view| view.id == id);
                    let screen = view.map_or((0.0, 0.0), View::screen);
                    let anchor = panel.anchor(place, screen);
                    self.menu_wanted(id, (None, anchor), Some(key), now, qh)?;
                }
                Act::Redraw | Act::Pull(_) | Act::LetGo(_) => {}
            }
        }
        Ok(())
    }

    /// A finger on the panel, or beside it.
    pub(super) fn on_panel(
        &mut self,
        part: Part,
        now: Duration,
        qh: &QueueHandle<Self>,
        what: impl FnOnce(&mut Plan) -> Vec<Act>,
    ) {
        let Some(panel) = &mut self.panel else { return };
        if part == Part::PanelCover {
            return panel.close();
        }
        let acts = what(&mut panel.plan);
        if let Err(err) = self.perform(acts, now, qh) {
            eprintln!("tap-shell: could not open a menu: {err}");
        }
    }
}
