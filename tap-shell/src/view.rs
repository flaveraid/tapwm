//! The bar of one screen: puts together the map, the fingers and the drawing.

use std::{error::Error, fs::File, os::unix::fs::FileExt, time::Duration};

use wayland_client::{
    protocol::{wl_buffer::WlBuffer, wl_output::WlOutput, wl_surface::WlSurface},
    Proxy, QueueHandle,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use crate::{
    config::{Config, Mode},
    draw::{self, Canvas, Hover, Labels, Rows},
    map::{self, Look, Piece, Rect, Strip, Window, RESERVED},
    motion::Spring,
    protocol::tapwm_bar_v1::{Command as Request, TapwmBarV1},
    touch::{Act, Command, Drag, DragAct, Options, Scene, Touch},
    wayland::{Globals, State},
};

/// Heights of the surface: while the bar is larger, and with previews.
const GROWN: f64 = 80.0;
const TALL: f64 = 256.0;
/// One on screen, one on its way there and one to draw in.
const BUFFERS: usize = 3;
/// The bar goes back to the middle after this, and slower than other movements.
const RECENTER: Duration = Duration::from_millis(1200);
const RECENTER_PACE: f64 = 0.5;
/// How long the mouse has to rest on a piece for a preview, and how long that stays after.
const HOVER_DELAY: Duration = Duration::from_millis(280);
const HOVER_REST: Duration = Duration::from_millis(200);
/// How long until the preview goes along to another piece. The way to the cross on the
/// preview can lead over the next one.
const HOVER_SWITCH: Duration = Duration::from_millis(90);
/// One window for each turn of the wheel, and no more often than this.
const WHEEL: Duration = Duration::from_millis(180);
/// What the mouse goes by among fingers.
pub const MOUSE: i32 = -1;

struct Buffer {
    file: File,
    buffer: WlBuffer,
    size: (u32, u32),
    /// The compositor may still be reading it.
    busy: bool,
    /// What changed since it was last written.
    stale: Option<Rows>,
}

/// An invisible surface over the windows that are small, for fingers that move them.
struct Cover {
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    buffer: WlBuffer,
}

impl Cover {
    fn destroy(&self) {
        self.viewport.destroy();
        self.layer.destroy();
        self.surface.destroy();
        self.buffer.destroy();
    }
}

/// Which of the surfaces of a bar something is about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part {
    Bar,
    Cover,
}

pub struct View {
    /// What the registry calls the screen.
    pub id: u32,
    pub output: WlOutput,
    pub scale: u32,
    pub surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    bar: TapwmBarV1,
    cover: Option<Cover>,

    /// Not known until the compositor says so.
    width: Option<f64>,
    height: f64,
    pub strip: Strip,
    /// Windows that belong to the next list.
    incoming: Vec<Window>,
    /// What `Labels::needs` said about the strip.
    needs: Option<Vec<f64>>,

    pub touch: Touch,
    drag: Drag,
    open: bool,
    grown: Spring,
    opened: Spring,
    shift: Spring,
    recenter: Option<Duration>,
    room: i32,

    mouse: Option<(f64, f64)>,
    /// What the mouse rests on, and since when.
    pointed: Option<u32>,
    pointed_since: Duration,
    hover: Option<u32>,
    hover_x: Spring,
    wheel: Duration,

    canvas: Option<Canvas>,
    buffers: Vec<Buffer>,
    previews: Vec<(u32, Rect)>,
    region: Vec<Rect>,
    needs_draw: bool,
    frame_pending: bool,
    ticked: Duration,
}

impl View {
    pub fn new(id: u32, output: WlOutput, globals: &Globals, qh: &QueueHandle<State>) -> Self {
        let surface = globals.compositor.create_surface(qh, ());
        let layer = globals.layer_shell.get_layer_surface(
            &surface,
            Some(&output),
            Layer::Top,
            "tap-shell-bar".into(),
            qh,
            (id, Part::Bar),
        );
        layer.set_anchor(Anchor::Bottom | Anchor::Left | Anchor::Right);
        layer.set_size(0, RESERVED as u32);
        layer.set_exclusive_zone(RESERVED as i32);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let bar = globals.manager.get_bar(&surface, qh, id);
        surface.commit();
        Self {
            id,
            output,
            scale: 1,
            surface,
            layer,
            bar,
            cover: None,
            width: None,
            height: RESERVED,
            strip: Strip::default(),
            incoming: Vec::new(),
            needs: None,
            touch: Touch::default(),
            drag: Drag::default(),
            open: false,
            grown: Spring::default(),
            opened: Spring::default(),
            shift: Spring::default(),
            recenter: None,
            room: 0,
            mouse: None,
            pointed: None,
            pointed_since: Duration::ZERO,
            hover: None,
            hover_x: Spring::default(),
            wheel: Duration::ZERO,
            canvas: None,
            buffers: Vec::new(),
            previews: Vec::new(),
            region: Vec::new(),
            needs_draw: true,
            frame_pending: false,
            ticked: Duration::ZERO,
        }
    }

    pub fn destroy(mut self) {
        self.uncover();
        self.bar.destroy();
        self.layer.destroy();
        self.surface.destroy();
        for buffer in &self.buffers {
            buffer.buffer.destroy();
        }
        if self.output.version() >= 3 {
            self.output.release();
        }
    }

    /// Which part of this bar a surface is.
    pub fn part(&self, surface: &WlSurface) -> Option<Part> {
        if self.surface == *surface {
            return Some(Part::Bar);
        }
        let cover = self.cover.as_ref()?;
        (cover.surface == *surface).then_some(Part::Cover)
    }

    /// Names or icons may be different now.
    pub fn restyle(&mut self) {
        self.needs = None;
        self.needs_draw = true;
    }

    pub fn set_scale(&mut self, scale: u32) {
        self.scale = scale;
        self.canvas = None;
        self.restyle();
    }

    // ---- What tapwm says ----

    pub fn configured(&mut self, part: Part, serial: u32, width: u32, height: u32) {
        match (part, &self.cover) {
            (Part::Bar, _) => {
                self.layer.ack_configure(serial);
                let width = Some(f64::from(width.max(1)));
                if self.width != width {
                    self.width = width;
                    self.canvas = None;
                    self.needs_draw = true;
                }
            }
            (Part::Cover, Some(cover)) => {
                cover.layer.ack_configure(serial);
                if width > 0 && height > 0 {
                    cover.viewport.set_destination(width as i32, height as i32);
                    cover.surface.attach(Some(&cover.buffer), 0, 0);
                    cover.surface.damage_buffer(0, 0, 1, 1);
                    cover.surface.commit();
                }
            }
            _ => {}
        }
    }

    pub fn window_listed(&mut self, window: Window) {
        self.incoming.push(window);
    }

    /// All windows are listed, so this is the strip now.
    pub fn strip_changed(&mut self, strip: Strip) {
        self.strip = Strip {
            windows: std::mem::take(&mut self.incoming),
            position: self.strip.position,
            ..strip
        };
        let is_there = |id: &u32| self.strip.windows.iter().any(|w| w.id == *id);
        self.hover = self.hover.filter(is_there);
        self.pointed = self.pointed.filter(is_there);
        self.restyle();
    }

    pub fn moved(&mut self, position: f64) {
        self.strip.position = position;
        self.needs_draw = true;
    }

    pub fn frame_done(&mut self) {
        self.frame_pending = false;
    }

    pub fn buffer_released(&mut self, buffer: &WlBuffer) {
        for known in &mut self.buffers {
            if known.buffer == *buffer {
                known.busy = false;
            }
        }
    }

    // ---- The state of the bar ----

    fn look(&self, config: &Config) -> Look {
        Look {
            width: self.width.unwrap_or(1.0),
            height: self.height,
            desktop: match config.mode {
                Mode::Auto => self.strip.keyboard,
                mode => mode == Mode::Desktop,
            },
            grown: self.grown.now,
            open: self.opened.now,
            shift: self.shift.now,
        }
    }

    fn pieces(&self, look: &Look) -> Vec<Piece> {
        let needs = self.needs.as_deref().unwrap_or_default();
        map::pieces(&self.strip, needs, look)
    }

    /// Have fingers do something, with all that they need to know.
    fn touched(&mut self, config: &Config, what: impl FnOnce(&mut Touch, &Scene) -> Vec<Act>) {
        let look = self.look(config);
        let pieces = self.pieces(&look);
        let mut touch = std::mem::take(&mut self.touch);
        let acts = what(
            &mut touch,
            &Scene {
                strip: &self.strip,
                needs: self.needs.as_deref().unwrap_or_default(),
                pieces: &pieces,
                look: &look,
                options: Options {
                    start_anywhere: config.start_anywhere,
                    short_slides: config.short_slides,
                },
                open: self.open,
            },
        );
        self.touch = touch;
        for act in acts {
            self.perform(act, &look);
        }
    }

    fn perform(&mut self, act: Act, look: &Look) {
        match act {
            Act::Slide(position) => self.bar.slide(position),
            Act::Page(page) => self.bar.go_to_page(page as u32),
            Act::Window(window) => self.bar.go_to_window(window),
            Act::Grow(come) => {
                self.grown.to = 1.0;
                self.come(come, look, false);
                if !look.desktop {
                    self.set_room(map::ROOM_GROWN);
                }
            }
            Act::Shrink => {
                self.grown.to = 0.0;
                self.set_room(0);
                self.recenter = Some(self.ticked + RECENTER);
            }
            Act::Open(come) => {
                self.open = true;
                self.opened.to = 1.0;
                self.hover = None;
                self.come(come, look, true);
                self.set_room(map::ROOM_OPEN);
            }
            Act::Close => self.close(),
            Act::Run(command) => self.bar.run(match command {
                Command::Overview => Request::Overview,
                Command::Launcher => Request::Launcher,
                Command::Keyboard => Request::OnScreenKeyboard,
            }),
        }
        self.needs_draw = true;
    }

    fn close(&mut self) {
        self.open = false;
        self.opened.to = 0.0;
        self.set_room(0);
        self.uncover();
        self.recenter = Some(self.ticked + RECENTER);
        self.needs_draw = true;
    }

    /// Bring the bar to a finger.
    fn come(&mut self, x: Option<f64>, look: &Look, open: bool) {
        self.recenter = None;
        if let Some(x) = x {
            self.shift.to = map::shift_to(look, x, open);
        }
    }

    fn set_room(&mut self, room: i32) {
        if self.room != room {
            self.room = room;
            self.bar.set_room(room);
        }
    }

    // ---- Fingers and the mouse ----

    pub fn down(
        &mut self,
        part: Part,
        id: i32,
        pos: (f64, f64),
        at: f64,
        now: Duration,
        config: &Config,
    ) {
        self.ticked = self.ticked.max(now);
        match part {
            Part::Bar => {
                self.touched(config, |touch, scene| touch.down(id, pos, at, now, scene));
            }
            Part::Cover => {
                let acts = self.drag.down(id, pos, at);
                self.dragged(acts, config);
            }
        }
    }

    pub fn motion(
        &mut self,
        part: Part,
        id: i32,
        pos: (f64, f64),
        at: f64,
        now: Duration,
        config: &Config,
    ) {
        match part {
            Part::Bar => {
                self.touched(config, |touch, scene| touch.motion(id, pos, at, now, scene));
            }
            Part::Cover => {
                let acts = self.drag.motion(id, pos, at);
                self.dragged(acts, config);
            }
        }
    }

    pub fn up(&mut self, part: Part, id: i32, at: f64, now: Duration, config: &Config) {
        self.ticked = self.ticked.max(now);
        match part {
            Part::Bar => self.touched(config, |touch, scene| touch.up(id, at, scene)),
            Part::Cover => {
                let acts = self.drag.up(id, at);
                self.dragged(acts, config);
            }
        }
    }

    pub fn cancel(&mut self, config: &Config) {
        self.touched(config, |touch, scene| touch.cancel(scene));
        let acts = self.drag.cancel();
        self.dragged(acts, config);
    }

    /// A finger moved the windows themselves.
    fn dragged(&mut self, acts: Vec<DragAct>, config: &Config) {
        for act in acts {
            match act {
                DragAct::Grab => self.bar.grab(),
                DragAct::Move(distance) => self.bar.drag(distance),
                DragAct::Fling(speed) => self.bar.fling(speed),
                DragAct::Tap(x, _) => {
                    let look = self.look(config);
                    self.tap_window(x, &look);
                    self.close();
                }
            }
        }
    }

    /// Go to the small window at `x`.
    fn tap_window(&mut self, x: f64, look: &Look) {
        let strip = &self.strip;
        let zoom = 1.0 - f64::from(map::ROOM_OPEN) / strip.height.max(1.0);
        let pitch = (strip.page_width * zoom.max(0.1)).max(1.0);
        let at = strip.position + (x - look.width / 2.0) / pitch;
        let page = at.round().clamp(0.0, strip.pages as f64);
        let windows: Vec<_> = strip.on_page(page as usize).collect();
        match windows[..] {
            [left, right] => {
                let split = f64::from(left.width) / f64::from(left.width + right.width).max(1.0);
                let on_left = at - page + 0.5 < split;
                let window = if on_left { left } else { right };
                self.bar.go_to_window(window.id);
            }
            _ => self.bar.go_to_page(page as u32),
        }
    }

    pub fn mouse_moved(&mut self, pos: Option<(f64, f64)>, now: Duration, config: &Config) {
        self.mouse = pos;
        let look = self.look(config);
        let pointed = pos.and_then(|pos| {
            let pieces = self.pieces(&look);
            let piece = map::piece_at(&pieces, pos)?;
            Some(self.strip.windows[pieces[piece].window?].id)
        });
        if pointed != self.pointed {
            self.pointed = pointed;
            self.pointed_since = now;
        }
        self.needs_draw = true;
    }

    /// Whether the mouse is on the bar and not on the windows above it.
    pub fn has_mouse(&self) -> bool {
        self.mouse.is_some()
    }

    fn is_on_hover(&self, look: &Look) -> bool {
        self.mouse.is_some_and(|pos| {
            let card = draw::hover_places(look, self.hover_x.now).card;
            // On the way there from the bar, too.
            let way = Rect {
                h: look.height - card.y,
                ..card
            };
            self.hover.is_some() && way.contains(pos)
        })
    }

    pub fn mouse_button(&mut self, pressed: bool, at: f64, now: Duration, config: &Config) {
        let Some(pos) = self.mouse else {
            return self.up(Part::Bar, MOUSE, at, now, config);
        };
        let look = self.look(config);
        let places = draw::hover_places(&look, self.hover_x.now);
        if let (true, Some(window)) = (pressed, self.hover) {
            self.hover = None;
            self.pointed_since = now;
            self.needs_draw = true;
            if places.close.contains(pos) {
                return self.bar.close_window(window);
            }
            if places.card.contains(pos) {
                return self.bar.go_to_window(window);
            }
        }
        if pressed {
            self.down(Part::Bar, MOUSE, pos, at, now, config);
        } else {
            self.up(Part::Bar, MOUSE, at, now, config);
        }
    }

    pub fn wheel(&mut self, steps: f64, now: Duration) {
        if steps != 0.0 && now >= self.wheel {
            self.wheel = now + WHEEL;
            let page = self.strip.focus as f64 + steps.signum();
            let page = page.clamp(0.0, self.strip.pages as f64);
            self.bar.go_to_page(page as u32);
        }
    }

    // ---- Time ----

    /// When to call `wait` if nothing else happens.
    pub fn deadline(&self, config: &Config) -> Option<Duration> {
        [
            self.touch.deadline(self.open),
            self.recenter,
            self.hover_change(config).map(|(time, _)| time),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// The preview that the mouse asks for, and when it is time for that.
    fn hover_change(&self, config: &Config) -> Option<(Duration, Option<u32>)> {
        let look = self.look(config);
        let may = look.desktop && !self.open && !self.touch.is_down() && self.opened.now == 0.0;
        let wanted = self.pointed.filter(|_| may);
        if wanted == self.hover || (wanted.is_none() && may && self.is_on_hover(&look)) {
            return None;
        }
        let delay = match (self.hover, wanted) {
            (None, _) => HOVER_DELAY,
            (_, Some(_)) => HOVER_SWITCH,
            _ if !may => Duration::ZERO,
            _ => HOVER_REST,
        };
        Some((self.pointed_since + delay, wanted))
    }

    pub fn wait(&mut self, now: Duration, config: &Config) {
        self.touched(config, |touch, scene| touch.wait(now, scene));
        if self.recenter.is_some_and(|time| now >= time) && !self.touch.is_down() {
            self.recenter = None;
            self.shift.to = 0.0;
            self.needs_draw = true;
        }
        if let Some((time, wanted)) = self.hover_change(config) {
            if now >= time {
                let is_new = self.hover.is_none();
                self.hover = wanted;
                self.needs_draw = true;
                if let Some(x) = self.hover_target(config) {
                    self.hover_x.to = x;
                    if is_new {
                        self.hover_x.jump(x);
                    }
                }
            }
        }
    }

    /// The middle of the piece that has a preview.
    fn hover_target(&self, config: &Config) -> Option<f64> {
        let pieces = self.pieces(&self.look(config));
        let is_it = |piece: &&Piece| {
            piece
                .window
                .is_some_and(|w| Some(self.strip.windows[w].id) == self.hover)
        };
        let place = pieces.iter().find(is_it)?.place;
        Some(place.x + place.w / 2.0)
    }

    pub fn is_moving(&self) -> bool {
        let springs = [&self.grown, &self.opened, &self.shift, &self.hover_x];
        springs.iter().any(|spring| spring.is_moving())
    }

    /// Whether the labels have nothing more to do for this bar for now.
    pub fn is_quiet(&self) -> bool {
        !self.is_moving() && !self.open && !self.needs_draw && self.hover.is_none()
    }

    fn tick(&mut self, now: Duration) {
        let passed = now.saturating_sub(self.ticked);
        self.ticked = now;
        self.grown.tick(passed, 1.0, 0.002);
        self.opened.tick(passed, 1.0, 0.002);
        self.hover_x.tick(passed, 1.0, 0.4);
        let pace = if self.shift.to == 0.0 && !self.open {
            RECENTER_PACE
        } else {
            1.0
        };
        self.shift.tick(passed, pace, 0.4);
    }

    // ---- Drawing ----

    /// The height that the surface needs.
    fn wanted_height(&self) -> f64 {
        let is_open = self.opened.now > 0.0 || self.opened.to > 0.0;
        if is_open || self.hover.is_some() {
            TALL
        } else if self.grown.now > 0.0 || self.grown.to > 0.0 {
            GROWN
        } else {
            RESERVED
        }
    }

    /// Draw if something changed and the compositor is ready for it.
    pub fn draw(
        &mut self,
        now: Duration,
        config: &Config,
        labels: &mut Labels,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        let Some(width) = self.width else {
            return Ok(());
        };
        if self.frame_pending || !(self.needs_draw || self.is_moving()) {
            return Ok(());
        }
        let was_moving = self.is_moving();
        if !was_moving {
            // Time that passed while nothing moved does not count.
            self.ticked = now;
        }
        self.tick(now);
        if self.needs.is_none() {
            self.needs = Some(labels.needs(&self.strip, self.scale));
        }
        let height = self.wanted_height();
        if self.height != height || self.canvas.is_none() {
            self.height = height;
            self.canvas = Canvas::new(width, height, self.scale);
        }
        let Some(size) = self.canvas.as_ref().map(Canvas::size) else {
            return Ok(());
        };
        let Some(index) = self.free_buffer(size, globals, qh)? else {
            // Try again when the compositor returns one.
            self.needs_draw = true;
            return Ok(());
        };
        self.needs_draw = false;

        let look = self.look(config);
        let pieces = self.pieces(&look);
        let places = draw::hover_places(&look, self.hover_x.now);
        let hover = self.hover.map(|window| Hover {
            window,
            x: self.hover_x.now,
            on_close: self.mouse.is_some_and(|pos| places.close.contains(pos)),
        });
        let pointed = self.mouse.and_then(|pos| map::piece_at(&pieces, pos));
        let pointed = pointed.filter(|_| look.desktop && !self.open);
        let scene = draw::Scene {
            strip: &self.strip,
            needs: self.needs.as_deref().unwrap_or_default(),
            pieces: &pieces,
            look,
            pointed,
            hover,
        };
        let Some(canvas) = &mut self.canvas else {
            return Ok(());
        };
        let changed = canvas.draw(labels, &scene);
        for buffer in &mut self.buffers {
            buffer.stale = Some(buffer.stale.map_or(changed, |stale| stale.and(changed)));
        }
        let buffer = &mut self.buffers[index];
        if let Some(rows) = buffer.stale.take() {
            let row = size.0 as usize * 4;
            let (start, end) = (rows.start as usize * row, rows.end as usize * row);
            let pixels = &canvas.pixels()[start..end];
            buffer.file.write_all_at(pixels, start as u64)?;
        }
        buffer.busy = true;

        self.send_previews(
            &pieces,
            &look,
            hover.map(|hover| (hover.window, places.picture)),
        );
        self.send_region(&look, hover.map(|_| places.card), globals, qh);
        self.layer.set_size(0, height as u32);
        self.surface.set_buffer_scale(self.scale as i32);
        self.surface.attach(Some(&self.buffers[index].buffer), 0, 0);
        let (start, end) = (changed.start as i32, changed.end as i32);
        self.surface
            .damage_buffer(0, start, size.0 as i32, end - start);
        self.surface.frame(qh, self.id);
        self.surface.commit();
        self.frame_pending = true;
        if self.open && self.cover.is_none() {
            self.cover = Some(self.new_cover(globals, qh)?);
        }
        Ok(())
    }

    /// A buffer to draw in, if there is one.
    fn free_buffer(
        &mut self,
        size: (u32, u32),
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<Option<usize>, Box<dyn Error>> {
        // Those of an old size are no use once they are free.
        self.buffers.retain(|buffer| {
            let keep = buffer.busy || buffer.size == size;
            if !keep {
                buffer.buffer.destroy();
            }
            keep
        });
        let is_free = |b: &Buffer| !b.busy && b.size == size;
        if let Some(index) = self.buffers.iter().position(is_free) {
            return Ok(Some(index));
        }
        let same = self.buffers.iter().filter(|b| b.size == size).count();
        if same >= BUFFERS {
            return Ok(None);
        }
        let (file, buffer) = globals.new_buffer(size, qh, self.id)?;
        self.buffers.push(Buffer {
            file,
            buffer,
            size,
            busy: false,
            stale: Some(Rows {
                start: 0,
                end: size.1,
            }),
        });
        Ok(Some(self.buffers.len() - 1))
    }

    /// Have tapwm put the pictures of windows in the holes.
    fn send_previews(&mut self, pieces: &[Piece], look: &Look, hover: Option<(u32, Rect)>) {
        let on_pieces = pieces.iter().filter_map(|piece| {
            let picture = draw::picture(piece, look)?;
            Some((self.strip.windows[piece.window?].id, picture))
        });
        let previews: Vec<_> = on_pieces.chain(hover).collect();
        if previews == self.previews {
            return;
        }
        for (window, Rect { x, y, w, h }) in &previews {
            self.bar.add_preview(*window, *x, *y, *w, *h);
        }
        self.bar.show_previews();
        self.previews = previews;
    }

    /// Only take touches and clicks where the bar is.
    fn send_region(
        &mut self,
        look: &Look,
        hover: Option<Rect>,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) {
        let edge = Rect {
            x: 0.0,
            y: look.height - RESERVED,
            w: look.width,
            h: RESERVED,
        };
        let map = map::frame(look);
        let all = Rect {
            y: 0.0,
            h: look.height,
            ..edge
        };
        let region: Vec<Rect> = if self.open {
            vec![all]
        } else {
            // Down to the bar, so that the mouse finds the way.
            let hover = hover.map(|card| Rect {
                h: look.height - card.y,
                ..card
            });
            [edge, map].into_iter().chain(hover).collect()
        };
        if region == self.region {
            return;
        }
        let new = globals.compositor.create_region(qh, ());
        for Rect { x, y, w, h } in &region {
            new.add(*x as i32, *y as i32, w.ceil() as i32, h.ceil() as i32);
        }
        self.surface.set_input_region(Some(&new));
        new.destroy();
        self.region = region;
    }

    fn new_cover(
        &self,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<Cover, Box<dyn Error>> {
        let surface = globals.compositor.create_surface(qh, ());
        let layer = globals.layer_shell.get_layer_surface(
            &surface,
            Some(&self.output),
            Layer::Top,
            "tap-shell-cover".into(),
            qh,
            (self.id, Part::Cover),
        );
        layer.set_anchor(Anchor::all());
        // Above the bar, which has the rest of that height.
        layer.set_margin(0, 0, (TALL - RESERVED) as i32, 0);
        surface.commit();
        let (_, buffer) = globals.new_buffer((1, 1), qh, self.id)?;
        Ok(Cover {
            viewport: globals.viewporter.get_viewport(&surface, qh, ()),
            surface,
            layer,
            buffer,
        })
    }

    fn uncover(&mut self) {
        if let Some(cover) = self.cover.take() {
            cover.destroy();
        }
    }
}
