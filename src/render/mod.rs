//! Turns a scene into a list of things to draw.

use smithay::{
    backend::renderer::{
        element::{
            memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
            solid::SolidColorRenderElement,
            surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
            utils::{CropRenderElement, RescaleRenderElement},
            AsRenderElements, Element, Id, Kind as ElementKind,
        },
        utils::CommitCounter,
        Color32F, ImportAll, ImportMem, Renderer, Texture,
    },
    desktop::{LayerSurface, PopupManager, Window},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    render_elements,
    utils::{Logical, Physical, Point, Rectangle, Scale, Size},
    wayland::{
        alpha_modifier::AlphaModifierSurfaceCachedState, compositor::SurfaceData,
        seat::WaylandFocus, shell::wlr_layer::Layer,
    },
};

use crate::{
    animation::{Kind, Pose},
    bar::Shrunk,
    closing::{KeepTexture, Pictures, Remembered, Subject},
    layers::{is_empty_page, ABOVE, BELOW},
    monitors::Monitor,
    panels::Look,
    scene::Scene,
    strip::Placed,
};

mod cursor;
mod overview;

pub use cursor::Cursor;
pub use overview::OverviewParts;

use cursor::pointer;
use overview::overview;

render_elements! {
    /// Anything tapwm can put on screen.
    pub Drawable<R> where R: ImportAll + ImportMem;
    Surface = WaylandSurfaceRenderElement<R>,
    Window = CropRenderElement<WaylandSurfaceRenderElement<R>>,
    Posed = RescaleRenderElement<WaylandSurfaceRenderElement<R>>,
    Small = CropRenderElement<RescaleRenderElement<WaylandSurfaceRenderElement<R>>>,
    Pointer = MemoryRenderBufferRenderElement<R>,
    Button = CropRenderElement<MemoryRenderBufferRenderElement<R>>,
    Closed = CropRenderElement<RescaleRenderElement<Remembered<R>>>,
    Handle = SolidColorRenderElement,
}

/// What to do with the mouse pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerIn {
    /// Draw it.
    Picture,
    /// The host desktop already draws the usual arrow.
    Host,
    /// Leave it out.
    Nothing,
}

/// Everything on a screen, topmost first.
///
/// Panels that are just `leaving` can be left out. A program that takes a picture of the
/// screen does not want the one that let the user choose an area to be in it.
pub fn elements<R>(
    scene: &Scene,
    renderer: &mut R,
    pictures: &mut Pictures<R::TextureId>,
    pointer_in: PointerIn,
    leaving: bool,
) -> Vec<Drawable<R>>
where
    R: Renderer + ImportAll + ImportMem + KeepTexture,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let monitor = scene.monitor;
    let Some(output) = monitor.output.as_ref().filter(|_| !scene.is_off) else {
        return Vec::new();
    };
    let scale = Scale::from(output.current_scale().fractional_scale());
    let mut elements = pointer(scene, renderer, scale, pointer_in);
    notes(scene, renderer, scale, &mut elements);
    if let Some(over_lock) = &scene.over_lock {
        locked(scene, renderer, over_lock, scale, &mut elements);
        return elements;
    }
    for layer in ABOVE {
        layers(scene, renderer, scale, &[layer], &mut elements);
        if leaving {
            leaving_panels(scene, renderer, pictures, scale, layer, &mut elements);
        }
    }
    if monitor.overview.is_showing() {
        overview(scene, renderer, scale, &mut elements);
    } else if let Some(shrunk) = monitor.shrunk() {
        small_strip(monitor, renderer, shrunk, scale, &mut elements);
    } else {
        strip(scene, renderer, pictures, scale, &mut elements);
    }
    layers(scene, renderer, scale, &BELOW, &mut elements);
    pictures.update(monitor, renderer);
    elements
}

/// The lock screen, with what may show over it and the wallpaper below.
fn locked<R>(
    scene: &Scene,
    renderer: &mut R,
    over_lock: &[(LayerSurface, Point<f64, Logical>)],
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let monitor = scene.monitor;
    for (layer, origin) in over_lock {
        let origin = origin.to_physical_precise_round(scale);
        elements.extend(layer.render_elements::<Drawable<R>>(renderer, origin, scale, 1.0));
    }
    let wallpaper = monitor.wallpaper_below_lock();
    let wallpaper = wallpaper.as_ref();
    let wallpaper = wallpaper.map(|(layer, origin)| (layer.wl_surface(), *origin));
    let lock_screen = monitor.lock_screen.surface().map(|s| (s, Point::default()));
    for (surface, origin) in lock_screen.into_iter().chain(wallpaper) {
        elements.extend(render_elements_from_surface_tree::<_, Drawable<R>>(
            renderer,
            surface,
            origin.to_physical_precise_round::<_, i32>(scale),
            scale,
            1.0,
            ElementKind::Unspecified,
        ));
    }
}

/// The windows of the strip at their usual size, and those that float over it.
fn strip<R>(
    scene: &Scene,
    renderer: &mut R,
    pictures: &Pictures<R::TextureId>,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let monitor = scene.monitor;
    floats(scene, renderer, pictures, scale, elements);
    for placed in monitor.strip.drawn() {
        let corner = monitor.slot(&placed).loc;
        if let Some(surface) = placed.item.wl_surface() {
            menus(renderer, scale, &surface, corner, elements);
        }
    }
    // A closed window slides out above the one that takes its place, but one that
    // shared the page stays below, so that its neighbour can grow over it.
    let below = monitor.strip.is_growing();
    if !below {
        closed_windows(scene, renderer, pictures, scale, elements);
    }
    lines(scene, scale, elements);
    for placed in monitor.strip.drawn() {
        resized_window(scene, renderer, pictures, &placed, scale, elements);
        strip_window(scene, renderer, &placed, scale, elements);
    }
    if below {
        closed_windows(scene, renderer, pictures, scale, elements);
    }
}

/// What is between the windows of the strip, and the marks on those in use.
fn lines<R>(scene: &Scene, scale: Scale<f64>, elements: &mut Vec<Drawable<R>>)
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let monitor = scene.monitor;
    let upright = !monitor.strip.is_stacked();
    for centre in monitor.strip.separators() {
        let centre = monitor.usable.loc.to_f64() + Point::from(centre);
        let (ids, is_held) = (&monitor.separator.handle, monitor.separator_drag.is_some());
        let handle = handle(scene, ids, is_held, (centre, upright), 1.0, scale);
        elements.extend(handle.map(Drawable::from));
    }
    if scene.separator_width > 0 {
        for gap in monitor.strip.gaps() {
            let corner = monitor.usable.loc.to_f64() + Point::from((gap.x, gap.y));
            let line = Rectangle::new(corner, (gap.w, gap.h).into());
            elements.push(area(line, &monitor.separator.line, scene.colors.line, scale).into());
        }
    }
    if scene.active_line_width > 0 {
        for placed in monitor.marked_windows() {
            let mut top = monitor.slot(&placed);
            top.size.h = scene.active_line_width.into();
            elements.push(area(top, scene.active_line, scene.colors.handle, scale).into());
        }
    }
}

/// What a window looked like before it got another size, while that fades.
fn resized_window<R>(
    scene: &Scene,
    renderer: &R,
    pictures: &Pictures<R::TextureId>,
    placed: &Placed<Window>,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let monitor = scene.monitor;
    let window = placed.item;
    let Some(alpha) = monitor.strip.old_look(window) else {
        return;
    };
    let slot = monitor.slot(placed);
    let subject = Subject::Window(window.clone());
    // The app does not reach further than this any more, so there the old picture
    // stays until the window is that small.
    let reach = monitor.strip.placed().find(|there| there.item == window);
    let reach = reach
        .map(|there| monitor.slot(&there).size)
        .unwrap_or_default();
    let (mut new, mut beside, mut below) = (slot, slot, slot);
    new.size.w = reach.w.min(slot.size.w);
    new.size.h = reach.h.min(slot.size.h);
    beside.loc.x += new.size.w;
    beside.size.w -= new.size.w;
    below.loc.y += new.size.h;
    below.size = (new.size.w, slot.size.h - new.size.h).into();
    let corner = slot.loc.to_physical_precise_round(scale);
    for (part, alpha) in [(beside, 1.0), (below, 1.0), (new, alpha as f32)] {
        let part = part.to_physical_precise_round(scale);
        let pieces = pictures.elements(renderer, &subject, corner, scale, alpha);
        elements.extend(cut(pieces, corner, 1.0, scale, part));
    }
}

/// A window in its slot on the strip.
fn strip_window<R>(
    scene: &Scene,
    renderer: &mut R,
    placed: &Placed<Window>,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let monitor = scene.monitor;
    let window = placed.item;
    let slot = monitor.slot(placed);
    let Some(surface) = window.wl_surface() else {
        return;
    };
    let style = scene.animations.style(Kind::WindowOpen);
    let pose = Pose::new(style, monitor.strip.opened(window), below_screen(monitor));
    // Apps can be slow to take on a new size, or refuse to get that narrow, so what
    // does not fit is cut off.
    if pose == Pose::NORMAL {
        let slot = slot.to_physical_precise_round(scale);
        let origin = monitor
            .surface_origin(placed)
            .to_physical_precise_round(scale);
        let surfaces = surfaces(renderer, &surface, origin, scale, 1.0);
        let surfaces =
            surfaces.filter_map(|part| CropRenderElement::from_element(part, scale, slot));
        elements.extend(surfaces.map(Drawable::Window));
    } else {
        small_window(renderer, window, pose.apply(slot), pose, scale, elements);
    }
}

/// How much of a surface its app lets show, from 0 to 1.
pub fn opacity(states: &SurfaceData) -> f32 {
    let mut state = states.cached_state.get::<AlphaModifierSurfaceCachedState>();
    state.current().multiplier_f32().unwrap_or(1.0)
}

type Surface<R> = WaylandSurfaceRenderElement<R>;

fn surfaces<R>(
    renderer: &mut R,
    surface: &WlSurface,
    origin: Point<i32, Physical>,
    scale: Scale<f64>,
    alpha: f32,
) -> impl Iterator<Item = Surface<R>>
where
    R: Renderer + ImportAll,
    R::TextureId: Clone + 'static,
{
    let kind = ElementKind::Unspecified;
    render_elements_from_surface_tree::<R, Surface<R>>(
        renderer, surface, origin, scale, alpha, kind,
    )
    .into_iter()
}

/// How far down windows go that slide off the screen.
fn below_screen(monitor: &Monitor) -> Point<f64, Logical> {
    (
        0.0,
        f64::from(monitor.output_size().h - monitor.usable.loc.y),
    )
        .into()
}

/// Panels and wallpaper, with those that are coming in on their way.
fn layers<R>(
    scene: &Scene,
    renderer: &mut R,
    scale: Scale<f64>,
    wanted: &[Layer],
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let monitor = scene.monitor;
    for (layer, origin) in monitor.layers(wanted) {
        if monitor.overview.is_showing() && is_empty_page(layer.wl_surface()) {
            // It would show between the windows.
            continue;
        }
        match monitor.panels.look(&layer, scene.animations) {
            Look::Normal => {
                let corner = origin;
                let origin = origin.to_physical_precise_round(scale);
                menus(renderer, scale, layer.wl_surface(), corner, elements);
                let parts = surfaces(renderer, layer.wl_surface(), origin, scale, 1.0);
                elements.extend(parts.map(Drawable::Surface));
            }
            Look::Posed(pose) => {
                let place = Rectangle::new(origin, layer.bbox().size.to_f64());
                let corner = pose.apply(place).loc.to_physical_precise_round(scale);
                let parts =
                    layer.render_elements::<Surface<R>>(renderer, corner, scale, pose.alpha);
                elements.extend(parts.into_iter().map(|part| {
                    Drawable::Posed(RescaleRenderElement::from_element(part, corner, pose.zoom))
                }));
            }
            Look::Gone => continue,
        }
        // The bar has holes for these.
        for preview in monitor.bar.previews_on(layer.wl_surface()) {
            let size = preview.window.geometry().size.to_f64();
            let mut place = preview.place;
            place.loc += origin;
            let mut pose = Pose::NORMAL;
            pose.zoom = (place.size.w / size.w.max(1.0)).max(place.size.h / size.h.max(1.0));
            small_window(renderer, &preview.window, place, pose, scale, elements);
        }
    }
}

/// The windows of the strip and those that float over it, while a bar takes room from them.
fn small_strip<R>(
    monitor: &Monitor,
    renderer: &mut R,
    shrunk: Shrunk,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let screen = Rectangle::from_size(monitor.output_size()).to_f64();
    let mut pose = Pose::NORMAL;
    pose.zoom = shrunk.zoom;
    for (page, windows) in monitor.overview_pages().into_iter().enumerate() {
        for (window, place) in windows {
            let place = shrunk.place(page, place);
            if place.overlaps(screen) {
                small_window(renderer, &window, place, pose, scale, elements);
            }
        }
    }
}

/// The last pictures of panels that have just gone.
fn leaving_panels<R>(
    scene: &Scene,
    renderer: &R,
    pictures: &Pictures<R::TextureId>,
    scale: Scale<f64>,
    layer: Layer,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    for (panel, place, pose) in scene.monitor.panels.leaving(layer, scene.animations) {
        let subject = Subject::Panel(panel.clone());
        picture(renderer, pictures, scale, &subject, place, pose, elements);
    }
}

fn closed_windows<R>(
    scene: &Scene,
    renderer: &R,
    pictures: &Pictures<R::TextureId>,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let monitor = scene.monitor;
    let style = scene.animations.style(Kind::WindowClose);
    for (placed, left) in monitor.strip.closing() {
        let pose = Pose::new(style, left, below_screen(monitor));
        let subject = Subject::Window(placed.item.clone());
        let slot = monitor.slot(&placed);
        picture(renderer, pictures, scale, &subject, slot, pose, elements);
    }
}

/// Something as it was last seen, which is normally at `place`.
fn picture<R>(
    renderer: &R,
    pictures: &Pictures<R::TextureId>,
    scale: Scale<f64>,
    subject: &Subject,
    place: Rectangle<f64, Logical>,
    pose: Pose,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let place = pose.apply(place);
    let corner = place.loc.to_physical_precise_round(scale);
    let place = place.to_physical_precise_round(scale);
    let pieces = pictures.elements(renderer, subject, corner, scale, pose.alpha);
    elements.extend(cut(pieces, corner, pose.zoom, scale, place));
}

/// Zoom the pieces of a picture around `corner` and leave out what is not in `area`.
fn cut<R>(
    pieces: Vec<Remembered<R>>,
    corner: Point<i32, Physical>,
    zoom: f64,
    scale: Scale<f64>,
    area: Rectangle<i32, Physical>,
) -> impl Iterator<Item = Drawable<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    pieces
        .into_iter()
        .map(move |piece| RescaleRenderElement::from_element(piece, corner, zoom))
        .filter_map(move |piece| CropRenderElement::from_element(piece, scale, area))
        .map(Drawable::Closed)
}

/// A window at `place`, zoomed to fit by `pose`.
fn small_window<R>(
    renderer: &mut R,
    window: &Window,
    place: Rectangle<f64, Logical>,
    pose: Pose,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    small_window_in(renderer, window, (place, place), pose, scale, elements);
}

/// The same, where only what is in a second area shows.
fn small_window_in<R>(
    renderer: &mut R,
    window: &Window,
    (place, clip): (Rectangle<f64, Logical>, Rectangle<f64, Logical>),
    pose: Pose,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let Some(surface) = window.wl_surface() else {
        return;
    };
    // Shrinking keeps this corner where it is.
    let corner = place.loc.to_physical_precise_round(scale);
    let origin = place.loc - window.geometry().loc.to_f64();
    let origin = origin.to_physical_precise_round(scale);
    let place = clip.to_physical_precise_round(scale);
    let parts = surfaces(renderer, &surface, origin, scale, pose.alpha)
        .map(|part| RescaleRenderElement::from_element(part, corner, pose.zoom))
        .filter_map(|part| CropRenderElement::from_element(part, scale, place))
        // Parts can get so small that nothing is left, which not every renderer can draw.
        .filter(|part| !part.geometry(scale).is_empty());
    elements.extend(parts.map(Drawable::Small));
}

fn area(
    place: Rectangle<f64, Logical>,
    id: &Id,
    color: Color32F,
    scale: Scale<f64>,
) -> SolidColorRenderElement {
    SolidColorRenderElement::new(
        id.clone(),
        place.to_physical_precise_round(scale),
        // It has no way to tell that only the colour changed.
        CommitCounter::from(color_number(color)),
        color,
        ElementKind::Unspecified,
    )
}

/// A different number for each color.
fn color_number(color: Color32F) -> usize {
    color
        .components()
        .iter()
        .fold(0, |number, part| number << 10 | (part * 1000.0) as usize)
}

/// Lines around a place, just outside it.
fn frame<R>(
    place: Rectangle<f64, Logical>,
    width: f64,
    color: Color32F,
    ids: &[Id; 4],
    scale: Scale<f64>,
) -> [Drawable<R>; 4]
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + 'static,
{
    let Size { w, h, .. } = place.size;
    let edges = [
        ((-width, -width), (w + 2.0 * width, width)),
        ((-width, h), (w + 2.0 * width, width)),
        ((-width, 0.0), (width, h)),
        ((w, 0.0), (width, h)),
    ];
    std::array::from_fn(|side| {
        let (offset, size) = edges[side];
        let edge = Rectangle::new(place.loc + Point::from(offset), size.into());
        area(edge, &ids[side], color, scale).into()
    })
}

/// Size of the handle on the separator and above a floating window in logical pixels, idle
/// and while dragged. It lies on its side unless it is upright.
const HANDLE: (i32, i32) = (6, 64);
const HANDLE_HELD: (i32, i32) = (10, 96);

/// What to drag a floating window or the separator by, with an outline so that it stands out
/// from any app.
fn handle(
    scene: &Scene,
    ids: &[Id; 2],
    is_held: bool,
    (centre, upright): (Point<f64, Logical>, bool),
    alpha: f32,
    scale: Scale<f64>,
) -> [SolidColorRenderElement; 2] {
    let ((thickness, length), color) = if is_held {
        (HANDLE_HELD, scene.colors.handle_held)
    } else {
        (HANDLE, scene.colors.handle)
    };
    let size = if upright {
        (thickness, length)
    } else {
        (length, thickness)
    };
    let size = Size::<i32, Logical>::from(size).to_f64();
    let rim = Point::from((1.0, 1.0));
    let corner = centre - size.downscale(2.0).to_point();
    let outline = Rectangle::new(corner - rim, size + Size::from((2.0, 2.0)));
    let [inner, outer] = ids;
    [
        area(Rectangle::new(corner, size), inner, color * alpha, scale),
        area(outline, outer, scene.colors.line * alpha, scale),
    ]
}

struct Overlay<'a> {
    surface: &'a WlSurface,
    place: Rectangle<f64, Logical>,
    inset: Point<i32, Logical>,
    shown: f64,
    is_plain: bool,
    is_held: bool,
    outline: &'a [Id; 4],
    handle: &'a [Id; 2],
}

fn draw_overlay<R>(
    scene: &Scene,
    renderer: &mut R,
    scale: Scale<f64>,
    overlay: Overlay<'_>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let monitor = scene.monitor;
    let style = scene.animations.style(Kind::WindowOpen);
    menus(
        renderer,
        scale,
        overlay.surface,
        overlay.place.loc,
        elements,
    );
    let pose = Pose::new(style, overlay.shown, below_screen(monitor));
    let place = pose.apply(overlay.place);
    let centre = (monitor.handle_of(place), false);
    let handle = handle(
        scene,
        overlay.handle,
        overlay.is_held,
        centre,
        pose.alpha,
        scale,
    );
    elements.extend(handle.map(Drawable::from));
    if overlay.is_plain {
        let color = scene.colors.line * pose.alpha;
        elements.extend(frame(place, 1.0, color, overlay.outline, scale));
    }
    let corner = place.loc.to_physical_precise_round(scale);
    let origin = (place.loc - overlay.inset.to_f64()).to_physical_precise_round(scale);
    let parts = surfaces(renderer, overlay.surface, origin, scale, pose.alpha);
    elements.extend(parts.map(|part| {
        if pose.zoom == 1.0 {
            return Drawable::Surface(part);
        }
        Drawable::Posed(RescaleRenderElement::from_element(part, corner, pose.zoom))
    }));
}

fn draw_closing_overlays<R>(
    scene: &Scene,
    renderer: &mut R,
    pictures: &Pictures<R::TextureId>,
    scale: Scale<f64>,
    closing: impl Iterator<Item = (Subject, Rectangle<f64, Logical>, f64)>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let style = scene.animations.style(Kind::WindowClose);
    for (subject, place, left) in closing {
        let pose = Pose::new(style, left, below_screen(scene.monitor));
        picture(renderer, pictures, scale, &subject, place, pose, elements);
    }
}

/// Dialogs and other windows that float over the strip, with their menus.
fn floats<R>(
    scene: &Scene,
    renderer: &mut R,
    pictures: &Pictures<R::TextureId>,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let monitor = scene.monitor;
    for float in monitor.visible_floats() {
        let window = float.window;
        let Some(surface) = window.wl_surface() else {
            continue;
        };
        let geometry = window.geometry();
        let overlay = Overlay {
            surface: &surface,
            place: float.place,
            inset: geometry.loc,
            shown: float.shown,
            // Apps that draw a shadow stand out without this.
            is_plain: geometry == window.bbox(),
            is_held: monitor.is_float_held(window),
            outline: float.outline,
            handle: float.handle,
        };
        draw_overlay(scene, renderer, scale, overlay, elements);
    }
    let closing = monitor
        .closing_floats()
        .map(|(window, place, left)| (Subject::Window(window.clone()), place, left));
    draw_closing_overlays(scene, renderer, pictures, scale, closing, elements);
}

fn buffer_element<R>(
    renderer: &mut R,
    loc: Point<f64, Physical>,
    buffer: &MemoryRenderBuffer,
    alpha: Option<f32>,
    kind: ElementKind,
) -> Option<MemoryRenderBufferRenderElement<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    MemoryRenderBufferRenderElement::from_buffer(renderer, loc, buffer, alpha, None, None, kind)
        .ok()
}

fn picture_of<R>(
    renderer: &mut R,
    picture: &MemoryRenderBuffer,
    corner: Point<f64, Logical>,
    alpha: f32,
    scale: Scale<f64>,
) -> Option<MemoryRenderBufferRenderElement<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let loc = corner.to_physical_precise_round::<_, i32>(scale).to_f64();
    buffer_element(
        renderer,
        loc,
        picture,
        Some(alpha),
        ElementKind::Unspecified,
    )
}

/// Menus of a window with its corner at `corner`. They may reach outside it.
fn menus<R>(
    renderer: &mut R,
    scale: Scale<f64>,
    surface: &WlSurface,
    corner: Point<f64, Logical>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    for (popup, offset) in PopupManager::popups_for_surface(surface) {
        let origin = corner + (offset - popup.geometry().loc).to_f64();
        let origin = origin.to_physical_precise_round(scale);
        let parts = surfaces(renderer, popup.wl_surface(), origin, scale, 1.0);
        elements.extend(parts.map(Drawable::Surface));
    }
}

/// The parts of the separators, to tell what changed.
#[derive(Debug)]
pub struct Separator {
    line: Id,
    handle: [Id; 2],
}

impl Default for Separator {
    fn default() -> Self {
        Self {
            line: Id::new(),
            handle: [Id::new(), Id::new()],
        }
    }
}

/// One window with its corner at the origin, and without its menus.
pub fn window_elements<R>(renderer: &mut R, window: &Window, scale: Scale<f64>) -> Vec<Drawable<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let Some(surface) = window.wl_surface() else {
        return Vec::new();
    };
    let corner = Point::<f64, Logical>::default() - window.geometry().loc.to_f64();
    let corner = corner.to_physical_precise_round(scale);
    render_elements_from_surface_tree(
        renderer,
        &surface,
        corner,
        scale,
        1.0,
        ElementKind::Unspecified,
    )
}

/// Dots below the fingers, which shortcut a gesture sent, and what is wrong with the settings.
fn notes<R>(scene: &Scene, renderer: &mut R, scale: Scale<f64>, elements: &mut Vec<Drawable<R>>)
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    for note in &scene.notes {
        let alpha = note.alpha as f32;
        let note = picture_of(renderer, note.picture, note.corner, alpha, scale);
        elements.extend(note.map(Drawable::Pointer));
    }
}
