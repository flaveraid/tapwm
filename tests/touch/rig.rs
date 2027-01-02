//! Headless compositor harness and shared test helpers.

use std::{
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use smithay::{
    backend::input::{ButtonState, TouchSlot},
    input::pointer::{GesturePinchUpdateEvent, RelativeMotionEvent},
    reexports::calloop::EventLoop,
};
use tapwm::{
    backend::{self, Backend},
    config::{Command, Config},
    input::Shortcut,
    monitors::MonitorId,
    overview_buttons::{Button, Shown},
    shortcuts::Target,
    App, Options,
};
use wayland_client::Connection;

use super::{
    client::{Client, Dialog, Kind},
    pretend, BLUE, GREEN, HEIGHT, RED, WIDTH,
};

pub(super) fn runtime_dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap().keep();
        std::env::set_var("XDG_RUNTIME_DIR", &dir);
        dir
    })
    .clone()
}

/// Unlike the tablet's screen, so that they cannot be mixed up.
pub(super) const MONITOR: (i32, i32) = (900, 300);

pub(super) struct Rig {
    pub(super) event_loop: EventLoop<'static, App>,
    pub(super) app: App,
    pub(super) time: Duration,
}

impl Rig {
    pub(super) fn new(scale: i32) -> Self {
        runtime_dir();
        let event_loop = EventLoop::try_new().unwrap();
        let options = Options {
            scale: Some(scale),
            ..Options::default()
        };
        let mut app = App::new(&event_loop, options).unwrap();
        backend::headless::init(&mut app, (WIDTH, HEIGHT)).unwrap();
        // The tests say which lock program they want.
        app.lock.fallback.clear();
        Self {
            event_loop,
            app,
            time: Duration::from_secs(1),
        }
    }

    pub(super) fn step(&mut self) {
        self.event_loop
            .dispatch(Duration::from_millis(5), &mut self.app)
            .unwrap();
        self.app.after_dispatch();
    }

    /// Run until `done` holds, or fail after a few seconds.
    pub(super) fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for: {what}");
            self.step();
        }
    }

    /// Let programs end their animations, however long these take here.
    pub(super) fn until_still(&mut self) {
        let mut last = (Instant::now(), self.pixels());
        self.until("a still picture", |rig| {
            let now = rig.pixels();
            if now != last.1 {
                last = (Instant::now(), now);
            }
            last.0.elapsed() > Duration::from_millis(200)
        });
    }

    /// Whether the next frame of the screen in use will differ even if nothing else happens.
    pub(super) fn is_moving(&self) -> bool {
        self.app.is_moving(self.app.monitors.in_use())
    }

    pub(super) fn move_focus(&mut self, step: isize) {
        let now = self.app.now();
        self.app.monitors.in_use_mut().move_focus(step, now);
    }

    /// Give clients time to receive anything already sent, and let animations end.
    pub(super) fn settle(&mut self) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(100) || self.is_moving() {
            assert!(start.elapsed() < Duration::from_secs(5), "it never settles");
            self.step();
        }
    }

    /// Use these settings for animations. All that are left out are off.
    pub(super) fn animate(&mut self, settings: &str) {
        use std::fmt::Write;
        let mut text = String::new();
        for name in [
            "slide",
            "split",
            "window-open",
            "window-close",
            "overview",
            "panel-open",
            "panel-close",
            "on-screen-keyboard",
        ] {
            let table = format!("[animations.{name}]");
            match settings.split_once(&table) {
                Some((_, rest)) => {
                    let own = rest.split('[').next().unwrap();
                    writeln!(text, "{table}\n{own}").unwrap();
                }
                None => writeln!(text, "{table}\nenabled = false").unwrap(),
            }
        }
        let (config, problems) = Config::parse(&text);
        assert_eq!(problems, Vec::<String>::new());
        self.app.settings.config.animations = config.animations;
        self.app
            .monitors
            .in_use_mut()
            .set_timings(&self.app.settings.config.animations);
    }

    pub(super) fn open(&mut self, color: u32) -> Client {
        let client = Client::start(&self.app, color);
        self.until("window to fill the screen", |rig| {
            rig.colors() == [color] && !rig.app.monitors.in_use().strip.is_moving()
        });
        client
    }

    /// Distinct colours along the middle row, left to right.
    pub(super) fn colors(&mut self) -> Vec<u32> {
        let mut row = self.row();
        row.dedup();
        row
    }

    pub(super) fn color_at(&mut self, x: i32, y: i32) -> u32 {
        self.row_at(y)[x as usize]
    }

    pub(super) fn row(&mut self) -> Vec<u32> {
        self.row_at(HEIGHT / 2)
    }

    /// Whether every pixel has this colour.
    pub(super) fn all(&mut self, color: u32) -> bool {
        self.pixels().iter().all(|c| *c == color)
    }

    pub(super) fn row_at(&mut self, y: i32) -> Vec<u32> {
        let start = (y * WIDTH) as usize;
        self.pixels()[start..start + WIDTH as usize].to_vec()
    }

    /// The whole screen of the tablet, row by row.
    pub(super) fn pixels(&mut self) -> Vec<u32> {
        self.pixels_of(self.app.monitors.tablet().id)
    }

    pub(super) fn pixels_of(&mut self, monitor: MonitorId) -> Vec<u32> {
        let Some(Backend::Headless(screen)) = &mut self.app.backend else {
            panic!("not headless");
        };
        let pixels = screen.pixels(monitor).unwrap();
        pixels
            .chunks_exact(4)
            .map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0]))
            .collect()
    }

    pub(super) fn down(&mut self, finger: u32, x: f64, y: f64) {
        self.app.touch_down(slot(finger), (x, y).into(), self.time);
        self.frame();
    }

    pub(super) fn motion(&mut self, finger: u32, x: f64, y: f64) {
        self.app
            .touch_motion(slot(finger), (x, y).into(), self.time);
        self.frame();
    }

    pub(super) fn up(&mut self, finger: u32) {
        self.app.touch_up(slot(finger), self.time);
        self.frame();
    }

    pub(super) fn frame(&mut self) {
        self.app.touch_frame();
        self.time += Duration::from_millis(3);
        self.step();
    }

    pub(super) fn command(&mut self, command: Command) {
        self.app.run_shortcut(Shortcut::Command(command));
    }

    /// Put three fingers down and slide them by `dx`, leaving them there.
    pub(super) fn three_finger_drag(&mut self, dx: f64) {
        for i in 0..3 {
            self.down(i, 250.0 + 50.0 * f64::from(i), 200.0);
        }
        for step in 1..=20 {
            for i in 0..3 {
                let x = 250.0 + 50.0 * f64::from(i) + dx * f64::from(step) / 20.0;
                self.motion(i, x, 200.0);
            }
        }
    }

    pub(super) fn three_finger_swipe_up(&mut self) {
        for i in 0..3 {
            self.down(i, 250.0 + 50.0 * f64::from(i), 300.0);
        }
        for step in 1..=10 {
            for i in 0..3 {
                let y = 300.0 - 20.0 * f64::from(step);
                self.motion(i, 250.0 + 50.0 * f64::from(i), y);
            }
        }
        self.lift();
    }

    /// Swipe with this many fingers from near the middle of the screen.
    pub(super) fn swipe(&mut self, fingers: u32, (dx, dy): (f64, f64)) {
        let place = |i: u32, part: f64| {
            let x = 225.0 + 50.0 * f64::from(i) + dx * part;
            (x, 200.0 - dy / 2.0 + dy * part)
        };
        for i in 0..fingers {
            let (x, y) = place(i, 0.0);
            self.down(i, x, y);
        }
        for step in 1..=10 {
            for i in 0..fingers {
                let (x, y) = place(i, f64::from(step) / 10.0);
                self.motion(i, x, y);
            }
        }
        for i in 0..fingers {
            self.up(i);
        }
    }

    pub(super) fn lift(&mut self) {
        for i in 0..3 {
            self.up(i);
        }
    }

    /// Plug in a monitor, which goes to the right of the tablet.
    pub(super) fn plug(&mut self, name: &str) -> MonitorId {
        backend::headless::connect(&mut self.app, name, MONITOR).unwrap()
    }

    /// Distinct colours along the middle row of a monitor, left to right.
    pub(super) fn colors_of(&mut self, monitor: MonitorId) -> Vec<u32> {
        let start = (MONITOR.1 / 2 * MONITOR.0) as usize;
        let mut row = self.pixels_of(monitor)[start..start + MONITOR.0 as usize].to_vec();
        row.dedup();
        row
    }

    pub(super) fn mouse_by(&mut self, x: f64, y: f64) {
        self.app.move_pointer(&RelativeMotionEvent {
            delta: (x, y).into(),
            delta_unaccel: (x, y).into(),
            utime: 0,
        });
        self.step();
    }

    /// Move the mouse to a place, counted from the corner of the tablet's screen.
    pub(super) fn mouse_to(&mut self, x: f64, y: f64) {
        let way = smithay::utils::Point::from((x, y)) - self.app.input.pointer.current_location();
        for _ in 0..10 {
            self.mouse_by(way.x / 10.0, way.y / 10.0);
        }
    }

    pub(super) fn mouse_button(&mut self, state: ButtonState) {
        self.button(0x110, state);
    }

    pub(super) fn button(&mut self, button: u32, state: ButtonState) {
        self.app.pointer_button(button, state, 0);
        self.step();
    }

    pub(super) fn tap(&mut self, (x, y): (f64, f64)) {
        self.down(0, x, y);
        self.up(0);
    }

    pub(super) fn wait(&mut self, time: Duration) {
        let start = Instant::now();
        while start.elapsed() < time {
            self.step();
        }
    }

    pub(super) fn open_app_and_terminal(&mut self, dir: &Path) -> (Client, Client) {
        let apps = dir.join("applications");
        std::fs::create_dir(&apps).unwrap();
        let entry = "[Desktop Entry]\nName=Term\nCategories=System;TerminalEmulator;\n";
        std::fs::write(apps.join("org.example.Term.desktop"), entry).unwrap();
        self.app.shortcuts.terminals.library = tapdraw::Library::of(vec![dir.into()]);
        let app = self.open(RED);
        let terminal = Client::start_as(&self.app, GREEN, Kind::Of("org.example.Term"));
        self.until("the terminal", |_| terminal.focused());
        self.until("what it is", |rig| {
            matches!(
                rig.app.shortcuts.target,
                Target::App {
                    is_terminal: true,
                    ..
                }
            )
        });
        (app, terminal)
    }

    pub(super) fn press_power_button(&mut self) {
        self.app.power_button(true);
        self.app.power_button(false);
        self.settle();
    }
}

pub(super) fn slot(finger: u32) -> TouchSlot {
    Some(finger).into()
}

/// Run the real tapboard, 200 pixels high.
pub(super) fn start_tapboard(rig: &mut Rig) -> tapboard::config::Config {
    start_tapboard_watching(rig, None)
}

pub(super) fn start_tapboard_watching(
    rig: &mut Rig,
    watch: Option<tapboard::config::Watch>,
) -> tapboard::config::Config {
    let before = rig.app.monitors.in_use().usable.size.h;
    let config = tapboard::config::Config {
        height: 200,
        theme: tapboard::config::Theme::Dark,
        ..Default::default()
    };
    let stream = UnixStream::connect(runtime_dir().join(&rig.app.socket_name)).unwrap();
    let for_thread = config.clone();
    std::thread::spawn(move || {
        let connection = Connection::from_socket(stream).unwrap();
        // It ends with an error when the test does.
        let _ = tapboard::run(&connection, for_thread, watch);
    });
    rig.until("tapboard", |rig| {
        rig.app.monitors.in_use_mut().usable.size.h == before - 200
    });
    rig.until("tapboard to draw", shows_tapboard);
    config
}

/// Whether its dark background is at the bottom of the screen.
pub(super) fn shows_tapboard(rig: &mut Rig) -> bool {
    let [blue, green, red, _] = tapboard::config::Config::default().colors.background();
    rig.color_at(300, 398) == u32::from_be_bytes([0, red, green, blue])
}

/// Where a key is on the screen.
pub(super) fn key(config: &tapboard::config::Config, name: &str) -> (f64, f64) {
    let key = config.layouts[0].letters.find(name).unwrap();
    let size = tapboard::layout::Size {
        width: f64::from(WIDTH),
        height: 200.0,
        side_margin: f64::from(config.side_margin),
        half: f64::from(config.split_width),
    };
    let (x, y) = key.area(size).center();
    (x, y + f64::from(HEIGHT) - 200.0)
}

pub(super) fn lock(rig: &mut Rig) -> Client {
    let locker = Client::start_as(&rig.app, BLUE, Kind::Locker);
    rig.until("the lock", |_| locker.events() == ["locked"]);
    locker
}

pub(super) fn unlock(client: &Client) {
    client.log.lock().unwrap().unlock = true;
}

/// The setting for it.
pub(super) fn own_tapboard() -> String {
    let tests = std::env::current_exe().unwrap();
    let tests = tests.display();
    format!("on-screen-keyboard = '{tests} --ignored --exact tapboard_as_a_program'")
}

/// Wait for a button in the overview, and tap it. With a wide font, some of one beside the screen
/// can show as well, so this takes one whose middle does.
pub(super) fn tap_button(rig: &mut Rig, wanted: Button) {
    let middle = |shown: &Shown| shown.place.loc + shown.place.size.downscale(2.0).to_point();
    let mut place = None;
    rig.until("the button", |rig| {
        let shown = rig
            .app
            .monitors
            .in_use()
            .overview_buttons(&rig.app.settings.config.overview, &rig.app.labels)
            .into_iter();
        let mut places = shown
            .filter(|shown| shown.button == wanted && shown.clip.contains(middle(shown)))
            .map(|shown| (shown.place, middle(&shown)));
        place = places.next();
        place.is_some() && !rig.app.monitors.in_use().overview.is_moving()
    });
    let (place, middle) = place.unwrap();
    // It is there to see, in the color of the frame.
    let edge = (middle.x as i32, place.loc.y as i32 + 3);
    rig.until("its picture", |rig| {
        rig.color_at(edge.0, edge.1) == 0xe5e5e5
    });
    rig.tap((middle.x, middle.y));
    rig.settle();
}

pub(super) fn keys(client: &Client) -> Vec<String> {
    client.log.lock().unwrap().keys.clone()
}

/// How much of each colour there is in a pixel, from 0 to 100.
pub(super) fn mix(pixel: u32) -> [u32; 3] {
    [pixel >> 16, pixel >> 8, pixel].map(|part| (part & 0xff) * 100 / 0xff)
}

/// Open a dialog and wait until it is in the middle of the screen.
/// A pinch on a touchpad that got this large, and moved and turned a little.
pub(super) fn zoomed(scale: f64) -> GesturePinchUpdateEvent {
    GesturePinchUpdateEvent {
        time: 0,
        delta: (1.0, 2.0).into(),
        scale,
        rotation: 10.0,
    }
}

pub(super) fn open_dialog(rig: &mut Rig, color: u32, kind: Dialog) -> Client {
    let dialog = Client::start_as(&rig.app, color, Kind::Dialog(kind));
    rig.until("the dialog", |rig| {
        rig.color_at(300, 200) == color && dialog.focused() && !rig.is_moving()
    });
    dialog
}

/// The columns from the first to the last pixel of a colour, and the rows. All are -1 if it
/// is not there.
pub(super) fn place_of(rig: &mut Rig, color: u32) -> [i32; 4] {
    let pixels = rig.pixels();
    let at = pixels.iter().enumerate().filter(|(_, c)| **c == color);
    let at: Vec<_> = at
        .map(|(i, _)| (i as i32 % WIDTH, i as i32 / WIDTH))
        .collect();
    [
        at.iter().map(|p| p.0).min().unwrap_or(-1),
        at.iter().map(|p| p.0).max().unwrap_or(-1),
        at.iter().map(|p| p.1).min().unwrap_or(-1),
        at.iter().map(|p| p.1).max().unwrap_or(-1),
    ]
}

/// Stands in for systemd-logind.
pub(super) struct Logind(Arc<Mutex<Vec<String>>>);

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Logind {
    fn inhibit(&self, what: &str, _who: &str, _why: &str, mode: &str) -> zbus::zvariant::OwnedFd {
        self.0.lock().unwrap().push(format!("{mode} {what}"));
        let file = std::fs::File::open("/dev/null").unwrap();
        std::os::fd::OwnedFd::from(file).into()
    }

    fn suspend(&self, may_ask: bool) {
        self.0.lock().unwrap().push(format!("suspend {may_ask}"));
    }

    fn power_off(&self, may_ask: bool) {
        self.0.lock().unwrap().push(format!("power off {may_ask}"));
    }

    fn can_suspend(&self) -> &str {
        "yes"
    }

    fn can_reboot(&self) -> &str {
        "challenge"
    }

    fn can_power_off(&self) -> &str {
        "yes"
    }

    #[zbus(property)]
    fn lid_closed(&self) -> bool {
        false
    }
}

impl Logind {
    /// It stays for as long as the connection.
    pub(super) fn start(
        bus: &pretend::Bus,
    ) -> (Arc<Mutex<Vec<String>>>, zbus::blocking::Connection) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let connection = zbus::blocking::connection::Builder::address(bus.address.as_str())
            .unwrap()
            .serve_at("/org/freedesktop/login1", Self(calls.clone()))
            .unwrap()
            .name("org.freedesktop.login1")
            .unwrap()
            .build()
            .unwrap();
        (calls, connection)
    }
}

/// Opens the overview, and goes back from there.
pub(super) fn swipe_from_the_left(rig: &mut Rig) {
    rig.down(0, 5.0, 200.0);
    for step in 1..=20 {
        rig.motion(0, 5.0 + 10.0 * f64::from(step), 200.0);
    }
    rig.up(0);
}

/// Open the overview and wait for the windows to be in place.
pub(super) fn open_overview(rig: &mut Rig) {
    swipe_from_the_left(rig);
    assert!(rig.app.monitors.in_use().overview.is_open());
    rig.until("the overview", |rig| {
        !rig.app.monitors.in_use().overview.is_moving()
    });
    rig.settle();
}
