//! What Home and the lists of apps need from everything else, and the keyboard for them.

use std::{error::Error, rc::Rc, time::Duration};

use tapdraw::App;
use wayland_client::{
    protocol::wl_keyboard::{self, WlKeyboard},
    Connection, Dispatch, QueueHandle, WEnum,
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ContentHint, ContentPurpose, ZwpTextInputV3},
};

use super::State;
use crate::{
    backend::PairPin,
    clock,
    finder::{Act, Finder, Key, Open},
    home::{ButtonAction, Home, Pin},
    launch,
    map::Window,
    page::{self, Page},
    panel::Panel,
    view::{Part, View},
};

pub(super) fn is_page(part: Part) -> bool {
    matches!(part, Part::New | Part::Finder)
}

/// How long two apps have to show their windows.
const PAIR_WAIT: Duration = Duration::from_secs(20);

/// Two apps that were started, to share a page.
pub(super) struct Pairing {
    view: u32,
    apps: [App; 2],
    /// The windows that were there before.
    known: Vec<u32>,
    until: Duration,
}

/// What tells the program that something was typed.
#[derive(Default)]
pub(super) struct Typing {
    keyboard: Option<WlKeyboard>,
    text: Option<ZwpTextInputV3>,
    /// The list or panel that has the keyboard.
    pub(super) focus: Option<(u32, Part)>,
    /// What an input method has for it.
    draft: String,
    ready: String,
    /// The on-screen keyboard is there because of a list.
    showed_keys: bool,
}

impl State {
    pub(super) fn page(&mut self, view: u32, part: Part) -> Option<&mut Page> {
        let mut pages = self.pages.iter_mut();
        pages.find(|page| page.view == view && page.part() == part)
    }

    /// Open the search over the windows, or close it.
    pub(super) fn toggle_search(&mut self, view: u32, types: bool, qh: &QueueHandle<Self>) {
        if self.pages.iter().any(|page| page.finder.is_over) {
            return self.drop_search();
        }
        for view in &mut self.views {
            view.close_popup();
        }
        self.drop_panel();
        let shows = |page: &Page| page.view == view && page.part() == Part::New;
        let view = self.views.iter().find(|known| known.id == view);
        let on_new = view.is_some_and(View::is_on_new);
        if let Some(view) = view.map(|view| view.id) {
            // On the empty screen there is a list already.
            if !(on_new && self.pages.iter().any(shows)) {
                self.add_page(view, true, qh);
            }
            if types {
                self.show_keys(view);
            }
        }
    }

    pub(super) fn show_keys(&mut self, view: u32) {
        if let Some(view) = self.views.iter().find(|known| known.id == view) {
            if view.capabilities().show_keys && !view.strip.keyboard {
                view.show_keys(true);
                self.typing.showed_keys = true;
            }
        }
    }

    pub(super) fn hide_keys(&mut self) {
        if std::mem::take(&mut self.typing.showed_keys) {
            if let Some(view) = self.views.first() {
                view.show_keys(false);
            }
        }
    }

    /// The installed apps, as they are now.
    fn installed(&mut self) -> Rc<Vec<App>> {
        let library = &self.sources.apps;
        let changed = library.apps_changed();
        if self.apps.as_ref().is_none_or(|(then, _)| *then != changed) {
            self.apps = Some((changed, Rc::new(library.apps())));
            // An update can come with another icon.
            self.labels.forget_listed();
        }
        let apps = self.apps.as_ref().map(|(_, apps)| apps.clone());
        apps.unwrap_or_default()
    }

    fn add_page(&mut self, view: u32, is_over: bool, qh: &QueueHandle<Self>) {
        let apps = self.installed();
        let finder = Finder::new(apps.clone(), self.recent.ids.clone(), is_over);
        let home = (!is_over)
            .then(|| Home::new(apps, self.pins.all.clone(), self.home_store.layout.clone()));
        if let Some(view) = self.views.iter().find(|known| known.id == view) {
            let screen = (view.id, &view.output, view.scale);
            let page = Page::new(screen, (finder, home), &self.globals, qh);
            if !is_over {
                view.mark_empty_page(&page.card.surface);
            }
            self.pages.push(page);
        }
        self.listen(qh);
    }

    pub(super) fn drop_search(&mut self) {
        self.drop_pages(|page| page.finder.is_over);
        self.hide_keys();
    }

    pub(super) fn drop_pages(&mut self, is_over: impl Fn(&Page) -> bool) {
        let (gone, stay) = std::mem::take(&mut self.pages)
            .into_iter()
            .partition::<Vec<_>, _>(is_over);
        self.pages = stay;
        for page in &gone {
            let is_it = |on: &(u32, Part)| *on == (page.view, page.part());
            self.fingers.retain(|_, on| !is_it(on));
            self.mouse_on = self.mouse_on.filter(|on| !is_it(on));
            self.typing.focus = self.typing.focus.filter(|on| !is_it(on));
            page.destroy();
        }
        if !gone.is_empty() {
            self.is_untidy = true;
            self.labels.keep(self.views.iter().map(|view| &view.strip));
            // Those stay for the next time, but only in the size of now.
            let last = &gone[gone.len() - 1];
            self.labels
                .keep_listed(&last.finder.apps, &last.icon_sizes(), last.scale);
        }
        self.stop_listening_if_idle();
    }

    // ---- Keys ----

    /// Whether there is a field to type in.
    fn has_field(&self) -> bool {
        !self.pages.is_empty() || self.panel.as_ref().is_some_and(Panel::types)
    }

    pub(super) fn stop_listening_if_idle(&mut self) {
        if !self.has_field() {
            self.stop_listening();
        }
    }

    /// Only while there is a field, because understanding keys takes memory.
    pub(super) fn listen(&mut self, qh: &QueueHandle<Self>) {
        if !self.has_field() {
            return;
        }
        if self.has_keys && self.typing.keyboard.is_none() {
            self.typing.keyboard = Some(self.seat.get_keyboard(qh, ()));
        }
        if let (None, Some(manager)) = (&self.typing.text, &self.text_manager) {
            self.typing.text = Some(manager.get_text_input(&self.seat, qh, ()));
        }
    }

    pub(super) fn stop_listening(&mut self) {
        if let Some(keyboard) = self.typing.keyboard.take() {
            keyboard.release();
        }
        if let Some(text) = self.typing.text.take() {
            text.destroy();
        }
        self.typing.focus = None;
        self.keys = Default::default();
    }

    fn typed(&mut self, key: Key, qh: &QueueHandle<Self>) {
        if let Some((_, Part::Panel)) = self.typing.focus {
            let now = self.now();
            self.on_panel(Part::Panel, now, qh, |plan| plan.key(key));
        } else if let Some((view, part)) = self.typing.focus {
            self.on_page(view, part, qh, |page| page.key(key));
        }
    }

    pub(super) fn repeat_keys(&mut self, now: Duration, qh: &QueueHandle<Self>) {
        if let Some(key) = self.keys.again(now) {
            self.typed(key, qh);
        }
    }

    // ---- The lists ----

    /// Have the list on each empty screen that shows, and everything in the lists up to date.
    pub(super) fn update_pages(
        &mut self,
        now: Duration,
        qh: &QueueHandle<Self>,
    ) -> Result<(), Box<dyn Error>> {
        let config = &self.config;
        // Home is there before the strip goes to it, so that it does not come late.
        let near: Vec<u32> = self
            .views
            .iter()
            .filter(|view| config.search && view.empty_page().is_some())
            .map(|view| view.id)
            .collect();
        self.drop_pages(|page| !page.finder.is_over && !near.contains(&page.view));
        for view in near {
            if self.page(view, Part::New).is_none() {
                self.add_page(view, false, qh);
            }
        }
        let windows = self.views.iter().flat_map(|view| &view.strip.windows);
        let windows = windows.map(|window| Open {
            id: window.id,
            app_id: window.app_id.clone(),
            title: window.title.clone(),
        });
        let windows: Vec<Open> = if self.pages.is_empty() {
            Vec::new()
        } else {
            windows.collect()
        };
        let open = |app: &App| windows.iter().any(|window| app.is_called(&window.app_id));
        for page in &mut self.pages {
            let Some(view) = self.views.iter().find(|view| view.id == page.view) else {
                continue;
            };
            let part = page.part();
            let finder = &mut page.finder;
            let is_dense = view.is_desktop(&self.config);
            let time = self.clock.as_ref().filter(|_| !finder.is_over);
            let time = time.map(|clock| clock.now.clone());
            let mut is_new = finder.set_windows(windows.clone());
            is_new |= finder.set_room((view.screen().0, view.strip.height));
            let is_typed_in = self.typing.focus == Some((page.view, part));
            is_new |= finder.set_focus(is_typed_in, view.strip.keyboard);
            is_new |= finder.is_dense != is_dense || finder.now != time;
            (finder.is_dense, finder.now) = (is_dense, time);
            if let Some(home) = &mut page.home {
                let recents = recents(&home.apps, &self.recent, open);
                is_new |= home.set_recents(recents);
                is_new |= home.set_pins(&self.pins.all) | home.wait(now);
                is_new |= home.set_layout(&self.home_store.layout);
                is_new |= home.set_weather(self.weather.state.clone());
                is_new |= home.set_room((view.screen().0, view.strip.height - page::BELOW));
                is_new |= home.now != page.finder.now;
                home.now.clone_from(&page.finder.now);
            }
            page.card.needs_draw |= is_new || page.scale != view.scale;
            page.scale = view.scale;
            let is_in_sight = part == Part::Finder || view.empty_page() == Some(true);
            let is_touched = page.is_touched();
            if page.is_in_sight && !is_in_sight && !is_touched {
                page.left(self.recent.ids.clone());
            }
            // Until the finger is gone, it still moves the strip.
            page.is_in_sight = is_in_sight || (page.is_in_sight && is_touched);
            page.place(view.screen().0, view.strip.below);
            page.draw(now, &mut self.labels, &self.globals, qh)?;
        }
        Ok(())
    }

    /// Something was done with a list.
    pub(super) fn on_page(
        &mut self,
        view: u32,
        part: Part,
        qh: &QueueHandle<Self>,
        what: impl FnOnce(&mut Page) -> Vec<Act>,
    ) {
        // What it takes to paint stays as long as fingers move.
        self.busy = self.now();
        let Some(page) = self.page(view, part) else {
            return;
        };
        let acts = what(page);
        page.card.needs_draw |= !acts.is_empty();
        let now = self.now();
        for act in acts {
            match act {
                Act::Redraw => {}
                Act::Start(app) => {
                    let page = self.page(view, part);
                    let app = page.and_then(|page| page.finder.apps.get(app).cloned());
                    let Some(app) = app else { continue };
                    self.pairing = None;
                    self.start_app(&app);
                    self.leave_page(view, part);
                }
                Act::Pair(apps) => {
                    let page = self.page(view, part);
                    let all = page.map(|page| page.finder.apps.clone());
                    let app = |index: usize| all.as_ref()?.get(index).cloned();
                    if let [Some(first), Some(second)] = apps.map(app) {
                        self.start_pair(view, [first, second]);
                    }
                    self.leave_page(view, part);
                }
                Act::Pins(pins) => self.set_pins(pins),
                Act::Layout(layout) => {
                    self.home_store.set(layout);
                    let latest = self.home_store.layout.clone();
                    for page in &mut self.pages {
                        if let Some(home) = &mut page.home {
                            if home.set_layout(&latest) {
                                page.card.needs_draw = true;
                            }
                        }
                    }
                }
                Act::RefreshWeather => self.weather.refresh_now(),
                Act::Button(action) => match action {
                    ButtonAction::Settings => super::panel::start(&self.sources.settings, &[]),
                    ButtonAction::ControlPanel => {
                        self.toggle_panel(view, super::panel::Opener::Command, now, qh);
                    }
                    ButtonAction::PowerMenu => self.toggle_power_menu(view, now, qh),
                    ButtonAction::Lock => {
                        if let Some(v) = self.view(view) {
                            v.lock();
                        }
                    }
                    ButtonAction::Keyboard => {
                        let shown = self
                            .views
                            .iter()
                            .find(|v| v.id == view)
                            .is_some_and(|v| v.strip.keyboard);
                        if let Some(v) = self.views.iter().find(|v| v.id == view) {
                            v.show_keys(!shown);
                        }
                    }
                    ButtonAction::RotationLock => {
                        if let Some(v) = self.view(view) {
                            v.toggle_rotation_lock();
                        }
                    }
                    ButtonAction::Browser => super::panel::start(&self.sources.browser, &[]),
                    ButtonAction::Edit => {}
                    ButtonAction::Command { command, .. } => {
                        let app = App {
                            command: vec!["/bin/sh".into(), "-c".into(), command],
                            ..App::default()
                        };
                        if let Err(err) = launch::start(&app, "") {
                            eprintln!("tap-shell: could not run Home button command: {err}");
                        }
                    }
                },
                Act::Search => {
                    if let Some(page) = self.page(view, part) {
                        page.search();
                    }
                    self.show_keys(view);
                }
                Act::Window(window) => {
                    if let Some(view) = self.view(view) {
                        view.go_to_window(window);
                    }
                    self.leave_page(view, part);
                }
                Act::Close => self.leave_page(view, part),
                Act::Type => self.show_keys(view),
                Act::StopTyping => self.hide_keys(),
                Act::Grab | Act::Drag(_) | Act::Fling(_) => {
                    if let Some(view) = self.view(view) {
                        view.drag_strip(&act);
                    }
                }
            }
        }
        self.listen(qh);
    }

    fn start_app(&mut self, app: &App) {
        if let Err(err) = launch::start(app, &self.config.terminal) {
            eprintln!("tap-shell: could not start {}: {err}", app.name);
        }
        self.recent.add(&app.id, clock::seconds());
    }

    /// Have two apps next to each other. Those that have a window already move there.
    fn start_pair(&mut self, view: u32, apps: [App; 2]) {
        let Some(on) = self.views.iter().find(|known| known.id == view) else {
            return;
        };
        let windows = &on.strip.windows;
        let missing = apps.iter().filter(|app| {
            let mut windows = windows.iter();
            !windows.any(|window| app.is_called(&window.app_id))
        });
        let missing: Vec<App> = missing.cloned().collect();
        self.pairing = Some(Pairing {
            view,
            known: windows.iter().map(|window| window.id).collect(),
            until: self.now() + PAIR_WAIT,
            apps,
        });
        for app in missing {
            self.start_app(&app);
        }
        self.pair_windows();
    }

    /// Put both next to each other once they are there.
    fn pair_windows(&mut self) {
        let now = self.now();
        let Some(pairing) = self.pairing.take_if(|pairing| now < pairing.until) else {
            self.pairing = None;
            return;
        };
        let Some(view) = self.views.iter().find(|view| view.id == pairing.view) else {
            return;
        };
        let windows = &view.strip.windows;
        let own = |app: &App| {
            let mut own = windows.iter().filter(|w| app.is_called(&w.app_id));
            // The newest has the highest number, and the active one is what people mean.
            let active = own.clone().find(|w| w.id == view.strip.active);
            active.or_else(|| own.by_ref().max_by_key(|w| w.id))
        };
        // Some apps give their windows a name that nobody else knows.
        let all = self.apps.as_ref().map(|(_, apps)| apps.clone());
        let stranger = || {
            let is_known = |id: &str| {
                all.iter()
                    .flat_map(|all| all.iter())
                    .any(|a| a.is_called(id))
            };
            let mut new = windows.iter().filter(|w| !pairing.known.contains(&w.id));
            new.find(|w| !is_known(&w.app_id))
        };
        let both = match [own(&pairing.apps[0]), own(&pairing.apps[1])] {
            [Some(first), None] => stranger().map(|second| (first.id, second.id)),
            [None, Some(second)] => stranger().map(|first| (first.id, second.id)),
            [first, second] => first.zip(second).map(|(a, b)| (a.id, b.id)),
        };
        match both {
            Some((first, second)) => view.pair(first, second),
            None => self.pairing = Some(pairing),
        }
    }

    /// Pin a window and the one that shares its page.
    pub(super) fn pin_pair(&mut self, view: u32, window: u32) {
        let view = self
            .views
            .iter()
            .find(|known| known.id == view && known.capabilities().pair_pins);
        let both = view.and_then(|view| view.beside(window));
        if let Some(both) = both.map(|both| both.map(|window| window.id)) {
            self.set_pinned(both, true);
        }
    }

    /// Pin two windows as a pair, or unpin them.
    pub(super) fn set_pinned(&mut self, both: [u32; 2], pinned: bool) {
        let apps = self.installed();
        let windows = || self.views.iter().flat_map(|view| &view.strip.windows);
        let app_id = |id| windows().find(|window| window.id == id).map(|w| &*w.app_id);
        let [Some(first), Some(second)] = both.map(app_id) else {
            return;
        };
        let Some(pin) = pair_of(&apps, [first, second]) else {
            return eprintln!("tap-shell: these windows are not from apps that can be pinned");
        };
        let mut pins = self.pins.all.to_vec();
        pins.retain(|known| *known != pin);
        if !pinned {
            self.set_pins(pins);
        } else if pins.len() == self.pins.all.len() {
            pins.push(pin);
            self.set_pins(pins);
        }
    }

    fn set_pins(&mut self, pins: Vec<Pin>) {
        self.pins.set(pins);
        self.tell_pair_pins();
    }

    /// Tell the overviews that are open which pairs are pinned.
    pub(super) fn tell_pair_pins(&mut self) {
        let pairs = self
            .views
            .iter()
            .filter(|view| view.in_overview && view.capabilities().pair_pins);
        if pairs.flat_map(View::pairs).next().is_none() {
            // Looking for apps takes a while.
            return;
        }
        let apps = self.installed();
        for view in self
            .views
            .iter()
            .filter(|view| view.in_overview && view.capabilities().pair_pins)
        {
            for both in view.pairs() {
                let pin = match pair_of(&apps, both.map(|window| &*window.app_id)) {
                    Some(pin) if self.pins.all.contains(&pin) => PairPin::Pinned,
                    Some(_) => PairPin::Unpinned,
                    None => PairPin::Unavailable,
                };
                view.tell_pair_pin(both.map(|window| window.id), pin);
            }
        }
    }

    /// The windows of a screen are new. `before` has those that it had.
    pub(super) fn windows_changed(&mut self, before: &[Window]) {
        let all = || self.views.iter().flat_map(|view| &view.strip.windows);
        let is_open = |app_id: &str| all().any(|window| window.app_id == app_id);
        let mut closed: Vec<String> = Vec::new();
        for window in before {
            let app_id = &window.app_id;
            if !app_id.is_empty() && !is_open(app_id) && !closed.contains(app_id) {
                closed.push(app_id.clone());
            }
        }
        for app_id in closed {
            // Known by the name of its file, if someone has looked at the apps before.
            let apps = self.apps.as_ref().map(|(_, apps)| apps);
            let app = apps.and_then(|apps| apps.iter().find(|app| app.is_called(&app_id)));
            let id = app.map_or(app_id, |app| app.id.clone());
            self.recent.add(&id, clock::seconds());
        }
        if self.pairing.is_some() {
            self.pair_windows();
        }
    }

    /// Something was chosen.
    fn leave_page(&mut self, view: u32, part: Part) {
        if part == Part::Finder {
            self.drop_search();
        } else {
            self.hide_keys();
            let recent = self.recent.ids.clone();
            if let Some(page) = self.page(view, part) {
                page.start_over(recent);
                page.card.needs_draw = true;
            }
        }
    }
}

/// What to pin for windows with these app IDs, if both apps are installed.
fn pair_of(apps: &[App], app_ids: [&str; 2]) -> Option<Pin> {
    let app = |app_id: &str| apps.iter().find(|app| app.is_called(app_id));
    let [first, second] = app_ids.map(app);
    Some(Pin::Pair([first?.id.clone(), second?.id.clone()]))
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let now = state.now();
        match event {
            wl_keyboard::Event::Keymap {
                format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
                fd,
                size,
            } => state.keys.set_keymap(fd, size),
            wl_keyboard::Event::Enter { surface, .. } => {
                let can_type = |part: Part| is_page(part) || part == Part::Panel;
                state.typing.focus = state.find(&surface).filter(|(_, part)| can_type(*part));
            }
            wl_keyboard::Event::Leave { .. } => {
                state.typing.focus = None;
                state.keys.release_all();
            }
            wl_keyboard::Event::Key {
                key,
                state: is_down,
                ..
            } => {
                if is_down != WEnum::Value(wl_keyboard::KeyState::Pressed) {
                    state.keys.release(key);
                } else if let Some(key) = state.keys.press(key, now) {
                    state.typed(key, qh);
                }
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => state
                .keys
                .set_modifiers(mods_depressed, mods_latched, mods_locked, group),
            wl_keyboard::Event::RepeatInfo { rate, delay } => state.keys.set_repeat(rate, delay),
            _ => {}
        }
    }
}

/// For input methods, which write some languages with several keys for one letter.
impl Dispatch<ZwpTextInputV3, ()> for State {
    fn event(
        state: &mut Self,
        text: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwp_text_input_v3::Event::Enter { surface } => {
                let on = state.find(&surface);
                if let Some((_, Part::Panel)) = on {
                    text.enable();
                    // Nobody should remember or suggest passwords.
                    let hint = ContentHint::SensitiveData | ContentHint::HiddenText;
                    text.set_content_type(hint, ContentPurpose::Password);
                    return text.commit();
                }
                let Some(page) = on.and_then(|(view, part)| state.page(view, part)) else {
                    return;
                };
                let field = page.finder.places().field;
                text.enable();
                let (x, y) = (field.x as i32 + 52, field.y as i32);
                text.set_cursor_rectangle(x, y, 2, field.h as i32);
                text.commit();
            }
            zwp_text_input_v3::Event::Leave { .. } => {
                text.disable();
                text.commit();
                state.typing.draft.clear();
                state.show_draft();
            }
            zwp_text_input_v3::Event::PreeditString { text, .. } => {
                state.typing.draft = text.unwrap_or_default();
            }
            zwp_text_input_v3::Event::CommitString { text } => {
                state.typing.ready = text.unwrap_or_default();
            }
            zwp_text_input_v3::Event::Done { .. } => {
                let ready = std::mem::take(&mut state.typing.ready);
                if !ready.is_empty() {
                    state.typed(Key::Text(ready), qh);
                }
                state.show_draft();
                state.typing.draft.clear();
            }
            _ => {}
        }
    }
}

impl State {
    fn show_draft(&mut self) {
        let draft = self.typing.draft.clone();
        let focus = self.typing.focus;
        for page in &mut self.pages {
            let own = if focus == Some((page.view, page.part())) {
                draft.as_str()
            } else {
                ""
            };
            if page.finder.draft != own {
                page.draft(own);
                page.card.needs_draw = true;
            }
        }
    }
}

/// The apps for Recents, and when they were last used. Those with a window are on the bar.
fn recents(
    apps: &[App],
    recent: &launch::Recent,
    open: impl Fn(&App) -> bool,
) -> Vec<(usize, String)> {
    let mut found: Vec<(usize, String)> = Vec::new();
    for id in &recent.ids {
        let app = apps.iter().position(|app| app.is_called(id));
        let Some(app) = app.filter(|app| !open(&apps[*app])) else {
            continue;
        };
        if !found.iter().any(|(known, _)| *known == app) {
            let time = recent.time_of(id).map(clock::ago);
            found.push((app, time.unwrap_or_default()));
        }
    }
    found
}

wayland_client::delegate_noop!(State: ZwpTextInputManagerV3);
