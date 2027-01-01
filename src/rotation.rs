//! Turns the picture along with the tablet.
//!
//! iio-sensor-proxy reads the sensor and says which way up the tablet is. Without it, the
//! screen can still be turned by hand or through the display settings.

use smithay::{
    reexports::calloop::channel::{self, Event, Sender},
    utils::{Logical, Point, Size, Transform},
};
use tracing::{info, warn};
use zbus::{
    blocking::{fdo::PropertiesProxy, proxy, Connection, Proxy},
    proxy::CacheProperties,
};

use crate::{
    backend::Backend,
    monitors::{Monitor, MonitorId},
    state::App,
};

const SERVICE: &str = "net.hadess.SensorProxy";
const PATH: &str = "/net/hadess/SensorProxy";

#[derive(Debug)]
pub struct Rotation {
    /// How the picture is turned now.
    current: Transform,
    /// How the panel is built in. Upright for nearly all tablets.
    panel: Transform,
    /// Which way up the sensor says the tablet is.
    sensor: Option<Transform>,
    /// It was turned by hand, or locked, and does not follow the sensor.
    held: bool,
}

impl Default for Rotation {
    fn default() -> Self {
        Self {
            current: Transform::Normal,
            panel: Transform::Normal,
            sensor: None,
            held: false,
        }
    }
}

impl Rotation {
    pub fn current(&self) -> Transform {
        self.current
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    pub fn set_held_transform(&mut self, transform: Transform) {
        self.current = transform;
        self.held = true;
    }

    pub fn restore(&mut self, transform: Transform, held: bool) {
        self.current = transform;
        self.held = held;
    }

    /// How the sensor wants the picture turned. With a keyboard attached, the tablet stands on
    /// its long side, whatever a sensor makes of the bumps on the way. `None` if there is no
    /// sensor, or if it was turned by hand or locked.
    fn wanted(&self, has_keyboard: bool) -> Option<Transform> {
        let sensor = self.sensor.filter(|_| !self.held)?;
        let turn = if has_keyboard {
            Transform::Normal
        } else {
            sensor
        };
        Some(add(self.panel, turn))
    }
}

fn quarter_turns(transform: Transform) -> u16 {
    match transform {
        Transform::_90 => 1,
        Transform::_180 => 2,
        Transform::_270 => 3,
        _ => 0,
    }
}

/// One turn after the other. Neither may be mirrored.
fn add(first: Transform, second: Transform) -> Transform {
    match (quarter_turns(first) + quarter_turns(second)) % 4 {
        1 => Transform::_90,
        2 => Transform::_180,
        3 => Transform::_270,
        _ => Transform::Normal,
    }
}

/// The turn that makes up for a side being up that normally is not.
fn from_side_up(side: &str) -> Option<Transform> {
    match side {
        "normal" => Some(Transform::Normal),
        "left-up" => Some(Transform::_90),
        "bottom-up" => Some(Transform::_180),
        "right-up" => Some(Transform::_270),
        // Lying flat, or not known yet.
        _ => None,
    }
}

/// Start listening to the sensor. Only for tapwm on a real screen.
pub fn watch(app: &App) {
    let (sender, sides) = channel::channel::<String>();
    let source = app
        .loop_handle
        .insert_source(sides, |event, _, app| match event {
            Event::Msg(side) => app.tablet_turned(&side),
            Event::Closed => {}
        });
    if let Err(err) = source {
        warn!(%err, "cannot follow the rotation sensor");
        return;
    }
    // This waits for messages all the time, so it gets a thread.
    std::thread::spawn(move || {
        if let Err(err) = listen(&sender) {
            info!("the screen does not turn by itself: {err}");
        }
    });
}

fn listen(sender: &Sender<String>) -> zbus::Result<()> {
    let bus = Connection::system()?;
    let sensors: Proxy = proxy::Builder::new(&bus)
        .destination(SERVICE)?
        .path(PATH)?
        .interface(SERVICE)?
        .cache_properties(CacheProperties::No)
        .build()?;
    let properties = PropertiesProxy::builder(&bus)
        .destination(SERVICE)?
        .path(PATH)?
        .build()?;
    let changes = properties.receive_properties_changed()?;
    let owners = sensors.receive_owner_changed()?;

    let claim = {
        let (sensors, sender) = (sensors.clone(), sender.clone());
        move || match claim(&sensors) {
            // Fails only while tapwm ends.
            Ok(side) => drop(sender.send(side)),
            Err(err) => info!("no rotation sensor: {err}"),
        }
    };
    claim();
    // The service forgets who asked for the sensor when it restarts.
    std::thread::spawn(move || {
        for owner in owners {
            if owner.is_some() {
                claim();
            }
        }
    });
    for _ in changes {
        if let Ok(side) = sensors.get_property("AccelerometerOrientation") {
            let _ = sender.send(side);
        }
    }
    Ok(())
}

/// Turn the sensor on, and read which side of the tablet is up.
fn claim(sensors: &Proxy) -> zbus::Result<String> {
    sensors.call_method("ClaimAccelerometer", &())?;
    sensors.get_property("AccelerometerOrientation")
}

impl Monitor {
    /// Turn the picture. Returns false if it was that way, or there is no output.
    fn turn(&mut self, transform: Transform) -> bool {
        let Some(output) = &self.output else {
            return false;
        };
        if transform == self.rotation.current {
            return false;
        }
        output.change_current_state(None, Some(transform), None, None);
        self.rotation.current = transform;
        true
    }

    /// Where a touch lands on the screen as it is turned now. `place` says where it is
    /// on the panel itself, given the size of that.
    pub fn from_panel(
        &self,
        place: impl FnOnce(Size<i32, Logical>) -> Point<f64, Logical>,
    ) -> Point<f64, Logical> {
        let turn = self.rotation.current;
        let panel = turn.invert().transform_size(self.output_size());
        turn.transform_point_in(place(panel), &panel.to_f64())
    }
}

impl App {
    /// The panel sits in the tablet with another side up.
    pub fn set_panel_rotation(&mut self, side_up: &str) {
        if let Some(panel) = from_side_up(side_up) {
            let tablet = self.monitors.tablet_mut();
            tablet.rotation.panel = panel;
            let id = tablet.id;
            self.set_rotation(id, panel);
        }
    }

    /// The sensor says that this side of the tablet is up now.
    pub fn tablet_turned(&mut self, side_up: &str) {
        if let Some(turn) = from_side_up(side_up) {
            self.monitors.tablet_mut().rotation.sensor = Some(turn);
            self.follow_tablet();
        }
    }

    /// Turn the screen to match the tablet.
    pub fn follow_tablet(&mut self) {
        if !self.settings.config.auto_rotate {
            return;
        }
        let has_keyboard = self.keyboards.is_attached();
        let tablet = self.monitors.tablet();
        if !tablet.enabled {
            return;
        }
        if let Some(turn) = tablet.rotation.wanted(has_keyboard) {
            self.set_rotation(tablet.id, turn);
        }
    }

    /// Turn the screen in use a quarter to the right by hand. It then stays that way.
    pub fn rotate_right(&mut self) {
        if self.can_rotate() {
            let monitor = self.monitors.in_use_mut();
            monitor.rotation.held = true;
            let id = monitor.id;
            let turn = add(monitor.rotation.current, Transform::_270);
            self.set_rotation(id, turn);
        }
    }

    pub fn toggle_rotation_lock(&mut self) {
        let rotation = &mut self.monitors.tablet_mut().rotation;
        rotation.held = !rotation.held;
        let event = if rotation.held {
            "Rotation locked"
        } else {
            "Rotation unlocked"
        };
        self.report(event);
        self.follow_tablet();
    }

    pub fn is_rotation_locked(&self) -> bool {
        self.monitors.tablet().rotation.held
    }

    /// In a window, turning is up to the desktop around it.
    pub fn can_rotate(&self) -> bool {
        !matches!(self.backend, Some(Backend::Winit(_)))
    }

    fn set_rotation(&mut self, id: MonitorId, transform: Transform) {
        if !self.can_rotate() {
            return;
        }
        let monitor = self.monitors.get_mut(id);
        if !monitor.is_some_and(|monitor| monitor.enabled && monitor.turn(transform)) {
            return;
        }
        // What the fingers or a pen were doing makes no sense any more.
        if id == self.monitors.tablet().id {
            self.touch_cancelled();
            self.pen_left(self.now());
        }
        self.output_resized(id);
        self.report(&format!(
            "Screen turned to {}°",
            90 * quarter_turns(transform)
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_add_up() {
        let all = ["normal", "left-up", "bottom-up", "right-up"].map(|s| from_side_up(s).unwrap());
        for turn in all {
            assert_eq!(add(Transform::Normal, turn), turn);
            assert_eq!(add(turn, turn.invert()), Transform::Normal);
        }
        assert_eq!(add(Transform::_90, Transform::_180), Transform::_270);
        assert_eq!(from_side_up("undefined"), None);
    }
}
