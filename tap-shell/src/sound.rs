//! What plays and records sound, through PipeWire or PulseAudio.
//!
//! One connection does everything, in a thread of its own that sleeps until the server or the
//! panel has something to say. Events only name what changed, so its state is asked for then.

use std::{
    borrow::Cow,
    cell::RefCell,
    error::Error,
    os::fd::{AsFd, AsRawFd, BorrowedFd},
    rc::Rc,
};

use libpulse_binding::{
    callbacks::ListResult,
    context::{
        introspect::{ServerInfo, SinkInfo, SourceInfo},
        subscribe::{Facility, InterestMaskSet, Operation},
        Context, FlagSet, State,
    },
    def::PortAvailable,
    mainloop::{
        api::Mainloop as _,
        events::io::FlagSet as Readiness,
        standard::{IterateResult, Mainloop},
    },
    volume::{ChannelVolumes, Volume},
};

use crate::bus::{self, Inbox, Outbox};

/// The server makes this up while there is nothing to play sound.
const NOTHING: &str = "auto_null";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Output,
    Input,
}

/// A sink or a source.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Device {
    pub index: u32,
    pub name: String,
    pub title: String,
    pub volume: ChannelVolumes,
    pub is_muted: bool,
    /// Nothing is in its socket.
    pub is_unplugged: bool,
}

impl Device {
    /// From 0 to 1. Louder than that distorts.
    pub fn level(&self) -> f64 {
        if self.is_muted {
            return 0.0;
        }
        (f64::from(self.volume.max().0) / f64::from(Volume::NORMAL.0)).min(1.0)
    }

    /// Keeps the balance between the channels.
    fn set_level(&mut self, level: f64) {
        let loudest = level.clamp(0.0, 1.0) * f64::from(Volume::NORMAL.0);
        self.volume.scale(Volume(loudest.round() as u32));
        self.is_muted = false;
    }
}

/// All outputs, or all inputs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Devices {
    pub all: Vec<Device>,
    /// The name of the one in use.
    pub active: String,
}

impl Devices {
    pub fn active(&self) -> Option<&Device> {
        self.all.iter().find(|device| device.name == self.active)
    }

    pub fn active_mut(&mut self) -> Option<&mut Device> {
        let active = &self.active;
        self.all.iter_mut().find(|device| device.name == *active)
    }

    /// What there is to choose from.
    pub fn choices(&self) -> impl Iterator<Item = &Device> {
        let is_choice = |device: &&Device| !device.is_unplugged || device.name == self.active;
        self.all.iter().filter(is_choice)
    }

    fn put(&mut self, device: Device) {
        match self.all.iter_mut().find(|old| old.index == device.index) {
            Some(old) => *old = device,
            None => self.all.push(device),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sound {
    pub outputs: Devices,
    pub inputs: Devices,
}

impl Sound {
    pub fn of(&self, kind: Kind) -> &Devices {
        match kind {
            Kind::Output => &self.outputs,
            Kind::Input => &self.inputs,
        }
    }

    pub fn of_mut(&mut self, kind: Kind) -> &mut Devices {
        match kind {
            Kind::Output => &mut self.outputs,
            Kind::Input => &mut self.inputs,
        }
    }

    /// How it will be after this change.
    pub fn apply(&mut self, change: Change) {
        let devices = self.of_mut(change.kind);
        match change.what {
            What::Level(level) => {
                if let Some(device) = devices.active_mut() {
                    device.set_level(level);
                }
            }
            What::Mute(is_muted) => {
                if let Some(device) = devices.active_mut() {
                    device.is_muted = is_muted;
                }
            }
            What::Use(index) => {
                if let Some(device) = devices.all.iter().find(|device| device.index == index) {
                    devices.active = device.name.clone();
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Change {
    pub kind: Kind,
    pub what: What,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum What {
    /// From 0 to 1, for the device in use. This also unmutes it.
    Level(f64),
    Mute(bool),
    /// Use the device with this index.
    Use(u32),
}

/// It ends when this is dropped, after all changes are done.
pub struct Service {
    /// `None` is the end.
    changes: Outbox<Option<Change>>,
    inbox: Inbox<Sound>,
}

impl Service {
    pub fn start() -> Result<Self, Box<dyn Error>> {
        let (changes, for_all) = bus::channel()?;
        let (outbox, inbox) = bus::channel()?;
        std::thread::Builder::new()
            .name("sound".into())
            .spawn(move || {
                if run(&for_all, &outbox).is_none() {
                    // Without a server, there is nothing to control.
                    outbox.send(Sound::default());
                }
            })?;
        Ok(Self { changes, inbox })
    }

    pub fn change(&self, change: Change) {
        self.changes.send(Some(change));
    }

    /// The state, if it is not the same as at the last call.
    pub fn update(&self) -> Option<Sound> {
        self.inbox.updates().pop()
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.changes.send(None);
    }
}

/// Readable when there is something new.
impl AsFd for Service {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.inbox.as_fd()
    }
}

/// What the server said so far.
#[derive(Default)]
struct Known {
    sound: Sound,
    /// All of it is known, and not only a part.
    is_whole: bool,
    /// The last state that the panel got.
    told: Option<Sound>,
    /// What to ask about next.
    events: Vec<(Facility, Operation, u32)>,
    /// How many changes the server has not confirmed yet.
    unconfirmed: usize,
}

type Shared = Rc<RefCell<Known>>;

/// Returns `None` if the connection fails.
fn run(changes: &Inbox<Option<Change>>, outbox: &Outbox<Sound>) -> Option<()> {
    let mut mainloop = Mainloop::new()?;
    // This only has to wake the loop, which looks for changes each time.
    let fd = changes.as_fd().as_raw_fd();
    let _wake = mainloop.new_io_event(fd, Readiness::INPUT, Box::new(|_, _, _| {}))?;
    let mut context = Context::new(&mainloop, "tap-shell")?;
    context.connect(None, FlagSet::NOAUTOSPAWN, None).ok()?;
    let known = Shared::default();
    let mut has_begun = false;
    let mut is_ending = false;
    let mut waiting = Vec::new();
    loop {
        // Sleeps until something happens.
        let IterateResult::Success(_) = mainloop.iterate(true) else {
            return None;
        };
        for change in changes.updates() {
            is_ending |= change.is_none();
            waiting.extend(change);
        }
        match context.get_state() {
            State::Ready if !has_begun => {
                has_begun = true;
                begin(&mut context, &known);
            }
            State::Failed | State::Terminated => return None,
            _ => {}
        }
        // Before that, nobody knows which device a change is for.
        if known.borrow().is_whole {
            for change in last_of_each(waiting.drain(..)) {
                make(&mut context, &known, change);
            }
            ask(&context, &known);
            tell(&known, outbox);
        }
        if is_ending && waiting.is_empty() && known.borrow().unconfirmed == 0 {
            return Some(());
        }
    }
}

/// Only the last position of a finger counts.
fn last_of_each(changes: impl Iterator<Item = Change>) -> Vec<Change> {
    let mut all: Vec<Change> = Vec::new();
    for change in changes {
        let is_same = |old: &Change| {
            let is_level = |change: &Change| matches!(change.what, What::Level(_));
            old.kind == change.kind && is_level(old) && is_level(&change)
        };
        if all.last().is_some_and(is_same) {
            all.pop();
        }
        all.push(change);
    }
    all
}

/// Ask for everything once, and for events from now on.
fn begin(context: &mut Context, known: &Shared) {
    let events = Rc::clone(known);
    context.set_subscribe_callback(Some(Box::new(move |facility, operation, index| {
        if let (Some(facility), Some(operation)) = (facility, operation) {
            let event = (facility, operation, index);
            let events = &mut events.borrow_mut().events;
            if !events.contains(&event) {
                events.push(event);
            }
        }
    })));
    let all = InterestMaskSet::SINK | InterestMaskSet::SOURCE | InterestMaskSet::SERVER;
    context.subscribe(all, |_| {});

    let server = context.introspect();
    server.get_server_info(on_server(known));
    server.get_sink_info_list(on_sink(known));
    // The answers come in the same order, so this is the last one.
    let mut on_source = on_source(known);
    let known = Rc::clone(known);
    server.get_source_info_list(move |source| {
        let is_last = !matches!(source, ListResult::Item(_));
        on_source(source);
        known.borrow_mut().is_whole |= is_last;
    });
}

/// Ask for the state of whatever had an event.
fn ask(context: &Context, known: &Shared) {
    let events = std::mem::take(&mut known.borrow_mut().events);
    let server = context.introspect();
    for (facility, operation, index) in events {
        let kind = match facility {
            Facility::Sink => Kind::Output,
            Facility::Source => Kind::Input,
            _ => {
                server.get_server_info(on_server(known));
                continue;
            }
        };
        if operation == Operation::Removed {
            let devices = &mut known.borrow_mut().sound;
            let is_left = |device: &Device| device.index != index;
            devices.of_mut(kind).all.retain(is_left);
            continue;
        }
        match kind {
            Kind::Output => drop(server.get_sink_info_by_index(index, on_sink(known))),
            Kind::Input => drop(server.get_source_info_by_index(index, on_source(known))),
        }
    }
}

/// Many events are about something else, so only a state that differs from the last one counts.
fn tell(known: &Shared, outbox: &Outbox<Sound>) {
    let known = &mut *known.borrow_mut();
    if known.is_whole && known.told.as_ref() != Some(&known.sound) {
        known.told = Some(known.sound.clone());
        outbox.send(known.sound.clone());
    }
}

fn make(context: &mut Context, known: &Shared, change: Change) {
    let old = known.borrow().sound.clone();
    let mut new = old.clone();
    new.apply(change);
    let Some(device) = new.of(change.kind).active() else {
        return;
    };
    // The panel already shows the change, so it has to hear if nothing came of it.
    let on_done = || {
        let known = Rc::clone(known);
        known.borrow_mut().unconfirmed += 1;
        move |is_done: bool| {
            let known = &mut *known.borrow_mut();
            known.unconfirmed -= 1;
            if !is_done {
                eprintln!("tap-shell: could not change the sound");
                known.told = None;
            }
        }
    };
    if let What::Use(_) = change.what {
        match change.kind {
            Kind::Output => drop(context.set_default_sink(&device.name, on_done())),
            Kind::Input => drop(context.set_default_source(&device.name, on_done())),
        }
        return;
    }
    let was = old.of(change.kind).active();
    let (index, volume, is_muted) = (device.index, &device.volume, device.is_muted);
    let mut server = context.introspect();
    if let What::Level(_) = change.what {
        let on_done = Some(Box::new(on_done()) as Box<dyn FnMut(bool)>);
        match change.kind {
            Kind::Output => drop(server.set_sink_volume_by_index(index, volume, on_done)),
            Kind::Input => drop(server.set_source_volume_by_index(index, volume, on_done)),
        }
    }
    if was.is_none_or(|was| was.is_muted != is_muted) {
        let on_done = Some(Box::new(on_done()) as Box<dyn FnMut(bool)>);
        match change.kind {
            Kind::Output => drop(server.set_sink_mute_by_index(index, is_muted, on_done)),
            Kind::Input => drop(server.set_source_mute_by_index(index, is_muted, on_done)),
        }
    }
}

fn on_server(known: &Shared) -> impl FnMut(&ServerInfo<'_>) + 'static {
    let known = Rc::clone(known);
    move |server| {
        let sound = &mut known.borrow_mut().sound;
        let name = |name: &Option<Cow<str>>| name.as_deref().unwrap_or_default().to_owned();
        sound.outputs.active = name(&server.default_sink_name);
        sound.inputs.active = name(&server.default_source_name);
    }
}

fn on_sink(known: &Shared) -> impl FnMut(ListResult<&SinkInfo<'_>>) + 'static {
    let known = Rc::clone(known);
    move |sink| {
        let ListResult::Item(sink) = sink else { return };
        let name = sink.name.as_deref().unwrap_or_default();
        if name == NOTHING {
            return;
        }
        let port = sink.active_port.as_ref();
        known.borrow_mut().sound.outputs.put(Device {
            index: sink.index,
            name: name.to_owned(),
            title: tapdraw::tidy(sink.description.as_deref().unwrap_or(name)),
            volume: sink.volume,
            is_muted: sink.mute,
            is_unplugged: port.is_some_and(|port| port.available == PortAvailable::No),
        });
    }
}

fn on_source(known: &Shared) -> impl FnMut(ListResult<&SourceInfo<'_>>) + 'static {
    let known = Rc::clone(known);
    move |source| {
        let ListResult::Item(source) = source else {
            return;
        };
        // Each output has a source as well, for recording what it plays.
        if source.monitor_of_sink.is_some() {
            return;
        }
        let name = source.name.as_deref().unwrap_or_default();
        let port = source.active_port.as_ref();
        known.borrow_mut().sound.inputs.put(Device {
            index: source.index,
            name: name.to_owned(),
            title: tapdraw::tidy(source.description.as_deref().unwrap_or(name)),
            volume: source.volume,
            is_muted: source.mute,
            is_unplugged: port.is_some_and(|port| port.available == PortAvailable::No),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(index: u32) -> Device {
        let mut volume = ChannelVolumes::default();
        volume.set(2, Volume(Volume::NORMAL.0 / 2));
        Device {
            index,
            name: format!("device {index}"),
            volume,
            ..Device::default()
        }
    }

    fn sound() -> Sound {
        let mut sound = Sound::default();
        sound.outputs.all = (0..3).map(device).collect();
        sound.outputs.active = "device 1".into();
        sound
    }

    fn output(what: What) -> Change {
        let kind = Kind::Output;
        Change { kind, what }
    }

    #[test]
    fn changes_are_for_the_device_in_use() {
        let mut sound = sound();
        let level = |sound: &Sound| sound.outputs.active().unwrap().level();
        assert_eq!(level(&sound), 0.5);
        sound.apply(output(What::Mute(true)));
        assert_eq!(level(&sound), 0.0);
        sound.apply(output(What::Mute(false)));
        assert_eq!(level(&sound), 0.5);
        sound.apply(output(What::Mute(true)));
        sound.apply(output(What::Level(2.0)));
        assert_eq!(level(&sound), 1.0);
        sound.apply(output(What::Use(2)));
        assert_eq!(
            (sound.outputs.active.as_str(), level(&sound)),
            ("device 2", 0.5)
        );
        sound.apply(output(What::Use(9)));
        assert_eq!(sound.outputs.active, "device 2");
    }

    #[test]
    fn the_balance_stays() {
        let mut device = device(0);
        device.volume.get_mut()[1] = Volume(Volume::NORMAL.0 / 4);
        device.set_level(1.0);
        let half = Volume(Volume::NORMAL.0 / 2);
        assert_eq!(device.volume.get(), [Volume::NORMAL, half]);
    }

    #[test]
    fn unplugged_devices_are_no_choice_unless_in_use() {
        let mut sound = sound();
        for device in &mut sound.outputs.all[1..] {
            device.is_unplugged = true;
        }
        let choices: Vec<_> = sound.outputs.choices().map(|it| it.index).collect();
        assert_eq!(choices, [0, 1]);
    }

    #[test]
    fn only_the_same_state_is_not_told_again() {
        let (outbox, inbox) = bus::channel().unwrap();
        let known = Shared::default();
        known.borrow_mut().sound = sound();
        tell(&known, &outbox);
        assert_eq!(inbox.updates(), []);
        known.borrow_mut().is_whole = true;
        for _ in 0..2 {
            tell(&known, &outbox);
        }
        assert_eq!(inbox.updates(), [sound()]);
        known.borrow_mut().sound.outputs.all[1].is_muted = true;
        tell(&known, &outbox);
        assert_eq!(inbox.updates().len(), 1);
    }

    #[test]
    fn a_slide_only_counts_where_it_is_now() {
        let level = |level| output(What::Level(level));
        let mute = output(What::Mute(true));
        let changes = [level(0.1), level(0.2), mute, level(0.3), level(0.4)];
        let left = last_of_each(changes.into_iter());
        assert_eq!(left, [level(0.2), mute, level(0.4)]);
    }
}
