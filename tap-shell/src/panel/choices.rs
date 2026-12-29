//! The parts of the panel that choose a monitor, a speaker, a microphone or a SIM card, airplane mode, and
//! what the page behind the power button has.

use super::{
    form::CheckBy,
    pages::Page,
    plan::{Act, Deed, Pick, Plan, Thing, WasOn},
};
use crate::{
    radios::{account::Method, bluetooth, mobile, wifi, SimLock},
    system::{Change, Output},
};

/// Something to choose: its name, and what there is to say about it.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub name: String,
    pub state: String,
    pub is_used: bool,
}

fn percent(level: f64) -> u32 {
    (level * 100.0).round() as u32
}

impl Plan {
    // ---- Monitors ----

    /// The monitors that the slider can be for.
    pub(super) fn picks(&self) -> Vec<Pick> {
        let levels = &self.status.levels;
        let own = levels.brightness.map(|_| Pick::Own);
        let others = levels.monitors.iter().map(|it| Pick::Monitor(it.id));
        let mut picks: Vec<_> = own.into_iter().chain(others).collect();
        if picks.len() > 1 {
            picks.push(Pick::All);
        }
        picks
    }

    /// What was chosen, or the first if that is not there any more.
    pub fn pick(&self) -> Option<Pick> {
        let picks = self.picks();
        let chosen = picks.iter().find(|pick| **pick == self.status.pick);
        chosen.or(picks.first()).copied()
    }

    /// What the slider shows.
    pub fn brightness(&self) -> Option<f64> {
        let monitor = |id| self.monitor(id).map(|it| it.level);
        match self.pick()? {
            Pick::Monitor(id) => monitor(id),
            Pick::Own | Pick::All => {
                let first = self.status.levels.monitors.first();
                let own = self.status.levels.brightness;
                own.or_else(|| first.map(|it| it.level))
            }
        }
    }

    fn monitor(&self, id: u32) -> Option<&Output> {
        self.status.levels.monitors.iter().find(|it| it.id == id)
    }

    pub(super) fn set_brightness(&mut self, level: f64) -> Vec<Change> {
        let pick = self.pick();
        let levels = &mut self.status.levels;
        let mut changes = Vec::new();
        if matches!(pick, Some(Pick::Own | Pick::All)) && levels.brightness.is_some() {
            levels.brightness = Some(level);
            changes.push(Change::Brightness(level));
        }
        for monitor in &mut levels.monitors {
            if [Some(Pick::All), Some(Pick::Monitor(monitor.id))].contains(&pick) {
                monitor.level = level;
                changes.push(Change::Monitor(monitor.id, level));
            }
        }
        changes
    }

    // ---- Lists ----

    /// What is in the list of a page to choose from.
    pub(super) fn choices(&self, page: &Page) -> Option<Vec<Thing>> {
        let choices = match page {
            Page::Monitors => self.picks().into_iter().map(Thing::Monitor).collect(),
            Page::Speakers => {
                let speakers = self.status.levels.speakers.iter();
                speakers.map(|it| Thing::Speaker(it.id)).collect()
            }
            Page::Microphones => {
                let microphones = self.status.levels.microphones.iter();
                microphones.map(|it| Thing::Microphone(it.id)).collect()
            }
            Page::Mobile => {
                let mobile = &self.status.around.mobile;
                let sims = mobile.sims.iter().map(|sim| Thing::Sim(sim.id));
                let roaming = mobile.roams.map(|_| Thing::Roaming);
                // Without a card, a text takes its place.
                let mut all: Vec<_> = sims.collect();
                if !all.is_empty() {
                    all.extend(roaming);
                }
                all
            }
            // What is saved may come from someone who knows better.
            Page::Account(network) if !network.known => vec![Thing::Check, Thing::Method],
            Page::Checks(_) => {
                let all = 0..self.checks().len();
                all.map(Thing::Certificate).collect()
            }
            _ => return None,
        };
        Some(choices)
    }

    /// What to write for one of these.
    pub fn choice(&self, thing: Thing) -> Option<Choice> {
        let choice = match thing {
            Thing::Monitor(pick) => {
                let level = |level| format!("Brightness {}%", percent(level));
                let (name, state) = match pick {
                    Pick::Own => {
                        let own = self.status.levels.brightness?;
                        ("Tablet screen".into(), level(own))
                    }
                    Pick::Monitor(id) => {
                        let monitor = self.monitor(id)?;
                        (monitor.name.clone(), level(monitor.level))
                    }
                    Pick::All => ("All monitors".into(), "Same brightness".into()),
                };
                Choice {
                    name,
                    state,
                    is_used: self.pick() == Some(pick),
                }
            }
            Thing::Speaker(id) | Thing::Microphone(id) => {
                let levels = &self.status.levels;
                let (all, used) = match thing {
                    Thing::Speaker(_) => (&levels.speakers, levels.speaker),
                    _ => (&levels.microphones, levels.microphone),
                };
                let own = all.iter().find(|it| it.id == id)?;
                Choice {
                    name: own.name.clone(),
                    state: format!("Volume {}%", percent(own.level)),
                    is_used: used == Some(id),
                }
            }
            Thing::Sim(id) => {
                let sims = &self.status.around.mobile.sims;
                let sim = sims.iter().find(|sim| sim.id == id)?;
                Choice {
                    name: sim.name.clone(),
                    state: mobile_state(sim),
                    is_used: sim.is_used && sims.len() > 1 || sim.link == crate::radios::Link::On,
                }
            }
            Thing::Roaming => Choice {
                name: "Data roaming".into(),
                state: "Use mobile data abroad".into(),
                is_used: false,
            },
            Thing::Check => self.check_choice(&self.form.check, false),
            Thing::Method => {
                let (name, state) = match self.form.method {
                    Method::Usual => ("Usual sign-in", "PEAP or TTLS, with MSCHAPv2"),
                    Method::Plain => ("Sign-in with PAP", "TTLS, tap for the usual one"),
                };
                Choice {
                    name: name.into(),
                    state: state.into(),
                    is_used: false,
                }
            }
            Thing::Certificate(index) => {
                let check = self.checks().into_iter().nth(index)?;
                self.check_choice(&check, check == self.form.check)
            }
            _ => return None,
        };
        Some(choice)
    }

    pub(super) fn choose(&mut self, thing: Thing) -> Vec<Act> {
        match thing {
            Thing::Monitor(pick) => {
                self.status.pick = pick;
                self.open(Page::Home);
            }
            Thing::Speaker(id) => {
                let levels = &mut self.status.levels;
                levels.speaker = Some(id);
                let speaker = levels.speakers.iter().find(|it| it.id == id);
                levels.volume = speaker.map(|it| it.level);
                self.open(Page::Home);
                return vec![Act::Redraw, Act::Change(Change::Sound(id))];
            }
            Thing::Microphone(id) => {
                let levels = &mut self.status.levels;
                levels.microphone = Some(id);
                let microphone = levels.microphones.iter().find(|it| it.id == id);
                levels.input = microphone.map(|it| it.level);
                self.open(Page::Home);
                return vec![Act::Redraw, Act::Change(Change::Sound(id))];
            }
            Thing::Sim(id) => {
                let mut sims = self.status.around.mobile.sims.iter();
                let Some(sim) = sims.find(|sim| sim.id == id).cloned() else {
                    return vec![Act::Redraw];
                };
                if matches!(sim.lock, SimLock::Pin(_)) {
                    self.open(Page::Pin(sim));
                } else if !sim.is_used {
                    return vec![Act::Redraw, Act::Mobile(mobile::Command::Use(id))];
                }
            }
            _ => {}
        }
        vec![Act::Redraw]
    }

    // ---- Networks that check who someone is ----

    /// The ways to check the server of a network.
    fn checks(&self) -> Vec<CheckBy> {
        let files = self.certificates.iter().cloned().map(CheckBy::File);
        let files = [CheckBy::System].into_iter().chain(files);
        files.chain([CheckBy::Nothing]).collect()
    }

    fn check_choice(&self, check: &CheckBy, is_used: bool) -> Choice {
        let (name, state) = match check {
            CheckBy::System => (
                "System certificates".into(),
                "The usual way to check a network",
            ),
            CheckBy::File(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                (tapdraw::tidy(&name), "Certificate from your downloads")
            }
            CheckBy::Nothing => ("No check".into(), "A fake network could get your password"),
        };
        Choice {
            name,
            state: state.into(),
            is_used,
        }
    }

    pub(super) fn tap_account(&mut self, thing: Thing) -> Vec<Act> {
        match (thing, self.page()) {
            (Thing::Check, Page::Account(network)) => {
                self.open(Page::Checks(network));
                return vec![Act::Redraw, Act::Certificates];
            }
            (Thing::Method, _) => {
                self.form.method = match self.form.method {
                    Method::Usual => Method::Plain,
                    Method::Plain => Method::Usual,
                };
            }
            (Thing::Certificate(index), Page::Checks(network)) => {
                if let Some(check) = self.checks().into_iter().nth(index) {
                    self.form.check = check;
                }
                self.open(Page::Account(network));
            }
            _ => {}
        }
        vec![Act::Redraw]
    }

    // ---- Airplane mode ----

    pub(super) fn has_radio(&self) -> bool {
        let around = &self.status.around;
        let radios = [around.wifi.on, around.bluetooth.on, around.mobile.on];
        radios.iter().any(Option::is_some)
    }

    /// Turn off everything that sends, or turn on again what was on before.
    pub(super) fn tap_airplane(&mut self) -> Vec<Act> {
        let around = &mut self.status.around;
        let now = WasOn {
            wifi: around.wifi.on == Some(true),
            bluetooth: around.bluetooth.on == Some(true),
            mobile: around.mobile.on == Some(true),
        };
        let before = self.status.airplane.take();
        self.status.airplane = before.is_none().then_some(now);
        let mut acts = vec![Act::Redraw, Act::Airplane(self.status.airplane)];
        let wanted = |was: fn(&WasOn) -> bool| match &before {
            None => Some(false),
            Some(before) => was(before).then_some(true),
        };
        if let Some(on) = wanted(|was| was.wifi).filter(|_| around.wifi.on.is_some()) {
            around.wifi.on = Some(on);
            acts.push(Act::Wifi(wifi::Command::Turn(on)));
        }
        if let Some(on) = wanted(|was| was.bluetooth).filter(|_| around.bluetooth.on.is_some()) {
            around.bluetooth.on = Some(on);
            acts.push(Act::Bluetooth(bluetooth::Command::Turn(on)));
        }
        if let Some(on) = wanted(|was| was.mobile).filter(|_| around.mobile.on.is_some()) {
            around.mobile.on = Some(on);
            acts.push(Act::Mobile(mobile::Command::Turn(on)));
        }
        acts
    }

    // ---- Power ----

    pub(super) fn next_profile(&mut self) -> Vec<Act> {
        let profiles = self.status.levels.profiles.as_mut();
        let next = profiles.and_then(|profiles| {
            profiles.active = profiles.next();
            profiles.active
        });
        let change = next.map(|profile| Act::Change(Change::Profile(profile)));
        [Act::Redraw].into_iter().chain(change).collect()
    }

    pub(super) fn deeds(&self) -> Vec<Deed> {
        let can = self.status.levels.can;
        let all = [
            (Deed::Lock, self.status.can_session),
            (Deed::Sleep, can.sleep),
            (Deed::LogOut, self.status.can_session),
            (Deed::Reboot, can.reboot),
            (Deed::PowerOff, can.power_off),
        ];
        let all = all.into_iter().filter(|(_, can)| *can);
        all.map(|(deed, _)| deed).collect()
    }
}

/// How it is with a SIM card.
fn mobile_state(sim: &crate::radios::Sim) -> String {
    use crate::radios::Link;
    let what = if sim.is_esim { "eSIM" } else { "SIM" };
    match (sim.lock, sim.link) {
        (SimLock::Pin(_), _) => "Locked, needs its PIN".into(),
        (SimLock::Puk, _) => "Locked, needs its PUK".into(),
        (_, Link::On) => match sim.kind {
            Some(kind) => format!("Connected, {kind}"),
            None => "Connected".into(),
        },
        (_, Link::Joining) => "Connecting".into(),
        (_, Link::Failed | Link::Refused) => "Could not connect".into(),
        _ => what.into(),
    }
}
