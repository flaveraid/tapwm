//! Turns the current state into a list of things to draw.

use std::{collections::HashMap, sync::Mutex};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                solid::SolidColorRenderElement,
                surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
                texture::TextureRenderElement,
                utils::{CropRenderElement, Relocate, RelocateRenderElement, RescaleRenderElement},
                AsRenderElements, Element, Id, Kind as ElementKind,
            },
            utils::CommitCounter,
            Color32F, ImportAll, ImportMem, Renderer, RendererSuper, Texture,
        },
    },
    desktop::{PopupManager, Window},
    input::pointer::{CursorImageAttributes, CursorImageStatus},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    render_elements,
    utils::{IsAlive, Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::{compositor::with_states, seat::WaylandFocus, shell::wlr_layer::Layer},
};

use crate::{
    animation::{Kind, Pose},
    bar::Shrunk,
    blur::{Blur, Placed, Wish},
    closing::{KeepTexture, Pictures, Subject},
    labels::{self, Label, Named},
    layers::{is_empty_page, ABOVE, BELOW},
    monitors::MonitorId,
    overview::Group,
    panels::Look,
    state::App,
};

render_elements! {
    /// Anything tapwm can put on screen.
    pub Drawable<R> where R: ImportAll + ImportMem;
    Surface = WaylandSurfaceRenderElement<R>,
    Window = CropRenderElement<WaylandSurfaceRenderElement<R>>,
    Posed = RescaleRenderElement<WaylandSurfaceRenderElement<R>>,
    Small = CropRenderElement<RescaleRenderElement<WaylandSurfaceRenderElement<R>>>,
    Before = RescaleRenderElement<MemoryRenderBufferRenderElement<R>>,
    Pointer = MemoryRenderBufferRenderElement<R>,
    Button = CropRenderElement<MemoryRenderBufferRenderElement<R>>,
    Closed = CropRenderElement<
        RescaleRenderElement<TextureRenderElement<<R as RendererSuper>::TextureId>>,
    >,
    Handle = SolidColorRenderElement,
    Blur = Blur<<R as RendererSuper>::TextureId>,
}

/// Anything that a monitor shows which mirrors the tablet.
pub type Mirrored<R> = CropRenderElement<RelocateRenderElement<RescaleRenderElement<Drawable<R>>>>;

/// Fit what is on this screen into the middle of one of size `to`.
pub fn mirror<R>(app: &App, elements: Vec<Drawable<R>>, to: Size<i32, Physical>) -> Vec<Mirrored<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let Some((output, mode)) = app
        .monitor
        .output
        .as_ref()
        .and_then(|output| Some((output, output.current_mode()?)))
    else {
        return Vec::new();
    };
    let scale = Scale::from(output.current_scale().fractional_scale());
    // The tablet may be turned.
    let from = output.current_transform().transform_size(mode.size);
    let place = fit(from, to);
    let zoom = f64::from(place.size.w) / f64::from(from.w.max(1));
    let fitted = elements.into_iter().filter_map(|element| {
        let element = RescaleRenderElement::from_element(element, Point::default(), zoom);
        let element = RelocateRenderElement::from_element(element, place.loc, Relocate::Relative);
        CropRenderElement::from_element(element, scale, place)
    });
    fitted.collect()
}

/// The largest place in the middle of `to` with the shape of `from`.
fn fit(from: Size<i32, Physical>, to: Size<i32, Physical>) -> Rectangle<i32, Physical> {
    let ratio = |to: i32, from: i32| f64::from(to) / f64::from(from.max(1));
    let zoom = ratio(to.w, from.w).min(ratio(to.h, from.h));
    let size = from.to_f64().upscale(zoom).to_i32_round();
    let corner = (to - size).downscale(2).to_point();
    Rectangle::new(corner, size)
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

/// Everything on screen, topmost first.
///
/// Panels that are just `leaving` can be left out. A program that takes a picture of the
/// screen does not want the one that let the user choose an area to be in it.
pub fn elements<R>(
    app: &App,
    renderer: &mut R,
    pictures: &mut Pictures<R::TextureId>,
    pointer_in: PointerIn,
    leaving: bool,
) -> Vec<Drawable<R>>
where
    R: Renderer + ImportAll + ImportMem + KeepTexture,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let Some((output, mode)) = app
        .monitor
        .output
        .as_ref()
        .and_then(|output| Some((output, output.current_mode()?)))
    else {
        return Vec::new();
    };
    let scale = Scale::from(output.current_scale().fractional_scale());
    let _span = tap_profile::span("scene");
    let mut elements = scene(app, renderer, pictures, scale, pointer_in, leaving);
    let size = output.current_transform().transform_size(mode.size);
    let background = app.colors.background;
    let blurs = &mut pictures.blurs;
    blurs.fill(renderer, &mut elements, size, scale, background);
    elements
}

/// The same, where blurred backgrounds are not known yet.
fn scene<R>(
    app: &App,
    renderer: &mut R,
    pictures: &mut Pictures<R::TextureId>,
    scale: Scale<f64>,
    pointer_in: PointerIn,
    leaving: bool,
) -> Vec<Drawable<R>>
where
    R: Renderer + ImportAll + ImportMem + KeepTexture,
    R::TextureId: Texture + Clone + Send + 'static,
{
    if app.screen.is_off() {
        return Vec::new();
    }
    let mut elements = pointer(app, renderer, scale, pointer_in);
    touches(app, renderer, scale, &mut elements);
    shortcut_label(app, renderer, scale, &mut elements);
    if let Some((picture, alpha)) = app.monitor.rotation.before() {
        let before = buffer_element(
            renderer,
            Point::default(),
            picture,
            Some(alpha as f32),
            ElementKind::Unspecified,
        );
        // It has as many pixels as the screen, so undo the scale.
        let shrink = Scale::from((1.0 / scale.x, 1.0 / scale.y));
        let before = before
            .map(|before| RescaleRenderElement::from_element(before, Point::default(), shrink));
        elements.extend(before.map(Drawable::Before));
    }
    problems(app, renderer, scale, &mut elements);
    if app.lock.is_covered() {
        for (layer, origin) in app.layers_over_lock() {
            let origin = origin.to_physical_precise_round(scale);
            elements.extend(layer.render_elements::<Drawable<R>>(renderer, origin, scale, 1.0));
            elements.extend(blur(layer.wl_surface(), Placed::plain(origin), scale));
        }
        let wallpaper = app.wallpaper_below_lock();
        let wallpaper = wallpaper.as_ref();
        let wallpaper = wallpaper.map(|(layer, origin)| (layer.wl_surface(), *origin));
        let lock_screen = app
            .monitor
            .lock_screen
            .surface()
            .map(|s| (s, Point::default()));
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
        return elements;
    }
    for layer in ABOVE {
        layers(app, renderer, scale, &[layer], &mut elements);
        if leaving {
            leaving_panels(app, renderer, pictures, scale, layer, &mut elements);
        }
    }
    pips(app, renderer, pictures, scale, &mut elements);
    if app.monitor.overview.is_showing() {
        overview(app, renderer, scale, &mut elements);
        layers(app, renderer, scale, &BELOW, &mut elements);
        pictures.update(app, renderer);
        return elements;
    }
    if let Some(shrunk) = app.shrunk() {
        small_strip(app, renderer, shrunk, scale, &mut elements);
        layers(app, renderer, scale, &BELOW, &mut elements);
        pictures.update(app, renderer);
        return elements;
    }
    floats(app, renderer, pictures, scale, &mut elements);
    for placed in app.monitor.strip.drawn() {
        let corner = app.slot(&placed).loc;
        if let Some(surface) = placed.item.wl_surface() {
            menus(renderer, scale, &surface, corner, &mut elements);
        }
    }
    // A closed window slides out above the one that takes its place, but one that
    // shared the page stays below, so that its neighbour can grow over it.
    let below = app.monitor.strip.is_growing();
    if !below {
        closed_windows(app, renderer, pictures, scale, &mut elements);
    }
    let upright = !app.monitor.strip.is_stacked();
    for centre in app.monitor.strip.separators() {
        let centre = app.monitor.usable.loc.to_f64() + Point::from(centre);
        let (ids, is_held) = (
            &app.monitor.separator.handle,
            app.monitor.separator_drag.is_some(),
        );
        let handle = handle(app, ids, is_held, (centre, upright), 1.0, scale);
        elements.extend(handle.map(Drawable::from));
    }
    if app.config.separator_width > 0 {
        for gap in app.monitor.strip.gaps() {
            let corner = app.monitor.usable.loc.to_f64() + Point::from((gap.x, gap.y));
            let line = Rectangle::new(corner, (gap.w, gap.h).into());
            elements.push(area(line, &app.monitor.separator.line, app.colors.line, scale).into());
        }
    }
    if app.config.active_line_width > 0 {
        for placed in app.marked_windows() {
            let mut top = app.slot(&placed);
            top.size.h = app.config.active_line_width.into();
            elements.push(area(top, &app.active_line, app.colors.handle, scale).into());
        }
    }
    let style = app.config.animations.style(Kind::WindowOpen);
    for placed in app.monitor.strip.drawn() {
        let window = placed.item;
        let slot = app.slot(&placed);
        if let Some(alpha) = app.monitor.strip.old_look(window) {
            let subject = Subject::Window(window.clone());
            // The app does not reach further than this any more, so there the old picture
            // stays until the window is that small.
            let reach = app
                .monitor
                .strip
                .placed()
                .find(|there| there.item == window);
            let reach = reach.map(|there| app.slot(&there).size).unwrap_or_default();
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
        let Some(surface) = window.wl_surface() else {
            continue;
        };
        let pose = Pose::new(style, app.monitor.strip.opened(window), below_screen(app));
        // Apps can be slow to take on a new size, or refuse to get that narrow, so what
        // does not fit is cut off.
        if pose == Pose::NORMAL {
            let slot = slot.to_physical_precise_round(scale);
            let origin = app.surface_origin(&placed).to_physical_precise_round(scale);
            let surfaces = surfaces(renderer, &surface, origin, scale, 1.0);
            let surfaces =
                surfaces.filter_map(|part| CropRenderElement::from_element(part, scale, slot));
            elements.extend(surfaces.map(Drawable::Window));
            let mut placed = Placed::plain(origin);
            placed.clip = Some(slot);
            elements.extend(blur(&surface, placed, scale));
        } else {
            small_window(
                renderer,
                window,
                pose.apply(slot),
                pose,
                scale,
                &mut elements,
            );
        }
    }
    if below {
        closed_windows(app, renderer, pictures, scale, &mut elements);
    }
    layers(app, renderer, scale, &BELOW, &mut elements);
    pictures.update(app, renderer);
    elements
}

type Surface<R> = WaylandSurfaceRenderElement<R>;

/// The blurred background of a surface, if it wants one. This goes right below the surface.
fn blur<R>(surface: &WlSurface, placed: Placed, scale: Scale<f64>) -> Option<Drawable<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + 'static,
{
    let wish = Wish::of(surface)?;
    Some(Drawable::Blur(Blur::new(&wish, placed, scale)))
}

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
fn below_screen(app: &App) -> Point<f64, Logical> {
    (
        0.0,
        f64::from(app.output_size().h - app.monitor.usable.loc.y),
    )
        .into()
}

/// Panels and wallpaper, with those that are coming in on their way.
fn layers<R>(
    app: &App,
    renderer: &mut R,
    scale: Scale<f64>,
    wanted: &[Layer],
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    for (layer, origin) in app.layers(wanted) {
        if app.monitor.overview.is_showing() && is_empty_page(layer.wl_surface()) {
            // It would show between the windows.
            continue;
        }
        match app.monitor.panels.look(&layer, &app.config.animations) {
            Look::Normal => {
                let corner = origin;
                let origin = origin.to_physical_precise_round(scale);
                menus(renderer, scale, layer.wl_surface(), corner, elements);
                let parts = surfaces(renderer, layer.wl_surface(), origin, scale, 1.0);
                elements.extend(parts.map(Drawable::Surface));
                elements.extend(blur(layer.wl_surface(), Placed::plain(origin), scale));
            }
            Look::Posed(pose) => {
                let place = Rectangle::new(origin, layer.bbox().size.to_f64());
                let corner = pose.apply(place).loc.to_physical_precise_round(scale);
                let parts =
                    layer.render_elements::<Surface<R>>(renderer, corner, scale, pose.alpha);
                elements.extend(parts.into_iter().map(|part| {
                    Drawable::Posed(RescaleRenderElement::from_element(part, corner, pose.zoom))
                }));
                let mut placed = Placed::plain(corner);
                (placed.zoom, placed.alpha) = (pose.zoom, pose.alpha);
                elements.extend(blur(layer.wl_surface(), placed, scale));
            }
            Look::Gone => continue,
        }
        // The bar has holes for these.
        for preview in app.monitor.bar.previews_on(layer.wl_surface()) {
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
    app: &App,
    renderer: &mut R,
    shrunk: Shrunk,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let screen = Rectangle::from_size(app.output_size()).to_f64();
    let mut pose = Pose::NORMAL;
    pose.zoom = shrunk.zoom;
    for (page, windows) in app.overview_pages().into_iter().enumerate() {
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
    app: &App,
    renderer: &R,
    pictures: &Pictures<R::TextureId>,
    scale: Scale<f64>,
    layer: Layer,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    for (panel, place, pose) in app.monitor.panels.leaving(layer, &app.config.animations) {
        let subject = Subject::Panel(panel.clone());
        picture(renderer, pictures, scale, &subject, place, pose, elements);
    }
}

fn closed_windows<R>(
    app: &App,
    renderer: &R,
    pictures: &Pictures<R::TextureId>,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let style = app.config.animations.style(Kind::WindowClose);
    for (placed, left) in app.monitor.strip.closing() {
        let pose = Pose::new(style, left, below_screen(app));
        let subject = Subject::Window(placed.item.clone());
        let slot = app.slot(&placed);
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
    if let Some(wish) = pictures.blur(subject) {
        let placed = Placed {
            origin: corner,
            fixed: corner,
            zoom: pose.zoom,
            alpha: pose.alpha,
            clip: Some(place),
        };
        elements.push(Drawable::Blur(Blur::new(wish, placed, scale)));
    }
}

/// Zoom the pieces of a picture around `corner` and leave out what is not in `area`.
fn cut<R>(
    pieces: Vec<TextureRenderElement<R::TextureId>>,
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
    let placed = Placed {
        origin,
        fixed: corner,
        zoom: pose.zoom,
        alpha: pose.alpha,
        clip: Some(place),
    };
    elements.extend(blur(&surface, placed, scale));
}

/// How dark the wallpaper gets behind the overview.
const SHADE: f64 = 0.5;
/// Width of the frame around the window that has focus, in logical pixels.
const FRAME: f64 = 3.0;

/// The parts of the overview that are not windows, which need to be told apart to only
/// draw what changed.
#[derive(Debug)]
pub struct OverviewParts {
    shade: Id,
    blur: Id,
    frame: [Id; 4],
    /// The backgrounds of other screens, and the frames around them.
    zones: HashMap<MonitorId, (Id, [Id; 4])>,
}

fn new_ids() -> [Id; 4] {
    std::array::from_fn(|_| Id::new())
}

impl OverviewParts {
    /// Have what is needed to draw these.
    pub fn prepare(&mut self, groups: &[Group<Window>]) {
        for group in groups.iter().skip(1) {
            let new = || (Id::new(), new_ids());
            self.zones.entry(group.monitor).or_insert_with(new);
        }
    }
}

impl Default for OverviewParts {
    fn default() -> Self {
        Self {
            shade: Id::new(),
            blur: Id::new(),
            frame: new_ids(),
            zones: HashMap::new(),
        }
    }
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
    app: &App,
    ids: &[Id; 2],
    is_held: bool,
    (centre, upright): (Point<f64, Logical>, bool),
    alpha: f32,
    scale: Scale<f64>,
) -> [SolidColorRenderElement; 2] {
    let ((thickness, length), color) = if is_held {
        (HANDLE_HELD, app.colors.handle_held)
    } else {
        (HANDLE, app.colors.handle)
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
        area(outline, outer, app.colors.line * alpha, scale),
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
    with_blur: bool,
}

fn draw_overlay<R>(
    app: &App,
    renderer: &mut R,
    scale: Scale<f64>,
    there: f32,
    overlay: Overlay<'_>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let style = app.config.animations.style(Kind::WindowOpen);
    menus(
        renderer,
        scale,
        overlay.surface,
        overlay.place.loc,
        elements,
    );
    let mut pose = Pose::new(style, overlay.shown, below_screen(app));
    pose.alpha *= there;
    let place = pose.apply(overlay.place);
    let centre = (app.handle_of(place), false);
    let handle = handle(
        app,
        overlay.handle,
        overlay.is_held,
        centre,
        pose.alpha,
        scale,
    );
    elements.extend(handle.map(Drawable::from));
    if overlay.is_plain {
        let color = app.colors.line * pose.alpha;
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
    if overlay.with_blur {
        let placed = Placed {
            origin,
            fixed: corner,
            zoom: pose.zoom,
            alpha: pose.alpha,
            clip: None,
        };
        elements.extend(blur(overlay.surface, placed, scale));
    }
}

fn draw_closing_overlays<R>(
    app: &App,
    renderer: &mut R,
    pictures: &Pictures<R::TextureId>,
    scale: Scale<f64>,
    there: f32,
    closing: impl Iterator<Item = (Subject, Rectangle<f64, Logical>, f64)>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let style = app.config.animations.style(Kind::WindowClose);
    for (subject, place, left) in closing {
        let mut pose = Pose::new(style, left, below_screen(app));
        pose.alpha *= there;
        picture(renderer, pictures, scale, &subject, place, pose, elements);
    }
}

/// Dialogs and other windows that float over the strip, with their menus.
fn floats<R>(
    app: &App,
    renderer: &mut R,
    pictures: &Pictures<R::TextureId>,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    for float in app.visible_floats() {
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
            is_held: app.is_float_held(window),
            outline: float.outline,
            handle: float.handle,
            with_blur: true,
        };
        draw_overlay(app, renderer, scale, 1.0, overlay, elements);
    }
    let closing = app
        .closing_floats()
        .map(|(window, place, left)| (Subject::Window(window.clone()), place, left));
    draw_closing_overlays(app, renderer, pictures, scale, 1.0, closing, elements);
}

/// Picture-in-picture windows, with their menus. They make way for the overview.
fn pips<R>(
    app: &App,
    renderer: &mut R,
    pictures: &Pictures<R::TextureId>,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let there = 1.0 - app.monitor.overview.shade(app.now()) as f32;
    if there <= 0.0 {
        return;
    }
    for pip in app.visible_pips() {
        let overlay = Overlay {
            surface: pip.surface,
            place: pip.place,
            inset: pip.inset,
            shown: pip.shown,
            is_plain: pip.is_plain,
            is_held: pip.is_held,
            outline: pip.outline,
            handle: pip.handle,
            with_blur: false,
        };
        draw_overlay(app, renderer, scale, there, overlay, elements);
    }
    let closing = app
        .closing_pips()
        .map(|(surface, place, left)| (Subject::Pip(surface.clone()), place, left));
    draw_closing_overlays(app, renderer, pictures, scale, there, closing, elements);
}

/// All windows at once, small.
fn overview<R>(app: &App, renderer: &mut R, scale: Scale<f64>, elements: &mut Vec<Drawable<R>>)
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let now = app.now();
    let shade = app.monitor.overview.shade(now) as f32;
    let focused = app.focused_window();
    let screen = Rectangle::from_size(app.output_size().to_f64());
    for shown in app.monitor.overview.placed(now) {
        let (window, place) = (shown.item, shown.place);
        // Most of a long row is somewhere else.
        let Some(clip) = place.intersection(shown.clip.unwrap_or(screen)) else {
            continue;
        };
        let is_whole = shown.clip.is_none() || clip == place;
        if focused == Some(window) && is_whole {
            let ids = &app.overview_parts.frame;
            elements.extend(frame(place, FRAME, app.colors.frame * shade, ids, scale));
        }
        let mut below = place.loc.y + place.size.h + labels::GAP;
        if app.is_above_another(window) {
            // The name would be on the other one there.
            below -= app.config.overview.room();
        }
        let named = Named::Window(window.clone());
        if is_whole {
            let at = (place, below);
            name(app, renderer, &named, at, shade, scale, elements);
        }
        let mut pose = Pose::NORMAL;
        pose.zoom = shown.zoom;
        pose.alpha = shown.alpha as f32;
        small_window_in(renderer, window, (place, clip), pose, scale, elements);
    }
    for shown in app.overview_buttons() {
        let Some(label) = app.labels.get(&Named::Button(shown.button)) else {
            continue;
        };
        let button = picture_of(renderer, label, shown.place.loc, shade, scale);
        let clip = shown.clip.to_physical_precise_round(scale);
        let button = button.and_then(|b| CropRenderElement::from_element(b, scale, clip));
        elements.extend(button.map(Drawable::Button));
    }
    for (monitor, place, wanted) in app.monitor.overview.zones() {
        let top = place.loc.y + labels::GAP;
        let named = Named::Monitor(monitor);
        name(app, renderer, &named, (place, top), shade, scale, elements);
        let Some((background, ids)) = app.overview_parts.zones.get(&monitor) else {
            continue;
        };
        let (width, light) = if wanted { (FRAME, 0.25) } else { (1.0, 0.1) };
        let color = app.colors.frame * (if wanted { shade } else { shade * 0.4 });
        elements.extend(frame(place, width, color, ids, scale));
        let color = app.colors.frame * (light * shade);
        elements.push(area(place, background, color, scale).into());
    }
    let color = Color32F::new(0.0, 0.0, 0.0, 1.0) * (SHADE as f32 * shade);
    elements.push(area(screen, &app.overview_parts.shade, color, scale).into());
    if app.config.overview.blur {
        let id = app.overview_parts.blur.clone();
        let blur = Blur::moving(id, wallpaper_area(app, screen, scale), shade);
        elements.push(Drawable::Blur(blur));
    }
}

/// Where the wallpaper is, which can be larger than the screen, or else the `screen`.
fn wallpaper_area(
    app: &App,
    screen: Rectangle<f64, Logical>,
    scale: Scale<f64>,
) -> Rectangle<i32, Physical> {
    let layers = app.layers(&[Layer::Background]);
    let places = layers.into_iter().map(|(layer, origin)| {
        let size = layer.bbox().size.to_f64();
        // Rounded by itself, so that it stays the same while this moves.
        let size = size.to_physical_precise_round(scale);
        Rectangle::new(origin.to_physical_precise_round(scale), size)
    });
    let screen = screen.to_physical_precise_round(scale);
    let mut covering =
        places.filter(|place: &Rectangle<i32, Physical>| place.contains_rect(screen));
    covering.next().unwrap_or(screen)
}

/// The name of a window or monitor, in the middle of the first place and from `top` down.
fn name<R>(
    app: &App,
    renderer: &mut R,
    named: &Named,
    (place, top): (Rectangle<f64, Logical>, f64),
    alpha: f32,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let Some(label) = app.labels.get(named) else {
        return;
    };
    let x = place.loc.x + (place.size.w - f64::from(label.size.w)) / 2.0;
    let label = picture_of(renderer, label, (x, top).into(), alpha, scale);
    elements.extend(label.map(Drawable::Pointer));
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
    label: &Label,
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
        &label.buffer,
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
        elements.extend(blur(popup.wl_surface(), Placed::plain(origin), scale));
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

fn pointer<R>(
    app: &App,
    renderer: &mut R,
    scale: Scale<f64>,
    pointer_in: PointerIn,
) -> Vec<Drawable<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let elsewhere = app.pointer_on != app.monitor.id;
    if !app.cursor.visible || elsewhere || pointer_in == PointerIn::Nothing {
        return Vec::new();
    }
    let position = app.pointer.current_location() - app.origin();
    match &app.cursor_status {
        CursorImageStatus::Surface(surface) if surface.alive() => {
            let hotspot = with_states(surface, |states| {
                states
                    .data_map
                    .get::<Mutex<CursorImageAttributes>>()
                    .and_then(|attributes| attributes.lock().ok().map(|a| a.hotspot))
                    .unwrap_or_default()
            });
            let origin = (position - hotspot.to_f64()).to_physical_precise_round(scale);
            render_elements_from_surface_tree(
                renderer,
                surface,
                origin,
                scale,
                1.0,
                ElementKind::Cursor,
            )
        }
        CursorImageStatus::Named(_) if pointer_in == PointerIn::Picture => buffer_element(
            renderer,
            position.to_physical(scale),
            &app.cursor.arrow,
            None,
            ElementKind::Cursor,
        )
        .into_iter()
        .map(Into::into)
        .collect(),
        _ => Vec::new(),
    }
}

/// Dots below the fingers.
fn touches<R>(app: &App, renderer: &mut R, scale: Scale<f64>, elements: &mut Vec<Drawable<R>>)
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    // Locking takes them away, but make sure.
    if app.monitor.id != app.tablet || app.lock.is_locked() {
        return;
    }
    for dot in app.touches.shown(app.now()) {
        let loc = dot
            .corner
            .to_physical_precise_round::<_, i32>(scale)
            .to_f64();
        let dot = buffer_element(
            renderer,
            loc,
            dot.picture,
            Some(dot.alpha as f32),
            ElementKind::Unspecified,
        );
        elements.extend(dot.map(Drawable::Pointer));
    }
}

/// Which shortcut a gesture sent.
fn shortcut_label<R>(
    app: &App,
    renderer: &mut R,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let Some((picture, corner, alpha)) = app.shown_shortcut_label() else {
        return;
    };
    let loc = corner.to_physical_precise_round::<_, i32>(scale).to_f64();
    let label = buffer_element(
        renderer,
        loc,
        picture,
        Some(alpha as f32),
        ElementKind::Unspecified,
    );
    elements.extend(label.map(Drawable::Pointer));
}

/// What is wrong with the settings.
fn problems<R>(app: &App, renderer: &mut R, scale: Scale<f64>, elements: &mut Vec<Drawable<R>>)
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let Some((picture, place)) = app.problem_card() else {
        return;
    };
    let corner = place
        .loc
        .to_f64()
        .to_physical_precise_round::<_, i32>(scale);
    let card = buffer_element(
        renderer,
        corner.to_f64(),
        picture,
        None,
        ElementKind::Unspecified,
    );
    elements.extend(card.map(Drawable::Pointer));
}

/// The mouse pointer, hidden while the screen is being touched.
#[derive(Debug)]
pub struct Cursor {
    pub visible: bool,
    arrow: MemoryRenderBuffer,
}

/// `#` is black outline, `.` is white fill.
const ARROW: [&str; 17] = [
    "#           ",
    "##          ",
    "#.#         ",
    "#..#        ",
    "#...#       ",
    "#....#      ",
    "#.....#     ",
    "#......#    ",
    "#.......#   ",
    "#........#  ",
    "#.........# ",
    "#......#####",
    "#...#..#    ",
    "#..##..#    ",
    "#.#  #..#   ",
    "##   #..#   ",
    "      ##    ",
];

impl Cursor {
    pub fn new() -> Self {
        let pixels: Vec<u8> = ARROW
            .iter()
            .flat_map(|row| row.bytes())
            .flat_map(|c| match c {
                b'#' => [0, 0, 0, 255],
                b'.' => [255, 255, 255, 255],
                _ => [0, 0, 0, 0],
            })
            .collect();
        let size = (ARROW[0].len() as i32, ARROW.len() as i32);
        Self {
            visible: false,
            arrow: MemoryRenderBuffer::from_slice(
                &pixels,
                Fourcc::Argb8888,
                size,
                1,
                Transform::Normal,
                None,
            ),
        }
    }
}

impl Default for Cursor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mirror_shows_everything_in_the_right_shape() {
        let place = |to: (i32, i32)| {
            let place = fit((2736, 1824).into(), to.into());
            (place.loc.x, place.loc.y, place.size.w, place.size.h)
        };
        assert_eq!(place((1920, 1080)), (150, 0, 1620, 1080));
        assert_eq!(place((1000, 1000)), (0, 166, 1000, 667));
        assert_eq!(place((5472, 3648)), (0, 0, 5472, 3648));
    }
}
