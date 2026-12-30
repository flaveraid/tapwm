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

use crate::{backend::Backend, state::App};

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

impl App {
    /// The panel sits in the tablet with another side up.
    pub fn set_panel_rotation(&mut self, side_up: &str) {
        if let Some(panel) = from_side_up(side_up) {
            self.on(self.tablet, |app| {
                app.monitor.rotation.panel = panel;
                app.set_rotation(panel);
            });
        }
    }

    /// The sensor says that this side of the tablet is up now.
    pub fn tablet_turned(&mut self, side_up: &str) {
        if let Some(turn) = from_side_up(side_up) {
            self.on(self.tablet, |app| app.monitor.rotation.sensor = Some(turn));
            self.follow_tablet();
        }
    }

    /// Turn the screen to match the tablet. With a keyboard attached, the tablet
    /// stands on its long side, whatever a sensor makes of the bumps on the way.
    pub fn follow_tablet(&mut self) {
        self.on(self.tablet, Self::follow_sensor);
    }

    fn follow_sensor(&mut self) {
        let Some(sensor) = self.monitor.rotation.sensor else {
            return;
        };
        if self.monitor.rotation.held || !self.config.auto_rotate {
            return;
        }
        let turn = if self.keyboards.is_attached() {
            Transform::Normal
        } else {
            sensor
        };
        self.set_rotation(add(self.monitor.rotation.panel, turn));
    }

    /// Turn the screen by hand. It then stays that way.
    pub fn rotate_and_hold(&mut self, transform: Transform) {
        self.monitor.rotation.held = true;
        self.set_rotation(transform);
    }

    /// Turn the screen a quarter to the right.
    pub fn rotate_right(&mut self) {
        if self.can_rotate() {
            self.rotate_and_hold(add(self.monitor.rotation.current, Transform::_270));
        }
    }

    pub fn toggle_rotation_lock(&mut self) {
        self.on(self.tablet, |app| {
            app.monitor.rotation.held = !app.monitor.rotation.held;
            app.report(if app.monitor.rotation.held {
                "Rotation locked"
            } else {
                "Rotation unlocked"
            });
        });
        self.follow_tablet();
    }

    pub fn is_rotation_locked(&mut self) -> bool {
        let held = self.on(self.tablet, |app| app.monitor.rotation.held);
        held.unwrap_or_default()
    }

    /// In a window, turning is up to the desktop around it.
    pub fn can_rotate(&self) -> bool {
        !matches!(self.backend, Some(Backend::Winit(_)))
    }

    fn set_rotation(&mut self, transform: Transform) {
        let Some(output) = &self.monitor.output else {
            return;
        };
        if transform == self.monitor.rotation.current || !self.can_rotate() {
            return;
        }
        let output = output.clone();
        output.change_current_state(None, Some(transform), None, None);
        self.monitor.rotation.current = transform;
        // What the fingers were doing makes no sense any more.
        if self.monitor.id == self.tablet {
            self.touch_cancelled();
        }
        self.output_resized();
        self.report(&format!(
            "Screen turned to {}°",
            90 * quarter_turns(transform)
        ));
    }

    /// Where a touch lands on the screen as it is turned now. `place` says where it is
    /// on the panel itself, given the size of that.
    pub fn from_panel(
        &self,
        place: impl FnOnce(Size<i32, Logical>) -> Point<f64, Logical>,
    ) -> Point<f64, Logical> {
        let turn = self.monitor.rotation.current;
        let panel = turn.invert().transform_size(self.output_size());
        turn.transform_point_in(place(panel), &panel.to_f64())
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
