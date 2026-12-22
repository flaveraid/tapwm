//! Runs the whole compositor in memory with real Wayland clients and pretend
//! fingers, then checks what is on screen and what the clients were told.

use std::{
    net::Shutdown,
    os::{fd::AsFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use smithay::{backend::input::TouchSlot, reexports::calloop::EventLoop};
use tapwm::{
    backend::{self, Backend},
    wallpaper::Wallpaper,
    App, Options,
};
use wayland_client::{
    delegate_noop,
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_registry, wl_seat, wl_shm,
        wl_shm_pool, wl_surface, wl_touch,
    },
    Connection, Dispatch, QueueHandle, WEnum,
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

const WIDTH: i32 = 600;
const HEIGHT: i32 = 400;

const RED: u32 = 0x00ff_0000;
const GREEN: u32 = 0x0000_ff00;
const BLUE: u32 = 0x0000_00ff;

// ---- A minimal Wayland client ----

#[derive(Default)]
struct Log {
    events: Vec<String>,
    size: (i32, i32),
    focused: bool,
}

#[derive(Clone, Copy)]
enum Kind {
    Window,
    /// 100 pixels high at the bottom, keeps the keyboard to itself.
    Launcher,
    /// 40 pixels high at the top, windows make room for it.
    Panel,
}

struct Client {
    log: Arc<Mutex<Log>>,
    stop: Arc<AtomicBool>,
    stream: UnixStream,
    thread: Option<JoinHandle<()>>,
}

struct ClientState {
    color: u32,
    log: Arc<Mutex<Log>>,
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    layer_shell: Option<ZwlrLayerShellV1>,
    surface: Option<wl_surface::WlSurface>,
}

impl Client {
    fn start(app: &App, color: u32) -> Self {
        Self::start_as(app, color, Kind::Window)
    }

    fn start_as(app: &App, color: u32, kind: Kind) -> Self {
        let stream = UnixStream::connect(runtime_dir().join(&app.socket_name)).unwrap();
        let log = Arc::new(Mutex::new(Log::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (log, stop) = (log.clone(), stop.clone());
            let stream = stream.try_clone().unwrap();
            std::thread::spawn(move || run_client(stream, kind, color, log, stop))
        };
        Self {
            log,
            stop,
            stream,
            thread: Some(thread),
        }
    }

    fn events(&self) -> Vec<String> {
        self.log.lock().unwrap().events.clone()
    }

    fn focused(&self) -> bool {
        self.log.lock().unwrap().focused
    }

    /// Drop the connection without any goodbye, as a crashing app would.
    fn kill(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // The client may be waiting for a reply that only comes once this
        // thread runs the compositor again, so wake it by cutting the line.
        let _ = self.stream.shutdown(Shutdown::Both);
        self.thread.take().map(JoinHandle::join);
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn run_client(
    stream: UnixStream,
    kind: Kind,
    color: u32,
    log: Arc<Mutex<Log>>,
    stop: Arc<AtomicBool>,
) {
    let conn = Connection::from_socket(stream).unwrap();
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut state = ClientState {
        color,
        log,
        compositor: None,
        shm: None,
        wm_base: None,
        layer_shell: None,
        surface: None,
    };
    queue.roundtrip(&mut state).unwrap();
    let surface = state.compositor.as_ref().unwrap().create_surface(&qh, ());
    if let Kind::Window = kind {
        let wm_base = state.wm_base.as_ref().unwrap();
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        xdg.get_toplevel(&qh, ());
    } else {
        let (layer, edge, height) = match kind {
            Kind::Launcher => (Layer::Overlay, Anchor::Bottom, 100),
            _ => (Layer::Top, Anchor::Top, 40),
        };
        let shell = state.layer_shell.as_ref().unwrap();
        let layer = shell.get_layer_surface(&surface, None, layer, "test".into(), &qh, ());
        layer.set_anchor(edge | Anchor::Left | Anchor::Right);
        layer.set_size(0, height);
        match kind {
            Kind::Launcher => layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive),
            _ => layer.set_exclusive_zone(height as i32),
        }
    }
    surface.commit();
    state.surface = Some(surface);
    while !stop.load(Ordering::SeqCst) {
        if queue.roundtrip(&mut state).is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for ClientState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name, interface, ..
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "wl_compositor" => state.compositor = Some(registry.bind(name, 4, qh, ())),
            "wl_shm" => state.shm = Some(registry.bind(name, 1, qh, ())),
            "xdg_wm_base" => state.wm_base = Some(registry.bind(name, 1, qh, ())),
            "zwlr_layer_shell_v1" => state.layer_shell = Some(registry.bind(name, 1, qh, ())),
            "wl_seat" => {
                registry.bind::<wl_seat::WlSeat, _, _>(name, 5, qh, ());
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for ClientState {
    fn event(
        state: &mut Self,
        xdg: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let xdg_surface::Event::Configure { serial } = event else {
            return;
        };
        xdg.ack_configure(serial);
        state.draw(qh);
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer.ack_configure(serial);
                state.log.lock().unwrap().size = (width as i32, height as i32);
                state.draw(qh);
            }
            zwlr_layer_surface_v1::Event::Closed => {
                state.log.lock().unwrap().events.push("closed".into());
                layer.destroy();
                state.surface.take().unwrap().destroy();
            }
            _ => {}
        }
    }
}

impl ClientState {
    fn draw(&self, qh: &QueueHandle<Self>) {
        let state = self;
        let (w, h) = state.log.lock().unwrap().size;
        let file = tempfile::tempfile().unwrap();
        let pixels: Vec<u8> = std::iter::repeat_n(state.color.to_le_bytes(), (w * h) as usize)
            .flatten()
            .collect();
        std::io::Write::write_all(&mut &file, &pixels).unwrap();
        let pool = state
            .shm
            .as_ref()
            .unwrap()
            .create_pool(file.as_fd(), w * h * 4, qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, qh, ());
        let surface = state.surface.as_ref().unwrap();
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, w, h);
        surface.commit();
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut log = state.log.lock().unwrap();
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => log.size = (width, height),
            xdg_toplevel::Event::Close => log.events.push("close".into()),
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for ClientState {
    fn event(
        _: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(_),
        } = event
        {
            seat.get_touch(qh, ());
            seat.get_keyboard(qh, ());
        }
    }
}

impl Dispatch<wl_touch::WlTouch, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_touch::WlTouch,
        event: wl_touch::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let entry = match event {
            wl_touch::Event::Down { id, x, y, .. } => format!("down {id} {x} {y}"),
            wl_touch::Event::Up { id, .. } => format!("up {id}"),
            wl_touch::Event::Motion { id, x, y, .. } => format!("motion {id} {x} {y}"),
            wl_touch::Event::Cancel => "cancel".into(),
            _ => return,
        };
        state.log.lock().unwrap().events.push(entry);
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter { .. } => state.log.lock().unwrap().focused = true,
            wl_keyboard::Event::Leave { .. } => state.log.lock().unwrap().focused = false,
            _ => {}
        }
    }
}

delegate_noop!(ClientState: ZwlrLayerShellV1);
delegate_noop!(ClientState: wl_compositor::WlCompositor);
delegate_noop!(ClientState: wl_shm_pool::WlShmPool);
delegate_noop!(ClientState: ignore wl_shm::WlShm);
delegate_noop!(ClientState: ignore wl_surface::WlSurface);
delegate_noop!(ClientState: ignore wl_buffer::WlBuffer);
delegate_noop!(ClientState: ignore wl_callback::WlCallback);
delegate_noop!(ClientState: ignore xdg_wm_base::XdgWmBase);

// ---- Driving the compositor ----

fn runtime_dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap().keep();
        std::env::set_var("XDG_RUNTIME_DIR", &dir);
        dir
    })
    .clone()
}

struct Rig {
    event_loop: EventLoop<'static, App>,
    app: App,
    time: Duration,
}

impl Rig {
    fn new(scale: i32) -> Self {
        runtime_dir();
        let event_loop = EventLoop::try_new().unwrap();
        let options = Options {
            scale: Some(scale),
            ..Options::default()
        };
        let mut app = App::new(&event_loop, options).unwrap();
        backend::headless::init(&mut app, (WIDTH, HEIGHT)).unwrap();
        Self {
            event_loop,
            app,
            time: Duration::from_secs(1),
        }
    }

    fn step(&mut self) {
        self.event_loop
            .dispatch(Duration::from_millis(5), &mut self.app)
            .unwrap();
        self.app.after_dispatch();
    }

    /// Run until `done` holds, or fail after a few seconds.
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for: {what}");
            self.step();
        }
    }

    /// Give clients time to receive anything already sent.
    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_millis(100);
        while Instant::now() < deadline {
            self.step();
        }
    }

    fn open(&mut self, color: u32) -> Client {
        let client = Client::start(&self.app, color);
        self.until("window to fill the screen", |rig| {
            rig.colors() == [color] && !rig.app.strip.is_settling()
        });
        client
    }

    /// Distinct colours along the middle row, left to right.
    fn colors(&mut self) -> Vec<u32> {
        let mut row = self.row();
        row.dedup();
        row
    }

    fn color_at(&mut self, x: i32, y: i32) -> u32 {
        self.row_at(y)[x as usize]
    }

    fn row(&mut self) -> Vec<u32> {
        self.row_at(HEIGHT / 2)
    }

    fn row_at(&mut self, y: i32) -> Vec<u32> {
        let Some(Backend::Headless(screen)) = &mut self.app.backend else {
            panic!("not headless");
        };
        let pixels = screen.pixels().unwrap();
        let start = (y * WIDTH * 4) as usize;
        pixels[start..start + (WIDTH * 4) as usize]
            .chunks_exact(4)
            .map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0]))
            .collect()
    }

    fn down(&mut self, finger: u32, x: f64, y: f64) {
        self.app.touch_down(slot(finger), (x, y).into(), self.time);
        self.frame();
    }

    fn motion(&mut self, finger: u32, x: f64, y: f64) {
        self.app
            .touch_motion(slot(finger), (x, y).into(), self.time);
        self.frame();
    }

    fn up(&mut self, finger: u32) {
        self.app.touch_up(slot(finger), self.time);
        self.frame();
    }

    fn frame(&mut self) {
        self.app.touch_frame();
        self.time += Duration::from_millis(3);
        self.step();
    }

    /// Put three fingers down and slide them by `dx`, leaving them there.
    fn three_finger_drag(&mut self, dx: f64) {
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

    fn lift(&mut self) {
        for i in 0..3 {
            self.up(i);
        }
    }
}

fn slot(finger: u32) -> TouchSlot {
    Some(finger).into()
}

#[test]
fn windows_fill_the_screen_and_take_focus() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    assert_eq!(red.log.lock().unwrap().size, (WIDTH, HEIGHT));
    rig.until("focus", |_| red.focused());
    let green = rig.open(GREEN);
    rig.until("focus to move", |_| green.focused() && !red.focused());
}

#[test]
fn scale_halves_the_size_apps_see() {
    let mut rig = Rig::new(2);
    let red = Client::start(&rig.app, RED);
    rig.until("window to fill the screen", |rig| {
        // Upscaling blends the outermost pixels, so look just inside them.
        let row = rig.row();
        row[2..WIDTH as usize - 2].iter().all(|c| *c == RED)
    });
    assert_eq!(red.log.lock().unwrap().size, (WIDTH / 2, HEIGHT / 2));
}

#[test]
fn one_finger_reaches_the_app() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.down(0, 120.0, 80.0);
    rig.motion(0, 130.0, 90.0);
    rig.up(0);
    rig.until("the touch", |_| red.events().len() >= 3);
    assert_eq!(red.events(), ["down 0 120 80", "motion 0 130 90", "up 0"]);
}

#[test]
fn three_finger_swipe_changes_window() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);

    rig.three_finger_drag(300.0);
    rig.until("both windows to show", |rig| {
        let colors = rig.colors();
        colors.first() == Some(&RED) && colors.last() == Some(&GREEN) && colors.len() == 3
    });
    rig.lift();
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.until("focus to move", |_| red.focused() && !green.focused());
}

#[test]
fn app_is_told_its_touches_were_taken() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.three_finger_drag(300.0);
    rig.lift();
    rig.settle();

    let events = green.events();
    let cancel = events
        .iter()
        .position(|e| e == "cancel")
        .expect("no cancel was sent");
    let downs = events.iter().filter(|e| e.starts_with("down")).count();
    assert_eq!(downs, 2, "the third finger must not reach the app");
    assert!(
        events[cancel..].iter().all(|e| e == "cancel"),
        "app saw touches after the cancel: {events:?}"
    );

    // The next ordinary tap works as usual, on the window now showing.
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.down(0, 10.0, 10.0);
    rig.up(0);
    rig.settle();
    assert_eq!(_red.events(), ["down 0 10 10", "up 0"]);
}

#[test]
fn short_swipe_springs_back() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let green = rig.open(GREEN);
    rig.three_finger_drag(40.0);
    rig.time += Duration::from_millis(500);
    rig.lift();
    rig.until("the green window", |rig| rig.colors() == [GREEN]);
    assert!(green.focused());
}

#[test]
fn slow_swipe_with_a_finger_dropping_out_keeps_hold() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);

    for i in 0..3 {
        rig.down(i, 200.0 + 50.0 * f64::from(i), 200.0);
    }
    // 100 pixels in two seconds. The middle finger is lost a third of the way
    // through and comes back a little later.
    for step in 1..=20 {
        rig.time += Duration::from_millis(100);
        for i in 0..3 {
            let x = 200.0 + 50.0 * f64::from(i) + 5.0 * f64::from(step);
            match (i, step) {
                (1, 7) => rig.up(1),
                (1, 8..=9) => {}
                (1, 10) => rig.down(1, x, 200.0),
                _ => rig.motion(i, x, 200.0),
            }
        }
        assert!(
            step < 5 || rig.app.strip.is_dragging(),
            "lost hold of the window at step {step}"
        );
    }
    rig.time += Duration::from_millis(500);
    rig.lift();
    rig.until("the red window", |rig| rig.colors() == [RED]);
    rig.until("focus to move", |_| red.focused() && !green.focused());
}

#[test]
fn wallpaper_shows_between_windows_and_when_empty() {
    for scale in [1, 2] {
        let mut rig = Rig::new(scale);
        // Left half white, right half blue, and a different shape and size from
        // the screen.
        let picture = image::RgbImage::from_fn(300, 100, |x, _| {
            image::Rgb(if x < 150 {
                [255, 255, 255]
            } else {
                [0, 0, 255]
            })
        });
        rig.app.wallpaper = Some(Wallpaper::new(picture.into()));
        rig.app.needs_redraw = true;
        rig.until("the wallpaper", |rig| {
            let row = rig.row();
            let half = WIDTH as usize / 2;
            row[..half - 4].iter().all(|c| *c == 0x00ff_ffff)
                && row[half + 4..].iter().all(|c| *c == BLUE)
        });
    }

    let mut rig = Rig::new(1);
    let white = image::RgbImage::from_pixel(8, 8, image::Rgb([255; 3]));
    rig.app.wallpaper = Some(Wallpaper::new(white.into()));
    let _red = rig.open(RED);
    let _green = rig.open(GREEN);
    rig.three_finger_drag(300.0);
    rig.until("the wallpaper in the gap", |rig| {
        rig.colors() == [RED, 0x00ff_ffff, GREEN]
    });
}

/// Settings where the gestures under test leave a file behind.
fn config_file(dir: &Path, name: &str, gesture: &str) -> PathBuf {
    let path = dir.join("config.toml");
    let made = dir.join(name);
    std::fs::write(
        &path,
        format!("[[gesture]]\n{gesture}\nrun = 'touch {}'", made.display()),
    )
    .unwrap();
    path
}

#[test]
fn edge_swipe_runs_a_command_and_changes_apply_live() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let gesture = "fingers = 1\nswipe = 'right'\nedge = 'left'";
    rig.app
        .watch_config(config_file(dir.path(), "first", gesture));
    let swipe = |rig: &mut Rig| {
        rig.down(0, 5.0, 200.0);
        for x in 1..=20 {
            rig.motion(0, 5.0 + 10.0 * f64::from(x), 200.0);
        }
        rig.up(0);
    };
    swipe(&mut rig);
    rig.until("the command to run", |_| dir.path().join("first").exists());

    // Longer name, and time for the clock of a coarse file system to move on.
    std::thread::sleep(Duration::from_millis(20));
    config_file(dir.path(), "second", gesture);
    rig.until("the changed command to run", |rig| {
        swipe(rig);
        dir.path().join("second").exists()
    });
    assert_eq!(
        red.events(),
        Vec::<String>::new(),
        "gestures leaked to the app"
    );
}

#[test]
fn tap_at_an_edge_still_reaches_the_app() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    rig.down(0, 300.0, 395.0);
    rig.settle();
    assert_eq!(red.events(), Vec::<String>::new());
    rig.up(0);
    rig.until("the tap", |_| red.events() == ["down 0 300 395", "up 0"]);

    // Press and hold arrives without waiting for the finger to lift.
    rig.down(0, 200.0, 395.0);
    rig.until("the press", |_| red.events().len() == 3);
    rig.up(0);
    rig.until("the release", |_| red.events().len() == 4);
}

#[test]
fn three_finger_swipe_down_closes_the_window() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let green = rig.open(GREEN);
    for i in 0..3 {
        rig.down(i, 250.0 + 50.0 * f64::from(i), 100.0);
    }
    for step in 1..=10 {
        for i in 0..3 {
            rig.motion(
                i,
                250.0 + 50.0 * f64::from(i),
                100.0 + 20.0 * f64::from(step),
            );
        }
    }
    rig.lift();
    rig.until("the close request", |_| {
        green.events().contains(&"close".into())
    });
    assert!(!red.events().contains(&"close".into()));
}

#[test]
fn launcher_draws_on_top_takes_the_keyboard_and_closes_when_tapping_outside() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let launcher = Client::start_as(&rig.app, BLUE, Kind::Launcher);
    rig.until("the launcher", |rig| {
        rig.color_at(300, 350) == BLUE && launcher.focused() && !red.focused()
    });
    assert_eq!(rig.color_at(300, 200), RED);

    rig.down(0, 300.0, 350.0);
    rig.up(0);
    rig.until("the tap", |_| {
        launcher.events() == ["down 0 300 50", "up 0"]
    });

    rig.down(0, 300.0, 100.0);
    rig.up(0);
    rig.until("the launcher to close", |rig| {
        rig.color_at(300, 350) == RED && red.focused()
    });
    assert_eq!(
        red.events(),
        Vec::<String>::new(),
        "the tap should only dismiss"
    );
}

#[test]
fn windows_make_room_for_a_panel() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let mut panel = Client::start_as(&rig.app, BLUE, Kind::Panel);
    rig.until("the window to shrink", |rig| {
        rig.color_at(300, 20) == BLUE && red.log.lock().unwrap().size == (WIDTH, HEIGHT - 40)
    });
    rig.down(0, 100.0, 140.0);
    rig.up(0);
    rig.until("the tap", |_| red.events() == ["down 0 100 100", "up 0"]);
    panel.kill();
    rig.until("the window to grow back", |rig| {
        rig.color_at(300, 20) == RED && red.log.lock().unwrap().size == (WIDTH, HEIGHT)
    });
}

#[test]
fn app_crash_during_a_swipe_is_survived() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let mut green = rig.open(GREEN);
    let blue = rig.open(BLUE);

    // Kill the window being dragged into view, mid-swipe.
    rig.three_finger_drag(300.0);
    rig.settle();
    green.kill();
    rig.settle();
    rig.lift();
    rig.until("a surviving window", |rig| {
        let colors = rig.colors();
        !rig.app.strip.is_settling() && (colors == [RED] || colors == [BLUE])
    });
    assert_eq!(rig.app.strip.items().len(), 2);
    assert!(red.focused() || blue.focused());
}

#[test]
fn closing_every_window_leaves_an_empty_screen() {
    let mut rig = Rig::new(1);
    let mut red = rig.open(RED);
    red.kill();
    rig.until("the window to go", |rig| rig.app.strip.items().is_empty());
    rig.settle();
    assert!(!rig.colors().contains(&RED));
    rig.three_finger_drag(300.0);
    rig.lift();
    rig.open(GREEN);
}
