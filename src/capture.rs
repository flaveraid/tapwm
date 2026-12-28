//! Screenshots and recordings (the wlr-screencopy and ext-image-copy-capture
//! protocols).
//!
//! These are refused while the screen is locked, so neither the lock screen nor
//! anything behind it can be captured then.
//!
//! Recording should cost little, so a program that asks again and again gets nothing until
//! something changed, only what changed is drawn again, and programs can hand in buffers on
//! the graphics card, which saves the way through main memory.

use std::{
    collections::HashMap,
    error::Error,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};

use smithay::{
    backend::{
        allocator::{dmabuf::Dmabuf, Buffer as _, Format, Fourcc, Modifier},
        renderer::{
            damage::OutputDamageTracker,
            element::{
                utils::{Relocate, RelocateRenderElement},
                Element as _, RenderElement as _,
            },
            sync::SyncPoint,
            Bind, Color32F, ExportMem, Frame as _, ImportAll, ImportMem, Offscreen, Renderer,
            Texture,
        },
    },
    desktop::Window,
    reexports::{
        calloop::{
            generic::Generic,
            timer::{TimeoutAction, Timer},
            Interest, Mode, PostAction,
        },
        rustix::fs::Dev,
        wayland_protocols::ext::{
            image_capture_source::v1::server::{
                ext_foreign_toplevel_image_capture_source_manager_v1::{
                    self as toplevel_source, ExtForeignToplevelImageCaptureSourceManagerV1,
                },
                ext_image_capture_source_v1::{self as source, ExtImageCaptureSourceV1},
                ext_output_image_capture_source_manager_v1::{
                    self as output_source, ExtOutputImageCaptureSourceManagerV1,
                },
            },
            image_copy_capture::v1::server::{
                ext_image_copy_capture_cursor_session_v1::{
                    self as cursor_session, ExtImageCopyCaptureCursorSessionV1,
                },
                ext_image_copy_capture_frame_v1::{
                    self as frame, ExtImageCopyCaptureFrameV1, FailureReason,
                },
                ext_image_copy_capture_manager_v1::{
                    self as manager, ExtImageCopyCaptureManagerV1, Options,
                },
                ext_image_copy_capture_session_v1::{
                    self as session, ExtImageCopyCaptureSessionV1,
                },
            },
        },
        wayland_protocols_wlr::screencopy::v1::server::{
            zwlr_screencopy_frame_v1::{self as wlr_frame, Flags, ZwlrScreencopyFrameV1},
            zwlr_screencopy_manager_v1::{self as wlr_manager, ZwlrScreencopyManagerV1},
        },
        wayland_server::{
            backend::ClientId,
            protocol::{wl_buffer::WlBuffer, wl_shm},
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
        },
    },
    utils::{Buffer, IsAlive, Physical, Point, Rectangle, Size, Transform},
    wayland::{
        dmabuf::get_dmabuf,
        foreign_toplevel_list::ForeignToplevelHandle,
        shm::{with_buffer_contents, with_buffer_contents_mut, BufferData},
    },
};
use tracing::warn;

use crate::{
    closing::{KeepTexture, Pictures},
    limits::{may, Feature},
    monitors::MonitorId,
    render::{self, Drawable, PointerIn},
    state::App,
};

/// The one format that is offered. Every renderer can read it back.
const FORMAT: wl_shm::Format = wl_shm::Format::Xrgb8888;
const BYTES: i32 = 4;
/// The same for buffers on the graphics card.
const GPU_FORMAT: Fourcc = Fourcc::Xrgb8888;

/// Forget what a program recorded when it has not asked for this long.
const FORGET_AFTER: Duration = Duration::from_secs(2);

/// Reading many small areas back from the graphics card takes longer than one large one.
const MOST_AREAS: usize = 4;

/// An area of the picture, as the panel has it.
type Area = Rectangle<i32, Physical>;

/// What to take a picture of.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// A part of the panel of a screen. Programs get it as the panel shows it, which is on its
    /// side when the screen is turned, and turn it back themselves.
    Screen(MonitorId, Rectangle<i32, Physical>),
    Window(Window),
}

impl Source {
    /// The screen to draw it for.
    fn monitor(&self, app: &App) -> Option<MonitorId> {
        match self {
            Self::Screen(monitor, _) => app.output_of(*monitor).map(|_| *monitor),
            Self::Window(window) => app.monitor_of(window),
        }
    }

    fn size(&self, app: &App) -> Option<Size<i32, Physical>> {
        let monitor = self.monitor(app)?;
        let size = match self {
            Self::Screen(_, area) => area.size,
            Self::Window(window) if window.alive() => {
                let scale = app.output_of(monitor)?.current_scale().fractional_scale();
                window.geometry().size.to_physical_precise_round(scale)
            }
            Self::Window(_) => return None,
        };
        (size.w > 0 && size.h > 0).then_some(size)
    }
}

/// Which protocol asked for a picture.
#[derive(Debug, Clone, PartialEq)]
enum Frame {
    Wlr(ZwlrScreencopyFrameV1, /* with damage */ bool),
    Ext(ExtImageCopyCaptureFrameV1),
}

impl Frame {
    fn is_alive(&self) -> bool {
        match self {
            Self::Wlr(frame, _) => frame.is_alive(),
            Self::Ext(frame) => frame.is_alive(),
        }
    }

    fn ready(&self, damage: &[Area], turn: Transform, now: Duration) {
        let (high, low) = ((now.as_secs() >> 32) as u32, now.as_secs() as u32);
        match self {
            Self::Wlr(frame, with_damage) => {
                frame.flags(Flags::empty());
                for Rectangle { loc, size } in damage.iter().filter(|_| *with_damage) {
                    frame.damage(loc.x as u32, loc.y as u32, size.w as u32, size.h as u32);
                }
                frame.ready(high, low, now.subsec_nanos());
            }
            Self::Ext(frame) => {
                frame.transform(turn.into());
                for Rectangle { loc, size } in damage {
                    frame.damage(loc.x, loc.y, size.w, size.h);
                }
                frame.presentation_time(high, low, now.subsec_nanos());
                frame.ready();
            }
        }
    }

    fn failed(&self, reason: FailureReason) {
        match self {
            Self::Wlr(frame, _) => frame.failed(),
            Self::Ext(frame) => frame.failed(reason),
        }
    }
}

#[derive(Debug)]
struct Request {
    frame: Frame,
    buffer: WlBuffer,
    source: Source,
    pointer: bool,
    /// Wait until something changed.
    wait: bool,
    recording: u64,
    /// What the buffer is missing, apart from what changed since the last picture.
    outdated: Outdated,
}

/// Which part of a buffer has to be written even if nothing changed there.
#[derive(Debug, Clone, PartialEq)]
pub enum Outdated {
    Everything,
    Areas(Vec<Area>),
}

/// Whose pictures belong together, so that each only has to add what changed.
#[derive(Debug, Clone, PartialEq)]
enum Owner {
    Session(ExtImageCopyCaptureSessionV1),
    /// wlr-screencopy has no sessions, so go by what is asked for.
    Manager {
        manager: ZwlrScreencopyManagerV1,
        monitor: MonitorId,
        area: Area,
        pointer: bool,
    },
}

#[derive(Debug)]
struct Recording {
    id: u64,
    owner: Owner,
    /// The screen that this was last compared to, and the number of frames drawn there then.
    seen: Option<(MonitorId, u64)>,
    used: Duration,
}

/// A program that keeps taking pictures.
#[derive(Debug)]
struct Session {
    resource: ExtImageCopyCaptureSessionV1,
    source: Option<Source>,
    /// As the program was last told.
    size: Size<i32, Physical>,
    pointer: bool,
    started: bool,
}

#[derive(Debug, Default)]
pub struct Capture {
    requests: Vec<Request>,
    sessions: Vec<Session>,
    recordings: Vec<Recording>,
    last_id: u64,
    /// How many frames were drawn on each screen.
    frames: HashMap<MonitorId, u64>,
    graphics_card: Option<GraphicsCard>,
    /// When programs stop asking, this is looked at again after a while.
    tidying_planned: bool,
}

/// Where programs can make buffers that need no way through main memory.
#[derive(Debug)]
struct GraphicsCard {
    device: Dev,
    modifiers: Vec<Modifier>,
}

impl Capture {
    pub fn create_globals(display: &DisplayHandle) {
        display.create_global::<App, ZwlrScreencopyManagerV1, _>(3, ());
        display.create_global::<App, ExtImageCopyCaptureManagerV1, _>(1, ());
        display.create_global::<App, ExtOutputImageCaptureSourceManagerV1, _>(1, ());
        display.create_global::<App, ExtForeignToplevelImageCaptureSourceManagerV1, _>(1, ());
    }
}

/// How a picture is laid out.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Layout {
    size: Size<i32, Physical>,
    scale: f64,
    turn: Transform,
    background: Color32F,
}

impl Layout {
    fn tracker(&self) -> OutputDamageTracker {
        OutputDamageTracker::new(self.size, self.scale, self.turn)
    }

    /// From where things are drawn to where the panel has them.
    fn on_panel(&self, area: Area) -> Area {
        let turned = self.turn.transform_size(self.size);
        self.turn.invert().transform_rect_in(area, &turned)
    }

    fn as_drawn(&self, area: Area) -> Area {
        self.turn.transform_rect_in(area, &self.size)
    }
}

type Element<R> = RelocateRenderElement<Drawable<R>>;

type Scene<R> = (Vec<Element<R>>, Layout);

/// What to draw for `source`, which is on this screen, with its corner at the origin.
fn scene<R>(
    app: &App,
    renderer: &mut R,
    pictures: &mut Pictures<R::TextureId>,
    source: &Source,
    pointer: bool,
) -> Result<Scene<R>, Box<dyn Error>>
where
    R: Renderer + ImportAll + ImportMem + KeepTexture,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let output = app.output.as_ref().ok_or("no output")?;
    let scale = output.current_scale().fractional_scale();
    let (elements, corner, size, turn) = match source {
        Source::Screen(_, area) => {
            let pointer = if pointer {
                PointerIn::Picture
            } else {
                PointerIn::Nothing
            };
            let whole = output.current_mode().ok_or("no mode")?.size;
            let turn = app.rotation.current();
            let elements = render::elements(app, renderer, pictures, pointer, false);
            let corner = turn.transform_rect_in(*area, &whole).loc;
            (elements, corner, area.size, turn)
        }
        Source::Window(window) => {
            let size = source.size(app).ok_or("the window is gone")?;
            let elements = render::window_elements(renderer, window, scale.into());
            (elements, Point::default(), size, Transform::Normal)
        }
    };
    let offset = Point::default() - corner;
    let elements = elements
        .into_iter()
        .map(|element| RelocateRenderElement::from_element(element, offset, Relocate::Relative))
        .collect();
    let layout = Layout {
        size,
        scale,
        turn,
        background: app.colors.background,
    };
    Ok((elements, layout))
}

fn in_buffer(area: Area) -> Rectangle<i32, Buffer> {
    Rectangle::new(
        (area.loc.x, area.loc.y).into(),
        (area.size.w, area.size.h).into(),
    )
}

/// Draw `source`, which is on this screen, into memory and return it as rows without gaps.
pub fn draw<R, T>(
    app: &App,
    renderer: &mut R,
    pictures: &mut Pictures<R::TextureId>,
    source: &Source,
    pointer: bool,
) -> Result<Vec<u8>, Box<dyn Error>>
where
    R: Renderer + ImportAll + ImportMem + KeepTexture + ExportMem + Offscreen<T> + Bind<T>,
    R::TextureId: Texture + Clone + Send + 'static,
    R::Error: Send + Sync + 'static,
{
    let (elements, layout) = scene(app, renderer, pictures, source, pointer)?;
    let all = in_buffer(Rectangle::from_size(layout.size));
    let mut picture = renderer.create_buffer(GPU_FORMAT, all.size)?;
    let mut target = renderer.bind(&mut picture)?;
    layout
        .tracker()
        .render_output(renderer, &mut target, 0, &elements, layout.background)?;
    let mapping = renderer.copy_framebuffer(&target, all, GPU_FORMAT)?;
    Ok(renderer.map_texture(&mapping)?.to_vec())
}

/// What a backend remembers about each recording.
pub type Canvases<T> = HashMap<u64, Canvas<T>>;

/// What the last picture of a recording looked like.
#[derive(Debug)]
pub struct Canvas<T> {
    layout: Layout,
    tracker: OutputDamageTracker,
    /// The picture itself. Only for programs that want it in main memory.
    picture: Option<T>,
}

/// A picture for a recording.
pub struct Shot<'a> {
    recording: u64,
    source: &'a Source,
    pointer: bool,
    /// Take none if nothing changed since the last one.
    wait: bool,
    buffer: &'a WlBuffer,
    outdated: &'a Outdated,
}

pub struct Taken {
    /// What changed since the last picture.
    damage: Vec<Area>,
    turn: Transform,
    /// When the graphics card is done.
    sync: SyncPoint,
}

/// Bring a program's buffer up to date. Returns nothing if it should wait for a change.
pub fn record<R, T>(
    app: &App,
    renderer: &mut R,
    pictures: &mut Pictures<R::TextureId>,
    canvases: &mut Canvases<T>,
    shot: &Shot,
) -> Result<Option<Taken>, Box<dyn Error>>
where
    R: Renderer + ImportAll + ImportMem + KeepTexture + ExportMem,
    R: Offscreen<T> + Bind<T> + Bind<Dmabuf>,
    R::TextureId: Texture + Clone + Send + 'static,
    R::Error: Send + Sync + 'static,
{
    let _span = tap_profile::span("record screen");
    let (elements, layout) = scene(app, renderer, pictures, shot.source, shot.pointer)?;
    // Taken out, so that after an error the next picture starts afresh.
    let known = canvases.remove(&shot.recording);
    let mut canvas = known
        .filter(|canvas| canvas.layout == layout)
        .unwrap_or_else(|| Canvas {
            layout,
            tracker: layout.tracker(),
            picture: None,
        });
    let changed = canvas.tracker.damage_output(1, &elements)?.0.cloned();
    if changed.is_none() && shot.wait {
        canvases.insert(shot.recording, canvas);
        return Ok(None);
    }
    let changed: Vec<Area> = changed.into_iter().flatten().collect();
    let damage: Vec<_> = changed.iter().map(|area| layout.on_panel(*area)).collect();
    let all = Rectangle::from_size(layout.size);
    let missing = match shot.outdated {
        Outdated::Everything => vec![all],
        Outdated::Areas(areas) => {
            let areas = areas.iter().filter_map(|area| area.intersection(all));
            without_overlap(areas.chain(damage.iter().copied()))
        }
    };

    let sync = if let Ok(buffer) = get_dmabuf(shot.buffer) {
        canvas.picture = None;
        let mut buffer = buffer.clone();
        let mut target = renderer.bind(&mut buffer)?;
        let areas: Vec<_> = missing.iter().map(|area| layout.as_drawn(*area)).collect();
        paint(renderer, &mut target, &layout, &elements, &areas)?
    } else {
        let (mut picture, areas) = match canvas.picture.take() {
            Some(picture) => (picture, without_overlap(changed)),
            None => {
                let size = in_buffer(all).size;
                let everything = Rectangle::from_size(layout.turn.transform_size(layout.size));
                (renderer.create_buffer(GPU_FORMAT, size)?, vec![everything])
            }
        };
        let mut target = renderer.bind(&mut picture)?;
        // Reading it back waits until it is drawn.
        let _ = paint(renderer, &mut target, &layout, &elements, &areas)?;
        // Ask for all of them before waiting for the first.
        let mappings = few(missing)
            .into_iter()
            .map(|area| {
                Ok((
                    area,
                    renderer.copy_framebuffer(&target, in_buffer(area), GPU_FORMAT)?,
                ))
            })
            .collect::<Result<Vec<_>, R::Error>>()?;
        for (area, mapping) in &mappings {
            if !write(
                shot.buffer,
                layout.size,
                *area,
                renderer.map_texture(mapping)?,
            ) {
                return Err("the buffer changed its size".into());
            }
        }
        drop(target);
        canvas.picture = Some(picture);
        SyncPoint::signaled()
    };
    canvases.insert(shot.recording, canvas);
    Ok(Some(Taken {
        // Somebody else may have got the change already.
        damage: if damage.is_empty() { vec![all] } else { damage },
        turn: layout.turn,
        sync,
    }))
}

/// Draw some areas anew. They must not overlap, or see-through things get drawn twice.
fn paint<R>(
    renderer: &mut R,
    target: &mut R::Framebuffer<'_>,
    layout: &Layout,
    elements: &[Element<R>],
    areas: &[Area],
) -> Result<SyncPoint, R::Error>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    if areas.is_empty() {
        return Ok(SyncPoint::signaled());
    }
    // From the top down, so that nothing is drawn where something else hides it.
    let mut bare = areas.to_vec();
    let mut to_draw = Vec::new();
    for element in elements {
        let place = element.geometry(layout.scale.into());
        let within = |area: Area| Rectangle::new(area.loc - place.loc, area.size);
        let visible = bare.iter().filter_map(|area| area.intersection(place));
        let visible: Vec<_> = visible.map(within).collect();
        if visible.is_empty() {
            continue;
        }
        let opaque = element.opaque_regions(layout.scale.into()).to_vec();
        let hidden = opaque.iter().map(|area| {
            let corner = area.loc + place.loc;
            Rectangle::new(corner, area.size)
        });
        bare = Rectangle::subtract_rects_many_in_place(bare, hidden);
        to_draw.push((element, place, visible, opaque));
    }
    let mut frame = renderer.render(target, layout.size, layout.turn.invert())?;
    frame.clear(layout.background, &bare)?;
    for (element, place, visible, opaque) in to_draw.iter().rev() {
        element.draw(&mut frame, element.src(), *place, visible, opaque)?;
    }
    frame.finish()
}

fn without_overlap(areas: impl IntoIterator<Item = Area>) -> Vec<Area> {
    let mut all: Vec<Area> = Vec::new();
    for area in areas {
        let new = area.subtract_rects(all.iter().copied());
        all.extend(new);
    }
    all
}

/// Put many areas together into one around them.
fn few(areas: Vec<Area>) -> Vec<Area> {
    if areas.len() <= MOST_AREAS {
        return areas;
    }
    areas
        .into_iter()
        .reduce(Rectangle::merge)
        .into_iter()
        .collect()
}

fn fits(data: &BufferData, size: Size<i32, Physical>) -> bool {
    let Some(width_bytes) = size.w.checked_mul(BYTES) else {
        return false;
    };
    (data.width, data.height) == (size.w, size.h)
        && data.format == FORMAT
        && data.stride >= width_bytes
}

/// Whether a program's buffer is right for a picture of this size.
fn is_suitable(buffer: &WlBuffer, size: Size<i32, Physical>) -> bool {
    if let Ok(buffer) = get_dmabuf(buffer) {
        return (buffer.width(), buffer.height()) == (size.w as u32, size.h as u32)
            && buffer.format().code == GPU_FORMAT
            && !buffer.y_inverted();
    }
    with_buffer_contents(buffer, |_, _, data| fits(&data, size)).unwrap_or(false)
}

/// Copy a part of a picture into a program's buffer. Returns false if it does not fit.
#[allow(unsafe_code)]
fn write(buffer: &WlBuffer, size: Size<i32, Physical>, area: Area, pixels: &[u8]) -> bool {
    let Some(row) = area
        .size
        .w
        .checked_mul(BYTES)
        .and_then(|bytes| usize::try_from(bytes).ok())
    else {
        return false;
    };
    let Ok(height) = usize::try_from(area.size.h) else {
        return false;
    };
    let Some(expected_len) = row.checked_mul(height) else {
        return false;
    };
    let inside = Rectangle::from_size(size).contains_rect(area) && !area.is_empty();
    with_buffer_contents_mut(buffer, |start, length, data| {
        if !inside || !fits(&data, size) || pixels.len() != expected_len {
            return false;
        }
        let (Ok(offset), Ok(stride)) = (usize::try_from(data.offset), usize::try_from(data.stride))
        else {
            return false;
        };
        let (Ok(area_y), Ok(area_x)) = (usize::try_from(area.loc.y), usize::try_from(area.loc.x))
        else {
            return false;
        };
        let Some(x_bytes) = area_x.checked_mul(BYTES as usize) else {
            return false;
        };
        let Some(offset) = area_y
            .checked_mul(stride)
            .and_then(|y_off| offset.checked_add(y_off))
            .and_then(|off| off.checked_add(x_bytes))
        else {
            return false;
        };
        for (y, line) in pixels.chunks_exact(row).enumerate() {
            let Some(at) = y
                .checked_mul(stride)
                .and_then(|y_off| offset.checked_add(y_off))
            else {
                return false;
            };
            if at.checked_add(row).is_none_or(|end| end > length) {
                return false;
            }
            // SAFETY: `at + row` is within the `length` bytes that `start` points to,
            // as was just checked. The program may change them at the same time, so
            // this makes no reference to them and only writes. `line` is our own
            // memory, so the two do not overlap.
            unsafe { std::ptr::copy_nonoverlapping(line.as_ptr(), start.add(at), row) };
        }
        true
    })
    .unwrap_or(false)
}

impl Capture {
    /// Let programs use buffers on the graphics card, in those formats that it can draw to.
    pub fn offer_graphics_card<'a>(
        &mut self,
        device: Dev,
        formats: impl IntoIterator<Item = &'a Format>,
    ) {
        let modifiers: Vec<_> = formats
            .into_iter()
            .filter(|format| format.code == GPU_FORMAT)
            .map(|format| format.modifier)
            .collect();
        self.graphics_card = (!modifiers.is_empty()).then_some(GraphicsCard { device, modifiers });
    }

    /// The number of the recording that a new picture belongs to.
    fn recording(&mut self, owner: Owner, now: Duration) -> u64 {
        if let Some(known) = self.recordings.iter_mut().find(|r| r.owner == owner) {
            known.used = now;
            return known.id;
        }
        self.last_id += 1;
        self.recordings.push(Recording {
            id: self.last_id,
            owner,
            seen: None,
            used: now,
        });
        self.last_id
    }

    /// Note that a frame was drawn on a screen.
    pub fn drawn(&mut self, monitor: MonitorId) {
        *self.frames.entry(monitor).or_default() += 1;
    }

    /// Whether someone records just this window, whether or not it shows.
    pub fn records(&self, window: &Window) -> bool {
        let sources = self.sessions.iter().flat_map(|session| &session.source);
        let mut sources = sources.chain(self.requests.iter().map(|request| &request.source));
        sources.any(|source| matches!(source, Source::Window(w) if w == window))
    }

    /// Whether a frame was drawn since this recording was last compared to the screen.
    fn is_news(&mut self, id: u64, monitor: MonitorId) -> bool {
        let now = (monitor, self.frames.get(&monitor).copied().unwrap_or(0));
        let recording = self.recordings.iter_mut().find(|r| r.id == id);
        recording.is_none_or(|recording| recording.seen.replace(now) != Some(now))
    }

    /// Forget recordings that have ended. Returns whether there were any.
    fn tidy(&mut self, now: Duration) -> bool {
        let before = self.recordings.len();
        let requests = &self.requests;
        self.recordings.retain_mut(|recording| {
            if requests.iter().any(|r| r.recording == recording.id) {
                recording.used = now;
                return true;
            }
            match &recording.owner {
                Owner::Session(session) => session.is_alive(),
                Owner::Manager { manager, .. } => {
                    manager.is_alive() && now < recording.used + FORGET_AFTER
                }
            }
        });
        self.recordings.len() != before
    }
}

impl App {
    /// Take the pictures that programs are waiting for. Run after drawing.
    pub fn take_pictures(&mut self) {
        self.update_sessions();
        let mut news = HashMap::new();
        let mut served = Vec::new();
        for mut request in std::mem::take(&mut self.capture.requests) {
            if !request.frame.is_alive() {
                continue;
            }
            let Some(monitor) = request.source.monitor(self) else {
                // The screen or window is gone.
                request.frame.failed(FailureReason::Stopped);
                continue;
            };
            // Programs may ask for several pictures of the same thing at once.
            let id = request.recording;
            let is_news = *news
                .entry(id)
                .or_insert_with(|| self.capture.is_news(id, monitor));
            if request.wait && !is_news {
                self.capture.requests.push(request);
                continue;
            }
            request.wait &= !served.contains(&id);
            let taken = self.on(monitor, |app| app.take_picture(&request));
            match taken.unwrap_or(Err(FailureReason::Stopped)) {
                Ok(Some(taken)) => {
                    served.push(id);
                    self.hand_over(request.frame, taken);
                }
                Ok(None) => {
                    news.insert(id, false);
                    self.capture.requests.push(request);
                }
                Err(reason) => request.frame.failed(reason),
            }
        }
        let now = self.now();
        if self.capture.tidy(now) {
            let recordings = &self.capture.recordings;
            if let Some(backend) = &mut self.backend {
                backend.keep_recordings(|id| recordings.iter().any(|r| r.id == id));
            }
        }
        self.plan_tidying();
    }

    /// Come back when it is time to forget recordings that nothing else says the end of.
    fn plan_tidying(&mut self) {
        let mut owners = self.capture.recordings.iter().map(|r| &r.owner);
        let can_end = owners.any(|owner| matches!(owner, Owner::Manager { .. }));
        if self.capture.tidying_planned || !can_end {
            return;
        }
        let timer = Timer::from_duration(FORGET_AFTER);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.capture.tidying_planned = false;
            TimeoutAction::Drop
        });
        self.capture.tidying_planned = timer.is_ok();
    }

    /// Returns nothing if the program should wait until something changes.
    fn take_picture(&mut self, request: &Request) -> Result<Option<Taken>, FailureReason> {
        if self.lock.is_locked() {
            return Err(FailureReason::Unknown);
        }
        let size = request.source.size(self).ok_or(FailureReason::Stopped)?;
        if !is_suitable(&request.buffer, size) {
            return Err(FailureReason::BufferConstraints);
        }
        let shot = Shot {
            recording: request.recording,
            source: &request.source,
            pointer: request.pointer,
            wait: request.wait,
            buffer: &request.buffer,
            outdated: &request.outdated,
        };
        // Taken out so that it can borrow the rest of the state.
        let mut backend = self.backend.take().ok_or(FailureReason::Unknown)?;
        let taken = backend.record(self, &shot);
        self.backend = Some(backend);
        taken.map_err(|err| {
            warn!(%err, "could not take a picture of the screen");
            FailureReason::Unknown
        })
    }

    /// Tell a program that its picture is ready, once the graphics card has drawn it.
    fn hand_over(&self, frame: Frame, taken: Taken) {
        let now = self.now();
        let Taken { damage, turn, sync } = taken;
        if !sync.is_reached() {
            if let Some(fence) = sync.export() {
                let (frame, damage) = (frame.clone(), damage.clone());
                let source = Generic::new(fence, Interest::READ, Mode::Level);
                let waiting = self.loop_handle.insert_source(source, move |_, _, _| {
                    frame.ready(&damage, turn, now);
                    Ok(PostAction::Remove)
                });
                if waiting.is_ok() {
                    return;
                }
            }
            if sync.wait().is_err() {
                warn!("interrupted while waiting for the graphics card");
            }
        }
        frame.ready(&damage, turn, now);
    }

    fn whole_screen(&self, monitor: MonitorId) -> Option<Source> {
        let size = self.output_of(monitor)?.current_mode()?.size;
        Some(Source::Screen(monitor, Rectangle::from_size(size)))
    }

    /// Tell programs about windows that changed size or closed.
    fn update_sessions(&mut self) {
        let mut sessions = std::mem::take(&mut self.capture.sessions);
        for session in &mut sessions {
            let Some(source) = &mut session.source else {
                continue;
            };
            if let Source::Screen(monitor, _) = source {
                if let Some(whole) = self.whole_screen(*monitor) {
                    *source = whole;
                }
            }
            match source.size(self) {
                Some(size) if size != session.size => {
                    session.size = size;
                    announce(&session.resource, size, self.capture.graphics_card.as_ref());
                }
                Some(_) => {}
                None => {
                    session.resource.stopped();
                    session.source = None;
                }
            }
        }
        self.capture.sessions = sessions;
    }

    fn new_wlr_frame(
        &mut self,
        manager: &ZwlrScreencopyManagerV1,
        id: New<ZwlrScreencopyFrameV1>,
        monitor: Option<MonitorId>,
        area: Option<Rectangle<i32, Physical>>,
        pointer: bool,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let whole = monitor.and_then(|monitor| self.whole_screen(monitor));
        let turn = monitor.and_then(|id| self.on(id, |app| app.rotation.current()));
        let turn = turn.unwrap_or(Transform::Normal);
        let area = match (whole, area) {
            (Some(Source::Screen(_, all)), Some(area)) => {
                let turned = turn.transform_size(all.size);
                all.intersection(turn.invert().transform_rect_in(area, &turned))
            }
            (Some(Source::Screen(_, all)), None) => Some(all),
            _ => None,
        };
        let area = area.filter(|area| !area.is_empty());
        let data = WlrFrame {
            monitor: monitor.unwrap_or(self.here),
            manager: manager.clone(),
            area: area.unwrap_or_default(),
            pointer,
            used: AtomicBool::new(false),
        };
        let frame = data_init.init(id, data);
        let Some(size) = area.map(|area| area.size) else {
            frame.failed();
            return;
        };
        let (w, h) = (size.w as u32, size.h as u32);
        frame.buffer(FORMAT, w, h, w * BYTES as u32);
        if self.capture.graphics_card.is_some()
            && frame.version() >= wlr_frame::EVT_LINUX_DMABUF_SINCE
        {
            frame.linux_dmabuf(GPU_FORMAT as u32, w, h);
        }
        if frame.version() >= wlr_frame::EVT_BUFFER_DONE_SINCE {
            frame.buffer_done();
        }
    }
}

fn announce(
    session: &ExtImageCopyCaptureSessionV1,
    size: Size<i32, Physical>,
    graphics_card: Option<&GraphicsCard>,
) {
    session.buffer_size(size.w as u32, size.h as u32);
    session.shm_format(FORMAT);
    if let Some(GraphicsCard { device, modifiers }) = graphics_card {
        let modifiers = modifiers.iter().map(|modifier| u64::from(*modifier));
        session.dmabuf_device(device.to_ne_bytes().to_vec());
        session.dmabuf_format(
            GPU_FORMAT as u32,
            modifiers.flat_map(u64::to_ne_bytes).collect(),
        );
    }
    session.done();
}

// ---- wlr-screencopy ----

#[derive(Debug)]
pub struct WlrFrame {
    monitor: MonitorId,
    manager: ZwlrScreencopyManagerV1,
    area: Rectangle<i32, Physical>,
    pointer: bool,
    used: AtomicBool,
}

/// The managers have nothing to say when a program connects.
macro_rules! plain_global {
    ($($interface:ty),*) => {$(
        impl GlobalDispatch<$interface, ()> for App {
            fn bind(
                _app: &mut Self,
                _display: &DisplayHandle,
                _client: &Client,
                resource: New<$interface>,
                _data: &(),
                data_init: &mut DataInit<'_, Self>,
            ) {
                data_init.init(resource, ());
            }

            fn can_view(client: Client, _data: &()) -> bool {
                may(&client, Feature::Screenshots)
            }
        }
    )*};
}
plain_global!(
    ZwlrScreencopyManagerV1,
    ExtImageCopyCaptureManagerV1,
    ExtOutputImageCaptureSourceManagerV1,
    ExtForeignToplevelImageCaptureSourceManagerV1
);

impl Dispatch<ZwlrScreencopyManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        manager: &ZwlrScreencopyManagerV1,
        request: wlr_manager::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wlr_manager::Request::CaptureOutput {
                frame,
                overlay_cursor,
                output,
            } => {
                let monitor = app.monitor_for(&output);
                let pointer = overlay_cursor != 0;
                app.new_wlr_frame(manager, frame, monitor, None, pointer, data_init);
            }
            wlr_manager::Request::CaptureOutputRegion {
                frame,
                overlay_cursor,
                x,
                y,
                width,
                height,
                output,
            } => {
                let monitor = app.monitor_for(&output);
                let scale = monitor
                    .and_then(|monitor| app.output_of(monitor))
                    .map_or(1.0, |o| o.current_scale().fractional_scale());
                let area = Rectangle::new((x, y).into(), (width.max(0), height.max(0)).into())
                    .to_f64()
                    .to_physical_precise_round(scale);
                let pointer = overlay_cursor != 0;
                app.new_wlr_frame(manager, frame, monitor, Some(area), pointer, data_init);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, WlrFrame> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ZwlrScreencopyFrameV1,
        request: wlr_frame::Request,
        data: &WlrFrame,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let (buffer, wait) = match request {
            wlr_frame::Request::Copy { buffer } => (buffer, false),
            wlr_frame::Request::CopyWithDamage { buffer } => (buffer, true),
            _ => return,
        };
        if data.used.swap(true, Ordering::Relaxed) {
            resource.post_error(wlr_frame::Error::AlreadyUsed, "this frame was used before");
            return;
        }
        let owner = Owner::Manager {
            manager: data.manager.clone(),
            monitor: data.monitor,
            area: data.area,
            pointer: data.pointer,
        };
        let recording = app.capture.recording(owner, app.now());
        app.capture.requests.push(Request {
            recording,
            // This protocol has no way to say what is in the buffer.
            outdated: Outdated::Everything,
            frame: Frame::Wlr(resource.clone(), wait),
            buffer,
            source: Source::Screen(data.monitor, data.area),
            pointer: data.pointer,
            wait,
        });
    }
}

// ---- ext-image-copy-capture ----

type ExtSource = Option<Source>;

impl Dispatch<ExtOutputImageCaptureSourceManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        _resource: &ExtOutputImageCaptureSourceManagerV1,
        request: output_source::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let output_source::Request::CreateSource { source, output } = request {
            let monitor = app.monitor_for(&output);
            data_init.init(
                source,
                monitor.and_then(|monitor| app.whole_screen(monitor)),
            );
        }
    }
}

impl Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        _resource: &ExtForeignToplevelImageCaptureSourceManagerV1,
        request: toplevel_source::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let toplevel_source::Request::CreateSource {
            source,
            toplevel_handle,
        } = request
        {
            let handle = ForeignToplevelHandle::from_resource(&toplevel_handle);
            let window = handle.and_then(|handle| app.toplevels.window(&handle));
            data_init.init(source, window.map(Source::Window));
        }
    }
}

impl Dispatch<ExtImageCaptureSourceV1, ExtSource> for App {
    fn request(
        _app: &mut Self,
        _client: &Client,
        _resource: &ExtImageCaptureSourceV1,
        _request: source::Request,
        _data: &ExtSource,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        // It can only be destroyed.
    }
}

impl Dispatch<ExtImageCopyCaptureManagerV1, ()> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        _resource: &ExtImageCopyCaptureManagerV1,
        request: manager::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            manager::Request::CreateSession {
                session,
                source,
                options,
            } => {
                let source = source.data::<ExtSource>().cloned().flatten();
                let resource = data_init.init(session, ());
                let size = source.as_ref().and_then(|source| source.size(app));
                let Some(size) = size else {
                    resource.stopped();
                    return;
                };
                announce(&resource, size, app.capture.graphics_card.as_ref());
                app.capture.sessions.push(Session {
                    resource,
                    source,
                    size,
                    pointer: matches!(options, WEnum::Value(o) if o.contains(Options::PaintCursors)),
                    started: false,
                });
            }
            // tapwm draws the pointer into the picture, and does not offer it on its
            // own.
            manager::Request::CreatePointerCursorSession { session, .. } => {
                data_init.init(session, ());
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, ()> for App {
    fn request(
        _app: &mut Self,
        _client: &Client,
        _resource: &ExtImageCopyCaptureCursorSessionV1,
        request: cursor_session::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let cursor_session::Request::GetCaptureSession { session } = request {
            data_init.init(session, ()).stopped();
        }
    }
}

/// The session that a frame belongs to, and the buffer to use.
#[derive(Debug)]
pub struct ExtFrame {
    session: ExtImageCopyCaptureSessionV1,
    buffer: Mutex<Option<WlBuffer>>,
    outdated: Mutex<Vec<Area>>,
    used: AtomicBool,
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for App {
    fn request(
        _app: &mut Self,
        _client: &Client,
        resource: &ExtImageCopyCaptureSessionV1,
        request: session::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let session::Request::CreateFrame { frame } = request {
            let data = ExtFrame {
                session: resource.clone(),
                buffer: Mutex::new(None),
                outdated: Mutex::default(),
                used: AtomicBool::new(false),
            };
            data_init.init(frame, data);
        }
    }

    fn destroyed(
        app: &mut Self,
        _client: ClientId,
        resource: &ExtImageCopyCaptureSessionV1,
        _data: &(),
    ) {
        let sessions = &mut app.capture.sessions;
        sessions.retain(|session| session.resource != *resource);
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ExtFrame> for App {
    fn request(
        app: &mut Self,
        _client: &Client,
        resource: &ExtImageCopyCaptureFrameV1,
        request: frame::Request,
        data: &ExtFrame,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            frame::Request::AttachBuffer { buffer } => {
                if let Ok(mut attached) = data.buffer.lock() {
                    *attached = Some(buffer);
                }
            }
            frame::Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } => {
                if x < 0 || y < 0 || width <= 0 || height <= 0 {
                    let message = "that is not an area";
                    resource.post_error(frame::Error::InvalidBufferDamage, message);
                    return;
                }
                if let Ok(mut outdated) = data.outdated.lock() {
                    let area = Rectangle::new((x, y).into(), (width, height).into());
                    outdated.push(area);
                    // Do not let a program pile them up.
                    if outdated.len() > MOST_AREAS {
                        *outdated = few(std::mem::take(&mut outdated));
                    }
                }
            }
            frame::Request::Capture => {
                if data.used.swap(true, Ordering::Relaxed) {
                    let message = "this frame was used before";
                    resource.post_error(frame::Error::AlreadyCaptured, message);
                    return;
                }
                let buffer = data.buffer.lock().ok().and_then(|mut buffer| buffer.take());
                let Some(buffer) = buffer else {
                    resource.post_error(frame::Error::NoBuffer, "there is no buffer");
                    return;
                };
                let now = app.now();
                let outdated = data.outdated.lock().map(|mut o| std::mem::take(&mut *o));
                let sessions = &mut app.capture.sessions;
                let session = sessions.iter_mut().find(|s| s.resource == data.session);
                let Some((session, source)) = session.and_then(|s| {
                    let source = s.source.clone()?;
                    Some((s, source))
                }) else {
                    resource.failed(FailureReason::Stopped);
                    return;
                };
                let pointer = session.pointer;
                let wait = std::mem::replace(&mut session.started, true);
                let owner = Owner::Session(data.session.clone());
                let recording = app.capture.recording(owner, now);
                app.capture.requests.push(Request {
                    recording,
                    outdated: outdated.map_or(Outdated::Everything, Outdated::Areas),
                    frame: Frame::Ext(resource.clone()),
                    buffer,
                    source,
                    pointer,
                    wait,
                });
            }
            _ => {}
        }
    }
}
