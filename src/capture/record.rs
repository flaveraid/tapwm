//! Offscreen rendering and shared-memory copy pipeline for screen and window captures.

use std::{collections::HashMap, error::Error};

use smithay::{
    backend::{
        allocator::{dmabuf::Dmabuf, Buffer as _},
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
    reexports::wayland_server::protocol::wl_buffer::WlBuffer,
    utils::{Buffer, Physical, Point, Rectangle, Size, Transform},
    wayland::{
        dmabuf::get_dmabuf,
        shm::{with_buffer_contents, with_buffer_contents_mut, BufferData},
    },
};

use super::{Area, Outdated, Source, BYTES, FORMAT, GPU_FORMAT, MOST_AREAS};
use crate::{
    closing::{KeepTexture, Pictures},
    explicit_sync::Held,
    render::{self, Drawable, PointerIn},
    scene::Scene,
};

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

/// Elements with the corner of the picture at the origin.
type Content<R> = (Vec<Element<R>>, Layout);

/// What to draw for `source`, with its corner at the origin.
fn content<R>(
    scene: &Scene,
    renderer: &mut R,
    pictures: &mut Pictures<R::TextureId>,
    source: &Source,
    pointer: bool,
) -> Result<Content<R>, Box<dyn Error>>
where
    R: Renderer + ImportAll + ImportMem + KeepTexture,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let monitor = scene.monitor;
    let output = monitor.output.as_ref().ok_or("no output")?;
    let scale = output.current_scale().fractional_scale();
    let (elements, corner, size, turn) = match source {
        Source::Screen(_, area) => {
            let pointer = if pointer {
                PointerIn::Picture
            } else {
                PointerIn::Nothing
            };
            let whole = output.current_mode().ok_or("no mode")?.size;
            let turn = monitor.rotation.current();
            let elements = render::elements(scene, renderer, pictures, pointer, false);
            let corner = turn.transform_rect_in(*area, &whole).loc;
            (elements, corner, area.size, turn)
        }
        Source::Window(window) => {
            let size = source.size_on(monitor).ok_or("the window is gone")?;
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
        background: scene.colors.background,
    };
    Ok((elements, layout))
}

fn in_buffer(area: Area) -> Rectangle<i32, Buffer> {
    Rectangle::new(
        (area.loc.x, area.loc.y).into(),
        (area.size.w, area.size.h).into(),
    )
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
    pub(super) recording: u64,
    pub source: &'a Source,
    pub(super) pointer: bool,
    /// Take none if nothing changed since the last one.
    pub(super) wait: bool,
    pub(super) buffer: &'a WlBuffer,
    pub(super) outdated: &'a Outdated,
}

pub struct Taken {
    /// What changed since the last picture.
    pub(super) damage: Vec<Area>,
    pub(super) turn: Transform,
    /// When the graphics card is done.
    pub(super) sync: SyncPoint,
    /// What it draws the picture from.
    pub(super) held: Held,
}

/// Bring a program's buffer up to date. Returns nothing if it should wait for a change.
pub fn record<R, T>(
    scene: &Scene,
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
    let (elements, layout) = content(scene, renderer, pictures, shot.source, shot.pointer)?;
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
        held: Held::by(renderer, &elements),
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
pub(super) fn few(areas: Vec<Area>) -> Vec<Area> {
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
pub(super) fn is_suitable(buffer: &WlBuffer, size: Size<i32, Physical>) -> bool {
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
