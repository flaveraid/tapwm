//! Turns the current state into a list of things to draw.

use std::sync::Mutex;

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
                AsRenderElements, Kind,
            },
            Color32F, ImportAll, ImportMem, Renderer,
        },
    },
    input::pointer::{CursorImageAttributes, CursorImageStatus},
    render_elements,
    utils::{IsAlive, Scale, Transform},
    wayland::{compositor::with_states, shell::wlr_layer::Layer},
};

use tracing::warn;

use crate::{
    layers::{ABOVE, BELOW},
    state::App,
};

/// Shown between windows when there is no wallpaper.
pub const BACKGROUND: Color32F = Color32F::new(0.09, 0.10, 0.13, 1.0);

render_elements! {
    /// Anything tapwm can put on screen.
    pub Drawable<R> where R: ImportAll + ImportMem;
    Surface = WaylandSurfaceRenderElement<R>,
    Picture = MemoryRenderBufferRenderElement<R>,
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
    for (window, x) in app.strip.visible() {
        let origin = app
            .surface_origin(window, x)
            .to_physical_precise_round(scale);
        elements.extend(window.render_elements::<Drawable<R>>(renderer, origin, scale, 1.0));
    }
    layers(&mut elements, renderer, &BELOW);
    // Drawn last, so it is behind everything and stays put during a swipe.
    if let Some(wallpaper) = &app.wallpaper {
        match wallpaper.element(renderer, app.output_size()) {
            Ok(element) => elements.push(element.into()),
            Err(err) => warn!(%err, "could not draw the wallpaper"),
        }
    }
    elements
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
