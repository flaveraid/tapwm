//! Draws the mouse pointer.

use std::sync::Mutex;

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                memory::MemoryRenderBuffer, surface::render_elements_from_surface_tree,
                Kind as ElementKind,
            },
            ImportAll, ImportMem, Renderer,
        },
    },
    desktop::utils::with_surfaces_surface_tree,
    input::pointer::{CursorImageAttributes, CursorImageStatus},
    utils::{IsAlive, Scale, Transform},
    wayland::compositor::with_states,
};

use super::{buffer_element, opacity, Drawable, PointerIn};
use crate::scene::Scene;

/// The mouse pointer, hidden while the screen is being touched.
#[derive(Debug)]
pub struct Cursor {
    pub visible: bool,
    /// What the app below it wants it to look like.
    pub status: CursorImageStatus,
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
            status: CursorImageStatus::default_named(),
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

pub(super) fn pointer<R>(
    scene: &Scene,
    renderer: &mut R,
    scale: Scale<f64>,
    pointer_in: PointerIn,
) -> Vec<Drawable<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let position = scene.pointer.filter(|_| pointer_in != PointerIn::Nothing);
    let Some(position) = position else {
        return Vec::new();
    };
    match scene.cursor_image {
        CursorImageStatus::Surface(surface) if surface.alive() => {
            let hotspot = with_states(surface, |states| {
                states
                    .data_map
                    .get::<Mutex<CursorImageAttributes>>()
                    .and_then(|attributes| attributes.lock().ok().map(|a| a.hotspot))
                    .unwrap_or_default()
            });
            let mut kind = ElementKind::Cursor;
            with_surfaces_surface_tree(surface, |_, states| {
                // Smithay may show a cursor plane with an old opacity, or without any.
                if opacity(states) < 1.0 {
                    kind = ElementKind::Unspecified;
                }
            });
            let origin = (position - hotspot.to_f64()).to_physical_precise_round(scale);
            render_elements_from_surface_tree(renderer, surface, origin, scale, 1.0, kind)
        }
        CursorImageStatus::Named(_) if pointer_in == PointerIn::Picture => buffer_element(
            renderer,
            position.to_physical(scale),
            &scene.cursor.arrow,
            None,
            ElementKind::Cursor,
        )
        .into_iter()
        .map(Into::into)
        .collect(),
        _ => Vec::new(),
    }
}
