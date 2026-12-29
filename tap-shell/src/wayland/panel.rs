//! What the control panel needs from everything else, and the other way around.

use std::{error::Error, path::Path, time::Duration};

use wayland_client::QueueHandle;

use super::{is_panel, Clicked, State};
use crate::{
    airplane, launch,
    notices::Entry,
    panel::{Act, Deed, Line, Page, Panel, Place, Plan, Status},
    radios::{account::certificates, bluetooth, wifi, Radios},
    show_keys,
    system::{Change, System},
    tray::{self, Item},
    view::{Part, View},
};

/// Any page would do that is not encrypted, as the network then shows its own instead. This one
/// is made for that: browsers never ask for an encrypted one there, which cannot be replaced.
const SIGN_IN: &str = "http://detectportal.firefox.com/canonical.html";

/// The active window of each screen, and all that there are.
pub(super) fn windows(views: &[View]) -> Vec<(u32, Vec<u32>)> {
    let of = |view: &View| {
        let ids = view.strip.windows.iter().map(|window| window.id);
        (view.strip.active, ids.collect())
    };
    views.iter().map(of).collect()
}

/// Whether there is a window that was not there `before`, or another one is active.
fn has_new_window(before: &[(u32, Vec<u32>)], views: &[View]) -> bool {
    let known = |id: &u32| before.iter().any(|(_, ids)| ids.contains(id));
    let was_active = |id: &u32| before.iter().any(|(active, _)| active == id);
    let mut now = windows(views).into_iter();
    now.any(|(active, ids)| active != 0 && !was_active(&active) || !ids.iter().all(known))
}

pub(super) fn start(program: &Path, arguments: &[&str]) {
    let arguments = arguments.iter().map(|it| it.to_string());
    let app = tapdraw::App {
        command: [program.to_string_lossy().into_owned()]
            .into_iter()
            .chain(arguments)
            .collect(),
        ..tapdraw::App::default()
    };
    if let Err(err) = launch::start(&app, "") {
        eprintln!("tap-shell: could not start {}: {err}", program.display());
    }
}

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
        self.clicked = None;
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
        let status = Status {
            levels: self.levels.clone().unwrap_or_default(),
            around: self.around.clone(),
            notes: self.has_notes().then(Vec::new),
            pick: self.pick,
            airplane: self.airplane,
            has_settings: launch::is_there(&self.sources.settings),
            has_browser: launch::is_there(&self.sources.browser),
            can_rotate: view.capabilities().rotation_lock,
            can_session: view.capabilities().session_actions,
            ..Status::default()
        };
        let plan = Plan::new(status, place, view.screen());
        let screen = (id, &view.output, view.scale);
        let mut panel = Panel::new(screen, plan, x, now, &self.globals, qh);
        view.mark_self_animated(&panel.cover.surface);
        if !panel.plan.is_corner() {
            view.mark_self_animated(&panel.card.surface);
        }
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
        self.active_gesture = self
            .active_gesture
            .filter(|(_, kind)| *kind != super::tapwm::GestureKind::PanelPull);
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
        if let Some(system) = &self.system {
            let mut levels = panel.plan.status.levels.clone();
            let (is_new, is_known) = system.update(&mut levels);
            if is_new {
                panel.plan.set_levels(levels);
                panel.redraw();
            }
            // The next time, it begins with these.
            if is_known || self.levels.is_some() {
                self.levels = Some(panel.plan.status.levels.clone());
            }
        }
        self.pick = panel.plan.status.pick;
        // The panel would be in front of a window that an app opened after a click on its icon.
        let is_in_front = |clicked: &mut Clicked| has_new_window(&clicked.windows, &self.views);
        if self.clicked.take_if(is_in_front).is_some() {
            panel.close();
        }
        let updates = self.radios.as_ref().map(Radios::updates);
        for update in updates.unwrap_or_default() {
            self.known_radios = true;
            self.around = panel.plan.update(update);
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
            // What is on the panel stays there if its app opens something. It may be in use.
            let old = &panel.plan.status.running;
            let is_shown = |item: &Item| old.iter().any(|it| it.key == item.key);
            let belongs = |item: &&Item| is_shown(item) || !has_window(item);
            let mut running: Vec<Item> = items.filter(belongs).cloned().collect();
            running.sort_by_key(|item| item.title.to_lowercase());
            panel.scale = view.scale;
            let height = view.strip.height + view.strip.below;
            panel.height_with_keys = (!view.strip.keyboard).then_some(height);
            panel.set_status(Status {
                now: self.clock.as_ref().map(|clock| clock.now.clone()),
                levels: panel.plan.status.levels.clone(),
                around: panel.plan.status.around.clone(),
                rotation_locked: view.strip.rotation_locked,
                show_keys: view
                    .strip
                    .show_keys
                    .filter(|_| view.capabilities().show_keys),
                keyboard: view.strip.keyboard,
                running,
                notes,
                is_quiet: self.board.is_quiet,
                pick: self.pick,
                airplane: self.airplane,
                has_settings: panel.plan.status.has_settings,
                has_browser: panel.plan.status.has_browser,
                can_rotate: view.capabilities().rotation_lock,
                can_session: view.capabilities().session_actions,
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
        let view = self.views.iter().find(|view| view.id == id);
        let screen = view.map_or((0.0, 0.0), View::screen);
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
                Act::Mobile(command) => {
                    if let Some(radios) = &self.radios {
                        radios.mobile(command);
                    }
                }
                Act::Airplane(was) => {
                    self.airplane = was;
                    airplane::save(self.sources.airplane.as_deref(), was);
                }
                Act::Settings => {
                    panel.close();
                    start(&self.sources.settings, &[]);
                }
                Act::SignIn => {
                    panel.close();
                    start(&self.sources.browser, &[SIGN_IN]);
                }
                Act::Certificates => {
                    let folder = self.sources.downloads.as_deref();
                    panel.plan.certificates = folder.map(certificates).unwrap_or_default();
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
                Act::Type => self.show_keys(id),
                Act::Rotation => {
                    if let Some(view) = self.view(id) {
                        view.toggle_rotation_lock();
                    }
                }
                Act::ShowKeys => {
                    let path = self.sources.show_keys.as_deref();
                    let view = self
                        .views
                        .iter()
                        .find(|view| view.id == id && view.capabilities().show_keys);
                    if let Some((view, now)) = view.and_then(|it| Some((it, it.strip.show_keys?))) {
                        view.set_show_keys(show_keys::flip(now, path));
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
                Act::Activate(key, place) => {
                    let anchor = panel.anchor(place, screen);
                    self.click(id, key, anchor);
                }
                Act::ActivateOther(key) => {
                    if let Some(tray) = &self.tray {
                        tray.activate_other(&key);
                    }
                }
                Act::Turn(key, turn) => {
                    if let Some(tray) = &self.tray {
                        tray.scroll(&key, turn);
                    }
                }
                Act::Menu(key, place) => {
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
