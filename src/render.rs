//! Turns the current state into a list of things to draw.

use std::sync::Mutex;

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                solid::{SolidColorBuffer, SolidColorRenderElement},
                surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
                utils::CropRenderElement,
                AsRenderElements, Kind,
            },
            Color32F, ImportAll, ImportMem, Renderer,
        },
    },
    desktop::{PopupManager, Window},
    input::pointer::{CursorImageAttributes, CursorImageStatus},
    render_elements,
    utils::{IsAlive, Logical, Point, Scale, Transform},
    wayland::{compositor::with_states, seat::WaylandFocus, shell::wlr_layer::Layer},
};

use crate::{
    layers::{ABOVE, BELOW},
    state::App,
    strip::Placed,
};

/// Shown where nothing else draws. Wallpaper is up to a separate program.
pub const BACKGROUND: Color32F = Color32F::new(0.12, 0.12, 0.12, 1.0);

render_elements! {
    /// Anything tapwm can put on screen.
    pub Drawable<R> where R: ImportAll + ImportMem;
    Surface = WaylandSurfaceRenderElement<R>,
    Window = CropRenderElement<WaylandSurfaceRenderElement<R>>,
    Pointer = MemoryRenderBufferRenderElement<R>,
    Handle = SolidColorRenderElement,
}

/// Everything on screen, topmost first.
///
/// `own_pointer` is false when the host desktop already draws the pointer.
pub fn elements<R>(app: &App, renderer: &mut R, own_pointer: bool) -> Vec<Drawable<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let Some(output) = &app.output else {
        return Vec::new();
    };
    let scale = Scale::from(output.current_scale().fractional_scale());
    let mut elements = pointer(app, renderer, scale, own_pointer);
    let layers = |elements: &mut Vec<Drawable<R>>, renderer: &mut R, wanted: &[Layer]| {
        for (layer, origin) in app.layers(wanted) {
            let origin = origin.to_f64().to_physical_precise_round(scale);
            elements.extend(layer.render_elements::<Drawable<R>>(renderer, origin, scale, 1.0));
        }
    };
    layers(&mut elements, renderer, &ABOVE);
    for placed in app.strip.visible() {
        menus(app, renderer, scale, &placed, &mut elements);
    }
    for x in app.strip.separators() {
        elements.push(separator_handle(app, scale, x).into());
    }
    for placed in app.strip.visible() {
        let Some(surface) = placed.item.wl_surface() else {
            continue;
        };
        let origin = app.surface_origin(&placed).to_physical_precise_round(scale);
        let slot = app.slot(&placed).to_physical_precise_round(scale);
        // Apps can be slow to take on a new size, or refuse to get that narrow.
        elements.extend(
            render_elements_from_surface_tree(
                renderer,
                &surface,
                origin,
                scale,
                1.0,
                Kind::Unspecified,
            )
            .into_iter()
            .filter_map(|element| CropRenderElement::from_element(element, scale, slot))
            .map(Drawable::Window),
        );
    }
    layers(&mut elements, renderer, &BELOW);
    elements
}

/// Menus of a window, which may reach outside it.
fn menus<R>(
    app: &App,
    renderer: &mut R,
    scale: Scale<f64>,
    placed: &Placed<Window>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let Some(surface) = placed.item.wl_surface() else {
        return;
    };
    let origin = app.slot(placed).loc;
    for (popup, offset) in PopupManager::popups_for_surface(&surface) {
        let origin = origin + (offset - popup.geometry().loc).to_f64();
        elements.extend(render_elements_from_surface_tree::<_, Drawable<R>>(
            renderer,
            popup.wl_surface(),
            origin.to_physical_precise_round(scale),
            scale,
            1.0,
            Kind::Unspecified,
        ));
    }
}

/// The part of the separator that shows where to grab it.
fn separator_handle(app: &App, scale: Scale<f64>, x: f64) -> SolidColorRenderElement {
    let held = app.separator_drag.is_some();
    let (handle, size) = if held {
        (&app.separator.held, HANDLE_HELD)
    } else {
        (&app.separator.idle, HANDLE)
    };
    let area = app.usable.to_f64();
    let corner = Point::from((
        area.loc.x + x - f64::from(size.0) / 2.0,
        area.loc.y + (area.size.h - f64::from(size.1)) / 2.0,
    ));
    let corner: Point<f64, Logical> = corner;
    SolidColorRenderElement::from_buffer(
        handle,
        corner.to_physical_precise_round(scale),
        scale,
        1.0,
        Kind::Unspecified,
    )
}

/// Size of the separator's handle in logical pixels, idle and while dragged.
const HANDLE: (i32, i32) = (6, 64);
const HANDLE_HELD: (i32, i32) = (10, 96);

#[derive(Debug)]
pub struct Separator {
    idle: SolidColorBuffer,
    held: SolidColorBuffer,
}

impl Separator {
    pub fn new() -> Self {
        Self {
            idle: SolidColorBuffer::new(HANDLE, Color32F::new(0.6, 0.6, 0.6, 1.0)),
            held: SolidColorBuffer::new(HANDLE_HELD, Color32F::new(0.9, 0.9, 0.9, 1.0)),
        }
    }
}

impl Default for Separator {
    fn default() -> Self {
        Self::new()
    }
}

fn pointer<R>(app: &App, renderer: &mut R, scale: Scale<f64>, own_pointer: bool) -> Vec<Drawable<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    if !app.cursor.visible {
        return Vec::new();
    }
    let position = app.pointer.current_location();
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
            render_elements_from_surface_tree(renderer, surface, origin, scale, 1.0, Kind::Cursor)
        }
        CursorImageStatus::Named(_) if own_pointer => MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            position.to_physical(scale),
            &app.cursor.arrow,
            None,
            None,
            None,
            Kind::Cursor,
        )
        .map(|element| vec![element.into()])
        .unwrap_or_default(),
        _ => Vec::new(),
    }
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
