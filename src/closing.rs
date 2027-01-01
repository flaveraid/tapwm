//! Remembers what windows and panels looked like, so that one that closes can slide or
//! fade away instead of leaving a hole. By then the app has taken its surfaces with it.

use smithay::{
    backend::renderer::{
        element::{solid::SolidColorRenderElement, texture::TextureRenderElement, Id, Kind},
        gles::{GlesRenderer, GlesTexture},
        pixman::{PixmanRenderer, PixmanTexture},
        utils::{CommitCounter, RendererSurfaceStateUserData},
        Color32F, ExportMem, ImportAll, ImportMem, Renderer, RendererSuper, Texture,
    },
    desktop::{LayerSurface, Window},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    render_elements,
    utils::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::{
        compositor::{with_surface_tree_downward, SurfaceData, TraversalAction},
        seat::WaylandFocus,
        single_pixel_buffer::get_single_pixel_buffer,
    },
};

use crate::{
    layers::{has_content, ABOVE},
    monitors::Monitor,
    render::opacity,
};

/// A texture that is still good after the app is gone.
pub trait KeepTexture: Renderer {
    fn keep(&mut self, texture: &Self::TextureId) -> Option<Self::TextureId>;
}

impl KeepTexture for GlesRenderer {
    /// These are on the graphics card and shared, so no copy is needed.
    fn keep(&mut self, texture: &GlesTexture) -> Option<GlesTexture> {
        Some(texture.clone())
    }
}

impl KeepTexture for PixmanRenderer {
    /// These read the app's own memory.
    fn keep(&mut self, texture: &PixmanTexture) -> Option<PixmanTexture> {
        let format = texture.format()?;
        let area = Rectangle::from_size(texture.size());
        let copy = self.copy_texture(texture, area, format).ok()?;
        let pixels = self.map_texture(&copy).ok()?.to_vec();
        self.import_memory(&pixels, format, area.size, false).ok()
    }
}

render_elements! {
    /// A surface as it was last seen.
    pub Remembered<R> where R: ImportAll + ImportMem;
    Texture = TextureRenderElement<<R as RendererSuper>::TextureId>,
    Color = SolidColorRenderElement,
}

/// What a surface shows.
#[derive(Debug)]
enum Content<T> {
    Texture(T),
    /// From a single-pixel buffer, which has no texture.
    Color(Color32F),
}

/// One of the surfaces that make up a window.
#[derive(Debug)]
struct Piece<T> {
    id: Id,
    content: Content<T>,
    /// From the corner of the window.
    offset: Point<i32, Logical>,
    size: Size<i32, Logical>,
    /// The part of the texture to show.
    source: Rectangle<f64, Logical>,
    buffer_scale: i32,
    /// What the app asked for. The animation fades it further.
    opacity: f32,
    transform: Transform,
}

/// What a picture is of.
#[derive(Debug, Clone, PartialEq)]
pub enum Subject {
    Window(Window),
    Panel(LayerSurface),
}

/// How something looked.
#[derive(Debug)]
struct Picture<T> {
    pieces: Vec<Piece<T>>,
}

/// The last picture of everything on screen, and of what is closing.
#[derive(Debug)]
pub struct Pictures<T> {
    pictures: Vec<(Subject, Picture<T>)>,
}

impl<T> Default for Pictures<T> {
    fn default() -> Self {
        Self {
            pictures: Vec::new(),
        }
    }
}

impl<T: Texture + Clone + 'static> Pictures<T> {
    /// Note how things look now. Call this after their textures were loaded.
    pub fn update<R>(&mut self, monitor: &Monitor, renderer: &mut R)
    where
        R: KeepTexture + Renderer<TextureId = T>,
    {
        let strip = &monitor.strip;
        self.pictures.retain(|(subject, _)| match subject {
            Subject::Window(window) => {
                strip.old_look(window).is_some()
                    || strip.closing().any(|(p, _)| p.item == window)
                    || monitor.floats.is_closing(window)
            }
            Subject::Panel(panel) => monitor.panels.is_leaving(panel),
        });
        for placed in strip.drawn() {
            let window = placed.item;
            if strip.old_look(window).is_some() {
                continue;
            }
            if let Some(surface) = window.wl_surface() {
                let corner = Point::default() - window.geometry().loc;
                let picture = picture(renderer, &surface, corner);
                self.pictures
                    .push((Subject::Window(window.clone()), picture));
            }
        }
        for float in monitor.visible_floats() {
            let window = float.window;
            // It may have been on the strip just now.
            if strip.closing().any(|(p, _)| p.item == window) {
                continue;
            }
            if let Some(surface) = window.wl_surface() {
                let corner = Point::default() - window.geometry().loc;
                let picture = picture(renderer, &surface, corner);
                self.pictures
                    .push((Subject::Window(window.clone()), picture));
            }
        }
        for (panel, _) in monitor.layers(&ABOVE) {
            let surface = panel.wl_surface();
            if has_content(surface) && !monitor.panels.is_leaving(&panel) {
                let picture = picture(renderer, surface, Point::default());
                self.pictures.push((Subject::Panel(panel), picture));
            }
        }
    }

    /// Draw something as it was last seen, with its corner at `corner`.
    pub fn elements<R>(
        &self,
        renderer: &R,
        subject: &Subject,
        corner: Point<i32, Physical>,
        scale: Scale<f64>,
        alpha: f32,
    ) -> Vec<Remembered<R>>
    where
        R: Renderer<TextureId = T> + ImportAll + ImportMem,
    {
        let pieces = self
            .pictures
            .iter()
            .filter(|(known, _)| known == subject)
            .flat_map(|(_, picture)| &picture.pieces);
        pieces
            .map(|piece| {
                let alpha = alpha * piece.opacity;
                let start = corner.to_f64() + piece.offset.to_f64().to_physical(scale);
                match &piece.content {
                    Content::Texture(texture) => TextureRenderElement::from_static_texture(
                        piece.id.clone(),
                        renderer.context_id(),
                        start,
                        texture.clone(),
                        piece.buffer_scale,
                        piece.transform,
                        Some(alpha),
                        Some(piece.source),
                        Some(piece.size),
                        None,
                        Kind::Unspecified,
                    )
                    .into(),
                    Content::Color(color) => {
                        let end = start + piece.size.to_f64().to_physical(scale).to_point();
                        // Rounding the corners, not the size, leaves no gap to its neighbors.
                        let place =
                            Rectangle::from_extremities(start.to_i32_round(), end.to_i32_round());
                        SolidColorRenderElement::new(
                            piece.id.clone(),
                            place,
                            CommitCounter::default(),
                            *color * alpha,
                            Kind::Unspecified,
                        )
                        .into()
                    }
                }
            })
            .collect()
    }
}

fn picture<R>(
    renderer: &mut R,
    surface: &WlSurface,
    corner: Point<i32, Logical>,
) -> Picture<R::TextureId>
where
    R: KeepTexture,
    R::TextureId: Clone + 'static,
{
    Picture {
        pieces: pieces(renderer, surface, corner),
    }
}

/// A surface and those on top of it, topmost first. It goes at `corner`.
fn pieces<R>(
    renderer: &mut R,
    surface: &WlSurface,
    corner: Point<i32, Logical>,
) -> Vec<Piece<R::TextureId>>
where
    R: KeepTexture,
    R::TextureId: Clone + 'static,
{
    let mut pieces = Vec::new();
    let offset_of = |states: &SurfaceData, parent: &Point<i32, Logical>| {
        let state = states.data_map.get::<RendererSurfaceStateUserData>()?;
        let view = state.lock().ok()?.view()?;
        Some(*parent + view.offset)
    };
    with_surface_tree_downward(
        surface,
        corner,
        |_, states, parent| match offset_of(states, parent) {
            Some(offset) => TraversalAction::DoChildren(offset),
            None => TraversalAction::SkipChildren,
        },
        |_, states, parent| {
            let Some(offset) = offset_of(states, parent) else {
                return;
            };
            let state = states.data_map.get::<RendererSurfaceStateUserData>();
            let Some(state) = state.and_then(|state| state.lock().ok()) else {
                return;
            };
            let color = state
                .buffer()
                .and_then(|buffer| get_single_pixel_buffer(buffer).ok())
                .map(|pixel| Content::Color(pixel.rgba32f().into()));
            let content = color.or_else(|| {
                let texture = state.texture(renderer.context_id())?;
                renderer.keep(texture).map(Content::Texture)
            });
            if let (Some(view), Some(content)) = (state.view(), content) {
                pieces.push(Piece {
                    id: Id::new(),
                    content,
                    offset,
                    size: view.dst,
                    source: view.src,
                    buffer_scale: state.buffer_scale(),
                    opacity: opacity(states),
                    transform: state.buffer_transform(),
                });
            }
        },
        |_, _, _| true,
    );
    pieces
}
