//! Remembers what windows and panels looked like, so that one that closes can slide or
//! fade away instead of leaving a hole. By then the app has taken its surfaces with it.

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{texture::TextureRenderElement, Id, Kind},
            gles::{GlesRenderer, GlesTexture},
            pixman::{PixmanRenderer, PixmanTexture},
            utils::RendererSurfaceStateUserData,
            Bind, ExportMem, ImportMem, Offscreen, Renderer, Texture,
        },
    },
    desktop::{LayerSurface, Window},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::{
        compositor::{with_surface_tree_downward, SurfaceData, TraversalAction},
        seat::WaylandFocus,
    },
};

use crate::{
    blur::{Blurs, Wish},
    layers::{has_content, ABOVE},
    state::App,
    timing::Timed,
};

/// A texture that is still good after the app is gone.
pub trait KeepTexture: Timed {
    fn keep(&mut self, texture: &Self::TextureId) -> Option<Self::TextureId>;

    /// Draw something into a texture of this size, which can be an `old` one if that fits. It
    /// has to be drawn whole.
    fn draw_into(
        &mut self,
        old: Option<Self::TextureId>,
        size: Size<i32, Buffer>,
        draw: impl FnOnce(&mut Self, &mut Self::Framebuffer<'_>) -> Option<()>,
    ) -> Option<Self::TextureId>;
}

/// For textures that are drawn into.
const FORMAT: Fourcc = Fourcc::Abgr8888;

impl KeepTexture for GlesRenderer {
    /// These are on the graphics card and shared, so no copy is needed.
    fn keep(&mut self, texture: &GlesTexture) -> Option<GlesTexture> {
        Some(texture.clone())
    }

    fn draw_into(
        &mut self,
        old: Option<GlesTexture>,
        size: Size<i32, Buffer>,
        draw: impl FnOnce(&mut Self, &mut Self::Framebuffer<'_>) -> Option<()>,
    ) -> Option<GlesTexture> {
        let mut texture = match old.filter(|old| old.size() == size) {
            Some(old) => old,
            None => self.create_buffer(FORMAT, size).ok()?,
        };
        let mut target = self.bind(&mut texture).ok()?;
        draw(self, &mut target)?;
        drop(target);
        Some(texture)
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

    /// Always a new one, as there is no way back from a texture to its image.
    fn draw_into(
        &mut self,
        _old: Option<PixmanTexture>,
        size: Size<i32, Buffer>,
        draw: impl FnOnce(&mut Self, &mut Self::Framebuffer<'_>) -> Option<()>,
    ) -> Option<PixmanTexture> {
        let mut image = self.create_buffer(FORMAT, size).ok()?;
        let mut target = self.bind(&mut image).ok()?;
        draw(self, &mut target)?;
        drop(target);
        Some(image.into())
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

/// What a picture is of.
#[derive(Debug, Clone, PartialEq)]
pub enum Subject {
    Window(Window),
    Panel(LayerSurface),
    Pip(WlSurface),
}

/// How something looked.
#[derive(Debug)]
struct Picture<T> {
    pieces: Vec<Piece<T>>,
    blur: Option<Wish>,
}

/// The last picture of everything on screen, and of what is closing.
#[derive(Debug)]
pub struct Pictures<T> {
    pictures: Vec<(Subject, Picture<T>)>,
    pub blurs: Blurs<T>,
}

impl<T> Default for Pictures<T> {
    fn default() -> Self {
        Self {
            pictures: Vec::new(),
            blurs: Blurs::default(),
        }
    }
}

impl<T: Texture + Clone + 'static> Pictures<T> {
    /// Note how things look now. Call this after their textures were loaded.
    pub fn update<R>(&mut self, app: &App, renderer: &mut R)
    where
        R: KeepTexture + Renderer<TextureId = T>,
    {
        let strip = &app.monitor.strip;
        self.pictures.retain(|(subject, _)| match subject {
            Subject::Window(window) => {
                strip.old_look(window).is_some()
                    || strip.closing().any(|(p, _)| p.item == window)
                    || app.monitor.floats.is_closing(window)
            }
            Subject::Panel(panel) => app.monitor.panels.is_leaving(panel),
            Subject::Pip(surface) => app.monitor.pips.is_closing(surface),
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
        for float in app.visible_floats() {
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
        for pip in app.visible_pips() {
            let corner = Point::default() - pip.inset;
            let picture = picture(renderer, pip.surface, corner);
            self.pictures
                .push((Subject::Pip(pip.surface.clone()), picture));
        }
        for (panel, _) in app.layers(&ABOVE) {
            let surface = panel.wl_surface();
            if has_content(surface) && !app.monitor.panels.is_leaving(&panel) {
                let picture = picture(renderer, surface, Point::default());
                self.pictures.push((Subject::Panel(panel), picture));
            }
        }
    }

    /// What something had blurred behind it.
    pub fn blur(&self, subject: &Subject) -> Option<&Wish> {
        let mut pictures = self.pictures.iter();
        let (_, picture) = pictures.find(|(known, _)| known == subject)?;
        picture.blur.as_ref()
    }

    /// Draw something as it was last seen, with its corner at `corner`.
    pub fn elements<R>(
        &self,
        renderer: &R,
        subject: &Subject,
        corner: Point<i32, Physical>,
        scale: Scale<f64>,
        alpha: f32,
    ) -> Vec<TextureRenderElement<T>>
    where
        R: Renderer<TextureId = T>,
    {
        let pieces = self
            .pictures
            .iter()
            .filter(|(known, _)| known == subject)
            .flat_map(|(_, picture)| &picture.pieces);
        pieces
            .map(|piece| {
                TextureRenderElement::from_static_texture(
                    piece.id.clone(),
                    renderer.context_id(),
                    corner.to_f64() + piece.offset.to_f64().to_physical(scale),
                    piece.texture.clone(),
                    piece.buffer_scale,
                    piece.transform,
                    Some(alpha),
                    Some(piece.source),
                    Some(piece.size),
                    None,
                    Kind::Unspecified,
                )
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
        blur: Wish::of(surface),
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
