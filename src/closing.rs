//! Remembers what windows looked like, so that one that closes can slide away
//! instead of leaving a hole. By then the app has taken its surfaces with it.

use smithay::{
    backend::renderer::{
        element::{texture::TextureRenderElement, Id, Kind},
        gles::{GlesRenderer, GlesTexture},
        pixman::{PixmanRenderer, PixmanTexture},
        utils::RendererSurfaceStateUserData,
        ExportMem, ImportMem, Renderer, Texture,
    },
    desktop::Window,
    utils::{Logical, Point, Rectangle, Scale, Size, Transform},
    wayland::{
        compositor::{with_surface_tree_downward, SurfaceData, TraversalAction},
        seat::WaylandFocus,
    },
};

use crate::state::App;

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

/// One of the surfaces that make up a window.
#[derive(Debug)]
struct Piece<T> {
    id: Id,
    texture: T,
    /// From the corner of the window.
    offset: Point<i32, Logical>,
    size: Size<i32, Logical>,
    /// The part of the texture to show.
    source: Rectangle<f64, Logical>,
    buffer_scale: i32,
    transform: Transform,
}

/// The last picture of every window on screen, and of those that are closing.
#[derive(Debug)]
pub struct Pictures<T> {
    windows: Vec<(Window, Vec<Piece<T>>)>,
}

impl<T> Default for Pictures<T> {
    fn default() -> Self {
        Self {
            windows: Vec::new(),
        }
    }
}

impl<T: Texture + Clone + 'static> Pictures<T> {
    /// Note how windows look now. Call this after their textures were loaded.
    pub fn update<R>(&mut self, app: &App, renderer: &mut R)
    where
        R: KeepTexture + Renderer<TextureId = T>,
    {
        self.windows
            .retain(|(window, _)| app.strip.closing().any(|closing| closing.item == window));
        for placed in app.strip.visible() {
            let pieces = pieces(renderer, placed.item);
            self.windows.push((placed.item.clone(), pieces));
        }
    }

    /// Draw a window that has closed, with its corner at `corner`.
    pub fn elements<R>(
        &self,
        renderer: &R,
        window: &Window,
        corner: Point<f64, Logical>,
        scale: Scale<f64>,
    ) -> Vec<TextureRenderElement<T>>
    where
        R: Renderer<TextureId = T>,
    {
        let pieces = self
            .windows
            .iter()
            .filter(|(known, _)| known == window)
            .flat_map(|(_, pieces)| pieces);
        pieces
            .map(|piece| {
                TextureRenderElement::from_static_texture(
                    piece.id.clone(),
                    renderer.context_id(),
                    (corner + piece.offset.to_f64()).to_physical(scale),
                    piece.texture.clone(),
                    piece.buffer_scale,
                    piece.transform,
                    None,
                    Some(piece.source),
                    Some(piece.size),
                    None,
                    Kind::Unspecified,
                )
            })
            .collect()
    }
}

/// The surfaces of a window, topmost first.
fn pieces<R>(renderer: &mut R, window: &Window) -> Vec<Piece<R::TextureId>>
where
    R: KeepTexture,
    R::TextureId: Clone + 'static,
{
    let Some(surface) = window.wl_surface() else {
        return Vec::new();
    };
    let mut pieces = Vec::new();
    let offset_of = |states: &SurfaceData, parent: &Point<i32, Logical>| {
        let state = states.data_map.get::<RendererSurfaceStateUserData>()?;
        let view = state.lock().ok()?.view()?;
        Some(*parent + view.offset)
    };
    with_surface_tree_downward(
        &surface,
        Point::default() - window.geometry().loc,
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
            let texture = state
                .texture(renderer.context_id())
                .and_then(|texture| renderer.keep(texture));
            if let (Some(view), Some(texture)) = (state.view(), texture) {
                pieces.push(Piece {
                    id: Id::new(),
                    texture,
                    offset,
                    size: view.dst,
                    source: view.src,
                    buffer_scale: state.buffer_scale(),
                    transform: state.buffer_transform(),
                });
            }
        },
        |_, _, _| true,
    );
    pieces
}
