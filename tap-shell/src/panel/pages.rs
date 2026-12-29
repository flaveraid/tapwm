//! The pages of the panel, most of them to choose a network or a device.

use super::{
    form::Form,
    plan::{Act, Places, Plan, Thing, ABOVE_AND_BELOW},
};
use crate::{
    map::Rect,
    radios::{
        bluetooth::{self, Need},
        mobile, wifi, Around, Device, Link, Lock, Login, Network, Portal, Question, Search, Sim,
        SimLock, Trouble, Update,
    },
};

/// This many rows show at most. Half of one tells that there are more.
const ROWS: f64 = 6.5;
/// The part of a row that opens what else there is to do.
const MORE: f64 = 48.0;
/// The switch at the top, and the way back.
const POWER: f64 = 52.0;
const BACK: f64 = 44.0;
/// The end of the field, to see what is in it.
const EYE: f64 = 52.0;
/// The height of a number to compare.
const CODE: f64 = 64.0;
/// The height of a line of an explanation, and the width of its letters, rather too wide.
const LINE: f64 = 20.0;
const LETTER: f64 = 7.2;

/// What the panel shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Page {
    #[default]
    Home,
    Networks,
    /// What to do with this one.
    Network(Network),
    Password(Network),
    /// This one wants to know who someone is.
    Account(Network),
    /// How to check the server of that one.
    Checks(Network),
    /// To join one that hides its name.
    Hidden,
    Devices,
    Device(Device),
    /// Why this one could not be paired or connected.
    Trouble(Device),
    /// BlueZ wants to know something.
    Question(Question),
    /// Which monitor the slider for the brightness is for.
    Monitors,
    /// What plays sound.
    Speakers,
    /// What records sound.
    Microphones,
    Mobile,
    /// This SIM card wants its PIN.
    Pin(Sim),
    /// To turn the computer off, and the like.
    Power,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Connect,
    Disconnect,
    Forget,
    /// Go on with what was typed or shown.
    Yes,
    No,
    Close,
    Retry,
    Unlock,
    /// Look for a hidden network.
    Find,
    /// Open the page of a network to sign in on.
    SignIn,
}

/// How to put something into a list: its number, whether it is connected, whether it is
/// known, and how near it is.
type Rank = (u32, bool, bool, u8);

/// Only what is connected moves up. The rest stays where it is under a finger, and what is new
/// comes last.
fn arrange<T>(list: &mut [T], order: &mut Vec<u32>, rank: impl Fn(&T) -> Rank) {
    let mut new: Vec<_> = list.iter().map(&rank).collect();
    new.retain(|(id, ..)| !order.contains(id));
    new.sort_by_key(|(_, _, known, signal)| (!known, std::cmp::Reverse(*signal)));
    order.extend(new.iter().map(|(id, ..)| id));
    list.sort_by_key(|item| {
        let (id, is_on, ..) = rank(item);
        (!is_on, order.iter().position(|known| *known == id))
    });
}

impl Plan {
    /// What shows now.
    pub fn page(&self) -> Page {
        let around = &self.status.around;
        if let Some(question) = &around.bluetooth.question {
            return Page::Question(question.clone());
        }
        match &self.opened {
            Page::Network(old) => self.network(old.id).map_or(Page::Networks, Page::Network),
            Page::Device(old) => self.device(old.id).map_or(Page::Devices, Page::Device),
            Page::Trouble(old) => match self.device(old.id) {
                Some(device) if matches!(device.link, Link::On | Link::Joining) => Page::Devices,
                Some(device) if device.trouble.is_some() => Page::Trouble(device),
                _ => self.opened.clone(),
            },
            // The answer to that is what it is like now.
            Page::Pin(old) => {
                let mut sims = around.mobile.sims.iter();
                let sim = sims.find(|sim| sim.id == old.id);
                match sim {
                    Some(sim) if matches!(sim.lock, SimLock::Pin(_)) => Page::Pin(sim.clone()),
                    _ => Page::Mobile,
                }
            }
            // It may be out of reach for a moment while someone types.
            page => page.clone(),
        }
    }

    fn network(&self, id: u32) -> Option<Network> {
        let mut networks = self.status.around.wifi.networks.iter();
        networks.find(|network| network.id == id).cloned()
    }

    fn device(&self, id: u32) -> Option<Device> {
        let mut devices = self.status.around.bluetooth.devices.iter();
        devices.find(|device| device.id == id).cloned()
    }

    /// Whether to look for networks, and for devices.
    pub fn looks(&self) -> (bool, bool) {
        match self.page() {
            Page::Networks
            | Page::Network(_)
            | Page::Password(_)
            | Page::Account(_)
            | Page::Checks(_)
            | Page::Hidden => (true, false),
            Page::Devices | Page::Device(_) | Page::Trouble(_) | Page::Question(_) => (false, true),
            _ => (false, false),
        }
    }

    /// Whether the page is a list.
    pub(super) fn is_list(&self) -> bool {
        let page = self.page();
        matches!(page, Page::Networks | Page::Devices) || self.choices(&page).is_some()
    }

    /// Learn what is new, and return everything.
    pub fn update(&mut self, update: Update) -> Around {
        let known = self.held.as_ref().unwrap_or(&self.status.around);
        // What was just touched on the other part stays as it is.
        let mut around = known.clone();
        match update {
            Update::Wifi(wifi) => around.wifi = wifi,
            Update::Bluetooth(bluetooth) => around.bluetooth = bluetooth,
            Update::Mobile(mobile) => around.mobile = mobile,
        }
        let has_question = around.bluetooth.question != self.status.around.bluetooth.question;
        if self.holds_list() && !has_question {
            self.held = Some(around.clone());
        } else {
            self.held = None;
            self.set_around(around.clone());
        }
        around
    }

    /// Show what had to wait for a finger.
    pub(super) fn let_in(&mut self) {
        if let Some(around) = self.held.take() {
            self.set_around(around);
        }
    }

    /// The numbers of what is in the list.
    fn rows(&self) -> Vec<u32> {
        let around = &self.status.around;
        match self.opened {
            Page::Networks => around.wifi.networks.iter().map(|it| it.id).collect(),
            Page::Devices => around.bluetooth.devices.iter().map(|it| it.id).collect(),
            _ => Vec::new(),
        }
    }

    pub fn set_around(&mut self, mut around: Around) {
        let before = self.rows();
        let mut failed = None;
        if let Some((id, has_begun)) = &mut self.awaited {
            let mut devices = around.bluetooth.devices.iter();
            match devices.find(|device| device.id == *id) {
                // What failed before says nothing about this time.
                Some(device) if device.trouble.is_some() => {
                    failed = has_begun.then(|| device.clone());
                }
                Some(device) => *has_begun |= device.link == Link::Joining,
                None => {}
            }
        }
        if failed.is_some() {
            self.awaited = None;
        }
        let [networks, devices] = &mut self.orders;
        arrange(&mut around.wifi.networks, networks, |network| {
            let is_on = network.link == Link::On;
            (network.id, is_on, network.known, network.signal)
        });
        arrange(&mut around.bluetooth.devices, devices, |device| {
            (device.id, device.link == Link::On, device.paired, 0)
        });
        if around.bluetooth.question != self.status.around.bluetooth.question {
            self.form = Form::default();
        }
        self.status.around = around;
        // What is at the top stays there, whatever comes and goes above it.
        let row = self.sizes().row;
        let top = (self.scroll / row) as usize;
        if self.scroll > 0.0 {
            let after = self.rows();
            let stays = before.iter().skip(top).zip(top..).find_map(|(id, old)| {
                let new = after.iter().position(|known| known == id)?;
                Some((new, old))
            });
            if let Some((new, old)) = stays {
                self.scroll = (self.scroll + (new as f64 - old as f64) * row).max(0.0);
            }
        }
        if let Some(device) = failed.filter(|_| self.opened == Page::Devices) {
            self.open(Page::Trouble(device));
        }
        self.follow_networks();
    }

    /// Go on with the network that someone chose or looks for.
    fn follow_networks(&mut self) {
        let wifi = &self.status.around.wifi;
        let found = match &wifi.search {
            Some((name, Search::Found(id))) if self.sought.as_ref() == Some(name) => Some(*id),
            _ => None,
        };
        if let Some(network) = found.and_then(|id| self.network(id)) {
            self.open(Page::Networks);
            self.due = self.choose_network(network);
        }
        let joined = self.joined.and_then(|id| self.network(id));
        if let Some(network) = joined.filter(|network| network.link == Link::On) {
            // What was typed is right.
            self.attempt = None;
            if network.portal == Portal::Yes && self.opened == Page::Networks {
                self.open(Page::Network(network));
            }
        }
    }

    pub fn open(&mut self, page: Page) {
        let was_home = self.opened == Page::Home;
        if matches!(self.opened, Page::Networks | Page::Devices) {
            self.kept_scroll = self.scroll;
        }
        let is_back = matches!(page, Page::Networks | Page::Devices) && !was_home;
        // The certificate is a part of the form.
        let is_form = |page: &Page| matches!(page, Page::Account(_) | Page::Checks(_));
        if !(is_form(&self.opened) && is_form(&page)) {
            self.form = Form::default();
        }
        self.opened = page;
        self.scroll = if is_back { self.kept_scroll } else { 0.0 };
        self.speed.stop();
        self.pointed = None;
        (self.sought, self.joined) = (None, None);
        if was_home {
            // It may have been a while, so the best comes first again.
            self.orders = Default::default();
            self.set_around(self.status.around.clone());
        }
    }

    pub(super) fn back(&mut self) -> Vec<Act> {
        let to = match self.page() {
            Page::Question(_) => return self.press(Button::No),
            Page::Network(_) | Page::Password(_) | Page::Account(_) | Page::Hidden => {
                Page::Networks
            }
            Page::Checks(network) => Page::Account(network),
            Page::Device(_) | Page::Trouble(_) => Page::Devices,
            Page::Pin(_) => Page::Mobile,
            _ => Page::Home,
        };
        self.open(to);
        vec![Act::Redraw]
    }

    // ---- Where everything goes ----

    pub(super) fn page_places(&self, page: Page) -> Places {
        let sizes = self.sizes();
        let (left, room) = (sizes.pad, self.width() - 2.0 * sizes.pad);
        let line = |y: f64, h: f64| Rect {
            x: left,
            y,
            w: room,
            h,
        };
        let header = line(sizes.pad, sizes.title - sizes.gap);
        let mut places = Places {
            title: Rect {
                x: left + BACK + 4.0,
                w: room - BACK - 4.0,
                ..header
            },
            ..Places::default()
        };
        let back = Rect { w: BACK, ..header };
        places.things.push((Thing::Back, back));
        if matches!(page, Page::Networks | Page::Devices | Page::Mobile) {
            let power = Rect {
                x: header.right() - POWER,
                w: POWER,
                ..header
            };
            places.title.w -= POWER + sizes.gap;
            places.things.push((Thing::Power, power));
        }
        let mut y = sizes.pad + sizes.title;
        if let Page::Trouble(device) = &page {
            for text in wrap(&reason(device), room / LETTER) {
                places.texts.push((text, line(y, LINE)));
                y += LINE;
            }
            y += sizes.gap;
        } else if let Some(text) = self.text(&page) {
            places.texts.push((text, line(y, sizes.heading)));
            y += sizes.heading + sizes.gap / 2.0;
        }
        if let Page::Question(Question {
            need: Need::Compare(code) | Need::Type(code),
            ..
        }) = &page
        {
            places.code = Some((code.clone(), line(y, CODE)));
            y += CODE + sizes.gap;
        }
        for (index, blank) in self.blanks().iter().enumerate() {
            let mut field = line(y, sizes.slider);
            if blank.is_secret() {
                field.w -= EYE;
                let eye = Rect {
                    x: field.right(),
                    w: EYE,
                    ..field
                };
                places.things.push((Thing::Eye, eye));
            }
            places.things.push((Thing::Field(index), field));
            y += sizes.slider + sizes.gap;
        }
        let rows: Vec<_> = match page {
            Page::Networks => {
                let networks = self.status.around.wifi.networks.iter();
                let row = |network: &Network| {
                    let more = network.known.then_some(Thing::NetworkMore(network.id));
                    (Thing::Network(network.id), more)
                };
                let hidden = (Thing::Hidden, None);
                let has_hidden = self.status.around.wifi.on == Some(true);
                let hidden = has_hidden.then_some(hidden);
                networks.map(row).chain(hidden).collect()
            }
            Page::Devices => {
                let devices = self.status.around.bluetooth.devices.iter();
                let row = |device: &Device| {
                    let more = device.paired.then_some(Thing::DeviceMore(device.id));
                    (Thing::Device(device.id), more)
                };
                devices.map(row).collect()
            }
            _ => Vec::new(),
        };
        if matches!(page, Page::Networks | Page::Devices) {
            // As high for few as for many, so that nothing jumps while they are found.
            let most = self.screen.1 - ABOVE_AND_BELOW - sizes.grip - y;
            let shown = (ROWS * sizes.row).min(most.max(2.0 * sizes.row));
            places.whole = (rows.len() as f64 * sizes.row).max(shown);
            places.list = line(y, shown);
            let scroll = self.scroll.clamp(0.0, places.whole - shown);
            for (index, (thing, more)) in rows.into_iter().enumerate() {
                let top = y + index as f64 * sizes.row - scroll;
                if top + sizes.row <= y || top >= y + shown {
                    continue;
                }
                let mut place = line(top, sizes.row);
                if let Some(more) = more {
                    place.w -= MORE;
                    let end = Rect {
                        x: place.right(),
                        w: MORE,
                        ..place
                    };
                    places.things.push((more, end));
                }
                places.things.push((thing, place));
            }
            y += shown + sizes.gap;
        }
        if let Some(choices) = self.choices(&page) {
            let whole = choices.len() as f64 * sizes.row;
            let most = self.screen.1 - ABOVE_AND_BELOW - sizes.grip - y;
            let shown = whole.min(most.max(2.0 * sizes.row));
            places.whole = whole;
            places.list = line(y, shown);
            let scroll = self.scroll.clamp(0.0, whole - shown);
            for (index, thing) in choices.into_iter().enumerate() {
                let top = y + index as f64 * sizes.row - scroll;
                if top + sizes.row > y && top < y + shown {
                    places.things.push((thing, line(top, sizes.row)));
                }
            }
            y += shown + sizes.gap;
        }
        if page == Page::Power {
            for deed in self.deeds() {
                places.things.push((Thing::Deed(deed), line(y, sizes.row)));
                y += sizes.row;
            }
            y += sizes.gap;
        }
        let buttons = self.buttons(&page);
        if !buttons.is_empty() {
            let count = buttons.len() as f64;
            let w = (room - (count - 1.0) * sizes.gap) / count;
            for (index, button) in buttons.into_iter().enumerate() {
                let place = Rect {
                    x: left + index as f64 * (w + sizes.gap),
                    w,
                    ..line(y, sizes.slider)
                };
                places.things.push((Thing::Button(button), place));
            }
            y += sizes.slider + sizes.gap;
        }
        y -= sizes.gap;
        if !self.is_corner() {
            let grip = Rect {
                x: 0.0,
                y,
                w: self.width(),
                h: sizes.grip,
            };
            places.things.push((Thing::Grip, grip));
        }
        places.height = y + sizes.grip;
        places
    }

    pub fn title(&self) -> String {
        match self.page() {
            Page::Home => String::new(),
            Page::Monitors => "Monitor".into(),
            Page::Speakers => "Audio output".into(),
            Page::Microphones => "Audio input".into(),
            Page::Mobile => "Mobile data".into(),
            Page::Pin(sim) => sim.name,
            Page::Power => "Power".into(),
            Page::Networks => "Wi-Fi".into(),
            Page::Devices => "Bluetooth".into(),
            Page::Network(network) | Page::Password(network) | Page::Account(network) => {
                network.name
            }
            Page::Checks(_) => "Check the network".into(),
            Page::Hidden => "Hidden network".into(),
            Page::Device(device) | Page::Trouble(device) => device.name,
            Page::Question(question) => {
                let device = self.device(question.device);
                device.map_or("Bluetooth".into(), |device| device.name)
            }
        }
    }

    /// The small text below the title.
    fn text(&self, page: &Page) -> Option<String> {
        let text = match page {
            Page::Network(network) if network.portal == Portal::Maybe => {
                "Connected. Some need you to sign in first.".into()
            }
            Page::Network(network) => network_state(network),
            Page::Device(device) => device_state(device),
            Page::Password(network) if network.link == Link::Refused => {
                "That did not work. Is the password right?".into()
            }
            Page::Password(_) => "Password of this network".into(),
            Page::Account(network) if matches!(network.link, Link::Refused | Link::Failed) => {
                "That did not work. Is all of this right?".into()
            }
            Page::Account(_) => "Your account for this network".into(),
            Page::Hidden => match &self.status.around.wifi.search {
                Some((name, state)) if self.sought.as_ref() == Some(name) => match state {
                    Search::Missing => "No answer. Upper and lower case count.",
                    _ => "Looking for it",
                },
                _ => "Type its name exactly",
            }
            .into(),
            Page::Question(question) => match question.need {
                Need::Compare(_) => "Does it show the same number?",
                Need::Type(_) => "Type this on it, and then Enter",
                Need::Number => "Type the number that it shows",
                Need::Pin => "Type its PIN, which often is 0000",
                Need::Consent => "Pair with this device?",
            }
            .into(),
            Page::Pin(Sim { lock, .. }) => match lock {
                SimLock::Pin(Some(1)) => "PIN of the SIM card, 1 try left".into(),
                SimLock::Pin(Some(tries)) => format!("PIN of the SIM card, {tries} tries left"),
                _ => "PIN of the SIM card".into(),
            },
            _ => return None,
        };
        Some(text)
    }

    /// What a list says when there is nothing in it.
    pub fn empty(&self) -> Option<&'static str> {
        let around = &self.status.around;
        let (on, is_empty, texts) = match self.page() {
            Page::Networks => {
                let is_empty = around.wifi.networks.is_empty();
                let texts = ["Wi-Fi is off", "Looking for networks"];
                (around.wifi.on, is_empty, texts)
            }
            Page::Devices => {
                let is_empty = around.bluetooth.devices.is_empty();
                let texts = ["Bluetooth is off", "Looking for devices"];
                (around.bluetooth.on, is_empty, texts)
            }
            Page::Mobile => {
                let mobile = &around.mobile;
                let texts = ["Mobile data is off", "No SIM card"];
                (mobile.on, mobile.sims.is_empty(), texts)
            }
            _ => return None,
        };
        is_empty.then_some(texts[usize::from(on == Some(true))])
    }

    fn buttons(&self, page: &Page) -> Vec<Button> {
        let for_link = |link: Link| match link {
            Link::On | Link::Joining => vec![Button::Forget, Button::Disconnect],
            _ => vec![Button::Forget, Button::Connect],
        };
        match page {
            Page::Network(network) => {
                let mut buttons = for_link(network.link);
                if network.portal != Portal::No && self.status.has_browser {
                    buttons.push(Button::SignIn);
                }
                buttons
            }
            Page::Device(device) => for_link(device.link),
            Page::Trouble(device) if device.paired => vec![Button::Forget, Button::Retry],
            Page::Trouble(_) => vec![Button::Close, Button::Retry],
            Page::Password(_) | Page::Account(_) => vec![Button::Connect],
            Page::Hidden => vec![Button::Find],
            Page::Pin(_) => vec![Button::Unlock],
            Page::Question(question) => match question.need {
                Need::Type(_) => vec![Button::No],
                _ => vec![Button::No, Button::Yes],
            },
            _ => Vec::new(),
        }
    }

    // ---- What a tap does ----

    pub(super) fn tap_radio(&mut self, thing: Thing) -> Vec<Act> {
        let around = &mut self.status.around;
        let flip = |on: &mut Option<bool>| {
            *on = on.map(|on| !on);
            on.unwrap_or_default()
        };
        let page = match thing {
            Thing::Power if self.opened == Page::Devices => {
                return self.tap_radio(Thing::Bluetooth)
            }
            Thing::Power if self.opened == Page::Mobile => return self.tap_radio(Thing::Mobile),
            Thing::Mobile => {
                let command = mobile::Command::Turn(flip(&mut around.mobile.on));
                return vec![Act::Redraw, Act::Mobile(command)];
            }
            Thing::Roaming => {
                let command = mobile::Command::Roam(flip(&mut around.mobile.roams));
                return vec![Act::Redraw, Act::Mobile(command)];
            }
            Thing::Monitor(_) | Thing::Speaker(_) | Thing::Microphone(_) | Thing::Sim(_) => {
                return self.choose(thing)
            }
            Thing::BrightnessMore => Page::Monitors,
            Thing::VolumeMore => Page::Speakers,
            Thing::InputMore => Page::Microphones,
            Thing::MobileMore => Page::Mobile,
            Thing::PowerMenu => Page::Power,
            Thing::Wifi | Thing::Power => {
                let command = wifi::Command::Turn(flip(&mut around.wifi.on));
                return vec![Act::Redraw, Act::Wifi(command)];
            }
            Thing::Bluetooth => {
                let command = bluetooth::Command::Turn(flip(&mut around.bluetooth.on));
                return vec![Act::Redraw, Act::Bluetooth(command)];
            }
            Thing::WifiMore => Page::Networks,
            Thing::BluetoothMore => Page::Devices,
            Thing::Hidden => Page::Hidden,
            Thing::Check | Thing::Method | Thing::Certificate(_) => return self.tap_account(thing),
            Thing::Network(id) => match self.network(id) {
                Some(network) => return self.choose_network(network),
                None => return vec![Act::Redraw],
            },
            Thing::Device(id) => match self.device(id) {
                Some(device) if device.link == Link::On => Page::Device(device),
                Some(device) if device.link != Link::Joining => return self.connect(id),
                _ => return vec![Act::Redraw],
            },
            Thing::NetworkMore(id) => self.network(id).map_or(Page::Networks, Page::Network),
            Thing::DeviceMore(id) => self.device(id).map_or(Page::Devices, Page::Device),
            Thing::Back => return self.back(),
            Thing::Eye => {
                self.form.is_shown ^= true;
                return vec![Act::Redraw];
            }
            Thing::Field(index) => {
                self.form.focus = index;
                return vec![Act::Redraw, Act::Type];
            }
            Thing::Button(button) => return self.press(button),
            _ => return vec![Act::Redraw],
        };
        self.open(page);
        vec![Act::Redraw]
    }

    fn choose_network(&mut self, network: Network) -> Vec<Act> {
        let needs_login = !network.known || network.link == Link::Refused;
        match network.link {
            Link::Joining => {}
            Link::On => self.open(Page::Network(network)),
            _ if needs_login && network.lock.has_password() => self.open(Page::Password(network)),
            _ if needs_login && network.lock == Lock::Account => self.open_account(network),
            _ if network.lock == Lock::Other && !network.known => {}
            _ => return self.join(network.id, None),
        }
        vec![Act::Redraw]
    }

    fn join(&mut self, id: u32, login: Option<Login>) -> Vec<Act> {
        self.joined = Some(id);
        for network in &mut self.status.around.wifi.networks {
            if network.id == id {
                network.link = Link::Joining;
            }
        }
        vec![Act::Redraw, Act::Wifi(wifi::Command::Join(id, login))]
    }

    fn connect(&mut self, id: u32) -> Vec<Act> {
        for device in &mut self.status.around.bluetooth.devices {
            if device.id == id {
                device.link = Link::Joining;
            }
        }
        self.awaited = Some((id, false));
        let command = bluetooth::Command::Connect(id);
        vec![Act::Redraw, Act::Bluetooth(command)]
    }

    pub(super) fn press(&mut self, button: Button) -> Vec<Act> {
        let is_yes = !matches!(
            button,
            Button::No | Button::Close | Button::Forget | Button::Disconnect
        );
        if is_yes && !self.is_complete() {
            return vec![Act::Redraw];
        }
        match self.page() {
            Page::Password(network) => {
                let password = std::mem::take(&mut self.form.texts[0]);
                self.open(Page::Networks);
                self.join(network.id, Some(Login::Password(password)))
            }
            Page::Account(network) => {
                let account = self.take_account(network.id);
                self.open(Page::Networks);
                self.join(network.id, Some(Login::Account(account)))
            }
            Page::Hidden => {
                let name = self.form.texts[0].0.clone();
                self.sought = Some(name.clone());
                self.status.around.wifi.search = Some((name.clone(), Search::Looking));
                vec![Act::Redraw, Act::Wifi(wifi::Command::Find(name))]
            }
            Page::Network(_) if button == Button::SignIn => vec![Act::Redraw, Act::SignIn],
            Page::Network(network) => {
                self.open(Page::Networks);
                let id = network.id;
                let command = match button {
                    Button::Forget => wifi::Command::Forget(id),
                    Button::Disconnect => wifi::Command::Leave(id),
                    // It may take a password first.
                    _ => return self.choose_network(network),
                };
                vec![Act::Redraw, Act::Wifi(command)]
            }
            Page::Device(device) | Page::Trouble(device) => {
                self.open(Page::Devices);
                let id = device.id;
                let command = match button {
                    Button::Forget => bluetooth::Command::Forget(id),
                    Button::Disconnect => bluetooth::Command::Disconnect(id),
                    Button::Close => return vec![Act::Redraw],
                    _ => return self.connect(id),
                };
                vec![Act::Redraw, Act::Bluetooth(command)]
            }
            Page::Question(_) => {
                let text = std::mem::take(&mut self.form.texts[0].0);
                self.status.around.bluetooth.question = None;
                self.open(Page::Devices);
                let answer = bluetooth::Command::Answer(is_yes.then_some(text));
                vec![Act::Redraw, Act::Bluetooth(answer)]
            }
            Page::Pin(_) => {
                let pin = std::mem::take(&mut self.form).texts[0].clone();
                vec![Act::Redraw, Act::Mobile(mobile::Command::Unlock(pin))]
            }
            _ => vec![Act::Redraw],
        }
    }
}

/// How it is with a network, or nothing if there is nothing to say.
pub fn network_state(network: &Network) -> String {
    match network.link {
        Link::On if network.portal == Portal::Yes => "Connected, but you have to sign in",
        Link::On => "Connected",
        Link::Joining => "Connecting",
        Link::Failed => "Could not connect",
        Link::Refused if network.lock == Lock::Account => "Failed. Is your account right?",
        Link::Refused => "Failed. Is the password right?",
        Link::Off if network.known => "Saved",
        Link::Off if network.lock == Lock::Other => "Needs a certificate, or is too old",
        Link::Off => "",
    }
    .into()
}

pub fn device_state(device: &Device) -> String {
    match (device.link, device.battery) {
        (Link::On, Some(battery)) => format!("Connected, battery at {battery}%"),
        (Link::On, None) => "Connected".into(),
        (Link::Joining, _) if !device.paired => "Pairing".into(),
        (Link::Joining, _) => "Connecting".into(),
        (Link::Failed | Link::Refused, _) => match &device.trouble {
            Some(Trouble::Silent { is_near: true }) => "No answer, probably in use elsewhere",
            Some(Trouble::Silent { is_near: false }) => "No answer, off or out of range",
            Some(Trouble::Refused) => "Refused by the device",
            Some(Trouble::WrongNumber) => "Wrong number",
            Some(Trouble::TookLong) => "Took too long",
            Some(Trouble::Forgotten) => "Has to be paired again",
            Some(Trouble::Unused) => "Nothing here can use it",
            Some(Trouble::Busy) => "Busy, try again",
            Some(Trouble::Other(_)) | None if device.paired => "Could not connect",
            Some(Trouble::Other(_)) | None => "Could not pair",
        }
        .into(),
        (Link::Off, _) if device.paired => "Paired".into(),
        (Link::Off, _) => String::new(),
    }
}

/// What went wrong with a device, and what helps.
fn reason(device: &Device) -> String {
    let is_paired = device.paired;
    let what = if is_paired {
        "Could not connect."
    } else {
        "Could not pair."
    };
    let why = match &device.trouble {
        Some(Trouble::Silent { is_near: true }) if is_paired => {
            "The device is nearby but does not answer. It is probably connected to another \
             device. Disconnect it there, then try again."
        }
        Some(Trouble::Silent { is_near: true }) => {
            "The device is nearby but does not answer. It is probably connected to another \
             device. Disconnect it there or put it in pairing mode, then try again."
        }
        Some(Trouble::Silent { is_near: false }) => {
            "The device does not answer. It is off, out of range or connected to another device."
        }
        Some(Trouble::Refused) if is_paired => {
            "The device ended the connection. It may be in use by another device."
        }
        Some(Trouble::Refused) => {
            "The device refused. It may be connected to another device, or not in pairing mode."
        }
        Some(Trouble::WrongNumber) => "The device did not accept the number.",
        Some(Trouble::TookLong) => {
            "It took too long. Put the device in pairing mode, and confirm on both sides."
        }
        Some(Trouble::Forgotten) => {
            "The device and this computer no longer recognize each other. Forget the device, put \
             it in pairing mode, then pair it again."
        }
        Some(Trouble::Unused) => {
            "The device is paired, but nothing on this computer can use it. Headphones and \
             speakers need a running sound server with Bluetooth support."
        }
        Some(Trouble::Busy) => "Bluetooth is still busy with this device. Try again in a moment.",
        Some(Trouble::Other(text)) => return format!("{what} Bluetooth reported: {text}"),
        None => "",
    };
    format!("{what} {why}")
}

/// Lines of at most this many letters, as long as no word is longer.
fn wrap(text: &str, most: f64) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if (line.chars().count() + 1 + word.chars().count()) as f64 <= most => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.into()),
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{
        super::{
            form::Blank,
            plan::{Place, Status},
        },
        *,
    };
    use crate::{
        finder::Key,
        radios::{
            account::{Account, Check, Method},
            Bluetooth, Secret, Wifi,
        },
    };

    fn network(id: u32, signal: u8) -> Network {
        Network {
            id,
            name: format!("net {id}"),
            signal,
            lock: Lock::Password,
            ..Network::default()
        }
    }

    fn device(id: u32) -> Device {
        Device {
            id,
            name: format!("device {id}"),
            ..Device::default()
        }
    }

    fn around(networks: Vec<Network>, devices: Vec<Device>) -> Around {
        Around {
            wifi: Wifi {
                on: Some(true),
                networks,
                search: None,
            },
            bluetooth: Bluetooth {
                on: Some(true),
                devices,
                question: None,
            },
            ..Around::default()
        }
    }

    fn plan(around: Around) -> Plan {
        let mut plan = Plan::new(Status::default(), Place::Top, (1368.0, 912.0));
        plan.set_around(around);
        plan
    }

    fn tap(plan: &mut Plan, thing: Thing) -> Vec<Act> {
        let places = plan.places().things;
        let place = places.iter().find(|(known, _)| *known == thing);
        let (_, place) = place.unwrap_or_else(|| panic!("no {thing:?}"));
        let pos = (place.x + place.w / 2.0, place.y + place.h / 2.0);
        plan.down(1, pos, 0.0, Duration::ZERO);
        plan.up(1, 9.0)
    }

    fn names(plan: &Plan) -> Vec<u32> {
        let networks = plan.status.around.wifi.networks.iter();
        networks.map(|network| network.id).collect()
    }

    #[test]
    fn lists_only_change_their_order_for_what_is_connected() {
        let mut known = network(3, 0);
        known.known = true;
        let all = vec![network(1, 1), network(2, 3), known.clone()];
        let mut plan = plan(around(all, Vec::new()));
        tap(&mut plan, Thing::WifiMore);
        assert_eq!(plan.looks(), (true, false));
        assert_eq!(names(&plan), [3, 2, 1]);
        // Stronger now, and with a new one.
        let mut all = vec![network(4, 3), network(1, 3), network(2, 0), known];
        plan.set_around(around(all.clone(), Vec::new()));
        assert_eq!(names(&plan), [3, 2, 1, 4]);
        all[1].link = Link::On;
        plan.set_around(around(all, Vec::new()));
        assert_eq!(names(&plan), [1, 3, 2, 4]);
    }

    #[test]
    fn a_new_network_takes_a_password() {
        let mut plan = plan(around(vec![network(7, 3)], Vec::new()));
        tap(&mut plan, Thing::WifiMore);
        assert!(!plan.types());
        assert_eq!(tap(&mut plan, Thing::Network(7)), [Act::Redraw]);
        assert!(plan.types());
        plan.key(Key::Text("short".into()));
        assert_eq!(plan.key(Key::Enter), [Act::Redraw]);
        plan.key(Key::Text(" one".into()));
        // It can go out of reach meanwhile.
        plan.set_around(around(Vec::new(), Vec::new()));
        assert!(plan.types());
        plan.set_around(around(vec![network(7, 3)], Vec::new()));
        let password = Some(Login::Password(Secret("short one".into())));
        let join = Act::Wifi(wifi::Command::Join(7, password));
        let acts = tap(&mut plan, Thing::Button(Button::Connect));
        assert_eq!(acts, [Act::Redraw, join]);
        assert_eq!(plan.page(), Page::Networks);
        assert_eq!(plan.form, Form::default());

        // Another tap does not disturb it. With a wrong password, it asks again.
        assert_eq!(tap(&mut plan, Thing::Network(7)), [Act::Redraw]);
        assert_eq!(plan.page(), Page::Networks);
        let mut refused = network(7, 3);
        (refused.link, refused.known) = (Link::Refused, true);
        plan.set_around(around(vec![refused], Vec::new()));
        tap(&mut plan, Thing::Network(7));
        assert!(plan.types());
        plan.key(Key::Escape);
        assert_eq!(plan.page(), Page::Networks);
        tap(&mut plan, Thing::Back);
        assert_eq!((plan.page(), plan.looks()), (Page::Home, (false, false)));
    }

    #[test]
    fn hidden_networks_go_on_like_others_once_they_are_found() {
        let mut plan = plan(around(Vec::new(), Vec::new()));
        tap(&mut plan, Thing::WifiMore);
        tap(&mut plan, Thing::Hidden);
        assert_eq!((plan.types(), plan.looks()), (true, (true, false)));
        assert_eq!(plan.key(Key::Enter), [Act::Redraw]);
        plan.key(Key::Text("Attic".into()));
        let find = Act::Wifi(wifi::Command::Find("Attic".into()));
        assert_eq!(plan.key(Key::Enter), [Act::Redraw, find]);
        let text = |plan: &Plan| plan.places().texts[0].0.clone();
        assert_eq!(text(&plan), "Looking for it");
        let mut now = around(vec![network(7, 3)], Vec::new());
        now.wifi.search = Some(("Attic".into(), Search::Missing));
        plan.set_around(now.clone());
        assert!(text(&plan).starts_with("No answer"));
        // One that takes a password asks for it, and an open one is joined.
        plan.key(Key::Enter);
        now.wifi.search = Some(("Attic".into(), Search::Found(7)));
        plan.set_around(now.clone());
        assert_eq!(plan.page(), Page::Password(network(7, 3)));
        plan.key(Key::Escape);
        tap(&mut plan, Thing::Hidden);
        plan.key(Key::Text("Attic".into()));
        // This is still from before.
        plan.set_around(now.clone());
        assert_eq!(plan.page(), Page::Hidden);
        plan.key(Key::Enter);
        now.wifi.networks[0].lock = Lock::Open;
        plan.set_around(now);
        assert_eq!(plan.page(), Page::Networks);
        let join = Act::Wifi(wifi::Command::Join(7, None));
        assert_eq!(plan.wait(Duration::ZERO), [Act::Redraw, join]);
        assert_eq!(plan.wait(Duration::ZERO), []);
    }

    #[test]
    fn some_networks_take_an_account() {
        let work = || Network {
            lock: Lock::Account,
            ..network(7, 3)
        };
        let mut plan = plan(around(vec![work()], Vec::new()));
        tap(&mut plan, Thing::WifiMore);
        tap(&mut plan, Thing::Network(7));
        assert_eq!(plan.page(), Page::Account(work()));
        plan.key(Key::Text("me".into()));
        plan.key(Key::Enter);
        plan.key(Key::Text("hush".into()));
        // Without the name of the server, a certificate means nothing.
        assert_eq!(plan.key(Key::Enter), [Act::Redraw]);
        assert_eq!((plan.form.focus, plan.is_complete()), (2, false));
        tap(&mut plan, Thing::Field(0));
        plan.key(Key::Text("@example.edu".into()));
        assert!(plan.is_complete());
        assert_eq!(plan.hint(Blank::Server), "Server: example.edu");

        // Another check keeps what was typed.
        let acts = tap(&mut plan, Thing::Check);
        assert_eq!(acts, [Act::Redraw, Act::Certificates]);
        plan.certificates = vec!["/x/school.pem".into()];
        assert_eq!(plan.choices(&plan.page()).unwrap().len(), 3);
        tap(&mut plan, Thing::Certificate(1));
        tap(&mut plan, Thing::Method);
        let wanted = |check: Check| {
            let account = Account {
                user: "me@example.edu".into(),
                password: Secret("hush".into()),
                check,
                method: Method::Plain,
            };
            Act::Wifi(wifi::Command::Join(7, Some(Login::Account(account))))
        };
        let file = Check::File {
            path: "/x/school.pem".into(),
            server: String::new(),
        };
        let acts = tap(&mut plan, Thing::Button(Button::Connect));
        assert_eq!(acts, [Act::Redraw, wanted(file)]);
        assert_eq!(
            (plan.page(), &plan.form),
            (Page::Networks, &Form::default())
        );

        // Nobody has to type all of it again if it does not work.
        let mut refused = work();
        refused.link = Link::Refused;
        plan.set_around(around(vec![refused], Vec::new()));
        tap(&mut plan, Thing::Network(7));
        assert!(plan.is_complete());
        tap(&mut plan, Thing::Check);
        tap(&mut plan, Thing::Certificate(2));
        assert_eq!(plan.blanks(), [Blank::User, Blank::Password]);
        let acts = plan.key(Key::Enter);
        assert_eq!(acts, [Act::Redraw, wanted(Check::Never)]);
        let mut on = work();
        (on.link, on.known, on.user) = (Link::On, true, "me@example.edu".into());
        plan.set_around(around(vec![on.clone()], Vec::new()));
        assert_eq!(plan.attempt, None);

        // Later on, only the password may be new.
        on.link = Link::Refused;
        plan.set_around(around(vec![on], Vec::new()));
        tap(&mut plan, Thing::Network(7));
        assert_eq!(plan.form.texts[0].0, "me@example.edu");
        assert_eq!(plan.choices(&plan.page()), None);
    }

    #[test]
    fn known_networks_connect_right_away_and_can_be_forgotten() {
        let (mut known, mut open, mut other) = (network(1, 3), network(2, 2), network(3, 1));
        known.known = true;
        open.lock = Lock::Open;
        other.lock = Lock::Other;
        let all = around(vec![known.clone(), open, other], Vec::new());
        let mut plan = plan(all);
        tap(&mut plan, Thing::WifiMore);
        for id in [1, 2] {
            let join = Act::Wifi(wifi::Command::Join(id, None));
            assert_eq!(tap(&mut plan, Thing::Network(id)), [Act::Redraw, join]);
        }
        assert_eq!(tap(&mut plan, Thing::Network(3)), [Act::Redraw]);
        assert_eq!(plan.page(), Page::Networks);
        // This one may have a page of its own.
        known.portal = Portal::Yes;
        plan.status.has_browser = true;
        plan.set_around(around(vec![known.clone()], Vec::new()));
        tap(&mut plan, Thing::Network(1));
        known.link = Link::On;
        plan.set_around(around(vec![known.clone()], Vec::new()));
        assert_eq!(plan.page(), Page::Network(known.clone()));
        let acts = tap(&mut plan, Thing::Button(Button::SignIn));
        assert_eq!(acts, [Act::Redraw, Act::SignIn]);
        // It does not come up again by itself.
        tap(&mut plan, Thing::Back);
        plan.set_around(around(vec![known.clone()], Vec::new()));
        assert_eq!(plan.page(), Page::Networks);
        known.link = Link::On;
        plan.set_around(around(vec![known.clone()], Vec::new()));
        tap(&mut plan, Thing::Network(1));
        assert_eq!(plan.page(), Page::Network(known));
        let forget = Act::Wifi(wifi::Command::Forget(1));
        let acts = tap(&mut plan, Thing::Button(Button::Forget));
        assert_eq!(acts, [Act::Redraw, forget]);
        // One that is gone has no page.
        tap(&mut plan, Thing::NetworkMore(1));
        plan.set_around(around(Vec::new(), Vec::new()));
        assert_eq!(plan.page(), Page::Networks);
    }

    #[test]
    fn pairing_asks_and_can_be_stopped() {
        let mut plan = plan(around(Vec::new(), vec![device(5)]));
        tap(&mut plan, Thing::BluetoothMore);
        assert_eq!(plan.looks(), (false, true));
        let connect = Act::Bluetooth(bluetooth::Command::Connect(5));
        assert_eq!(tap(&mut plan, Thing::Device(5)), [Act::Redraw, connect]);
        let ask = |plan: &mut Plan, need: Need| {
            let mut around = around(Vec::new(), vec![device(5)]);
            around.bluetooth.question = Some(Question { device: 5, need });
            plan.set_around(around);
        };
        let answer = |answer: Option<&str>| {
            let answer = answer.map(str::to_string);
            Act::Bluetooth(bluetooth::Command::Answer(answer))
        };
        ask(&mut plan, Need::Compare("012345".into()));
        assert_eq!((plan.title(), plan.types()), ("device 5".into(), false));
        assert_eq!(plan.places().code.unwrap().0, "012345");
        let acts = tap(&mut plan, Thing::Button(Button::Yes));
        assert_eq!(acts, [Act::Redraw, answer(Some(""))]);
        assert_eq!(plan.page(), Page::Devices);

        ask(&mut plan, Need::Number);
        assert!(plan.types());
        plan.key(Key::Text("12a".into()));
        assert_eq!(plan.key(Key::Enter), [Act::Redraw]);
        plan.key(Key::Back);
        assert_eq!(plan.key(Key::Enter), [Act::Redraw, answer(Some("12"))]);
        ask(&mut plan, Need::Type("998877".into()));
        assert_eq!(tap(&mut plan, Thing::Back), [Act::Redraw, answer(None)]);
    }

    /// A finger on the list goes this way, with one step for each of these.
    fn swipe(plan: &mut Plan, steps: &[(f64, f64)]) -> Vec<Act> {
        let list = plan.places().list;
        let start = (list.x + 100.0, list.y + 200.0);
        plan.down(1, start, 0.0, Duration::ZERO);
        let mut acts = Vec::new();
        for (index, (x, y)) in steps.iter().enumerate() {
            let at = 8.0 * (index + 1) as f64;
            acts.extend(plan.motion(1, (start.0 + x, start.1 + y), at));
        }
        acts.extend(plan.up(1, 8.0 * steps.len() as f64 + 2.0));
        acts.retain(|act| *act != Act::Redraw);
        acts
    }

    fn devices(count: u32) -> Plan {
        let mut plan = plan(around(Vec::new(), (0..count).map(device).collect()));
        tap(&mut plan, Thing::BluetoothMore);
        plan
    }

    #[test]
    fn fast_swipes_scroll_and_are_no_taps() {
        let step = Duration::from_millis(16);
        // Straight, far away at once, and a little sideways at first.
        for steps in [
            &[(0.0, -12.0), (0.0, -40.0), (0.0, -90.0)][..],
            &[(0.0, -70.0)],
            &[(12.0, -6.0), (16.0, -60.0)],
        ] {
            let mut plan = devices(30);
            assert_eq!(swipe(&mut plan, steps), []);
            assert!(plan.scroll >= 40.0, "{steps:?}: {}", plan.scroll);
            plan.coast(step);
            // The next finger only stops it, even if it does not move.
            assert_eq!(swipe(&mut plan, &[]), []);
            let scroll = plan.scroll;
            assert!(!plan.coast(step));
            assert_eq!(swipe(&mut plan, steps), []);
            assert!(plan.scroll > scroll);
        }
        // With little in it, the panel does not go away instead.
        let mut plan = devices(3);
        assert_eq!(swipe(&mut plan, &[(0.0, -70.0)]), []);
        assert_eq!(plan.places().list.y, plan.places().things[2].1.y);
    }

    #[test]
    fn lists_hold_still_under_a_finger() {
        let mut plan = devices(30);
        let shown = |plan: &Plan| -> Vec<_> {
            let things = plan.places().things;
            let is_row = |thing: &Thing| matches!(thing, Thing::Device(_));
            things.into_iter().filter(|(it, _)| is_row(it)).collect()
        };
        plan.scroll = 10.0 * 56.0 + 20.0;
        let before = shown(&plan);
        let (_, first) = before[1];
        let pos = (first.x + 60.0, first.y + 20.0);
        plan.down(1, pos, 0.0, Duration::ZERO);
        // Some are gone, and one from further down is connected.
        let mut left: Vec<_> = (2..40).filter(|id| *id != 5).map(device).collect();
        left[20].link = Link::On;
        plan.update(Update::Bluetooth(around(Vec::new(), left).bluetooth));
        assert_eq!(shown(&plan), before);
        let acts = plan.up(1, 9.0);
        let connect = Act::Bluetooth(bluetooth::Command::Connect(11));
        assert_eq!(acts, [Act::Redraw, connect]);
        assert_eq!(plan.status.around.bluetooth.devices.len(), 37);
        // The rows that show are where they were.
        assert_eq!(shown(&plan), before);
    }

    #[test]
    fn failures_are_explained() {
        let mut plan = devices(30);
        plan.scroll = 100.0;
        let connect = Act::Bluetooth(bluetooth::Command::Connect(4));
        assert_eq!(tap(&mut plan, Thing::Device(4))[1], connect);
        let mut failed: Vec<_> = (0..30).map(device).collect();
        failed[4].link = Link::Joining;
        let joining = Update::Bluetooth(around(Vec::new(), failed.clone()).bluetooth);
        plan.update(joining.clone());
        failed[4].link = Link::Failed;
        failed[4].trouble = Some(Trouble::Silent { is_near: true });
        let update = Update::Bluetooth(around(Vec::new(), failed.clone()).bluetooth);
        plan.update(update.clone());
        assert_eq!(plan.title(), "device 4");
        assert_eq!(plan.looks(), (false, true));
        let texts = plan.places().texts;
        let text: Vec<_> = texts.iter().map(|(text, _)| text.as_str()).collect();
        let text = text.join(" ");
        assert!(
            text.contains("probably connected to another device"),
            "{text}"
        );
        // It does not come up again by itself.
        tap(&mut plan, Thing::Button(Button::Close));
        plan.update(update.clone());
        assert_eq!((plan.page(), plan.scroll), (Page::Devices, 100.0));
        tap(&mut plan, Thing::Device(4));
        // This is still from before.
        plan.update(update.clone());
        assert_eq!(plan.page(), Page::Devices);
        plan.update(joining);
        plan.update(update);
        assert_eq!(tap(&mut plan, Thing::Button(Button::Retry))[1], connect);
        assert_eq!(plan.page(), Page::Devices);
    }

    #[test]
    fn nothing_overlaps_on_any_page() {
        let mut known = network(0, 3);
        (known.known, known.link) = (true, Link::On);
        let mut networks = vec![known.clone()];
        networks.extend((1..30).map(|id| network(id, 1)));
        let mut paired = device(1);
        paired.paired = true;
        let mut failed = paired.clone();
        failed.trouble = Some(Trouble::Unused);
        let question = |need| Page::Question(Question { device: 1, need });
        let pages = [
            Page::Networks,
            Page::Network(known.clone()),
            Page::Password(known),
            Page::Account(network(1, 1)),
            Page::Checks(network(1, 1)),
            Page::Hidden,
            Page::Devices,
            Page::Device(paired.clone()),
            Page::Trouble(failed.clone()),
            question(Need::Compare("1".into())),
            question(Need::Pin),
        ];
        for (screen, place) in [
            (1368.0, Place::Top),
            (300.0, Place::Top),
            (1368.0, Place::Corner { is_dense: false }),
            (1368.0, Place::Corner { is_dense: true }),
        ] {
            for page in &pages {
                let mut around = around(networks.clone(), vec![paired.clone()]);
                if let Page::Question(question) = page {
                    around.bluetooth.question = Some(question.clone());
                }
                let mut plan = Plan::new(Status::default(), place, (screen, 912.0));
                plan.set_around(around);
                plan.open(page.clone());
                let places = plan.places();
                assert!(places.height + ABOVE_AND_BELOW <= 912.0);
                for (i, (a, first)) in places.things.iter().enumerate() {
                    assert!(first.x >= 0.0 && first.right() <= plan.width(), "{a:?}");
                    for (b, second) in &places.things[i + 1..] {
                        let apart = first.right() <= second.x
                            || second.right() <= first.x
                            || first.y + first.h <= second.y
                            || second.y + second.h <= first.y;
                        // What is cut off at the end of the list cannot be touched.
                        let is_cut = first.y + first.h > places.list.y + places.list.h;
                        assert!(apart || is_cut, "{a:?} {b:?}");
                    }
                }
            }
        }
    }
}
