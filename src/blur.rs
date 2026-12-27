//! Blurs what is behind see-through windows and panels that ask for it, see `blur_shell.rs`, and
//! the wallpaper behind the overview.
//!
//! What is below such a surface is drawn a second time, into a small picture. That is made
//! smaller and smaller, half as large each time, and then larger again in the same steps. The
//! graphics chip mixes neighbouring pixels at each step, so this needs no program of its own
//! there and costs little. The picture is kept until something below the surface changes.

use smithay::{
    backend::renderer::{
        damage::OutputDamageTracker,
        element::{
            utils::{CropRenderElement, Relocate, RelocateRenderElement, RescaleRenderElement},
            Element, Id, RenderElement,
        },
        utils::{with_renderer_surface_state, CommitCounter, DamageSet, OpaqueRegions},
        Color32F, Frame, ImportAll, ImportMem, Renderer, Texture,
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size, Transform},
};

use crate::{blur_shell::region_of, closing::KeepTexture, render::Drawable};

type Area = Rectangle<i32, Physical>;

/// How far colors spread, in logical pixels.
const SPREAD: f64 = 32.0;
/// The finished picture has one pixel for this many on the screen, in each direction.
const COARSE: i32 = 4;
/// It has this many pixels more on each side. At the very edge of a picture, some renderers mix in
/// what is around it, which is nothing.
const EDGE: i32 = 1;

/// What a surface wants to have blurred, also after its app is gone.
#[derive(Debug, Clone)]
pub struct Wish {
    surface: Id,
    /// From the corner of the surface.
    areas: Vec<Rectangle<i32, Logical>>,
}

impl Wish {
    pub fn of(surface: &WlSurface) -> Option<Self> {
        let region = region_of(surface);
        if region.is_empty() {
            return None;
        }
        let size = with_renderer_surface_state(surface, |state| state.surface_size())??;
        let whole = Rectangle::from_size(size);
        let areas = region.iter().filter_map(|area| area.intersection(whole));
        Some(Self {
            surface: Id::from_wayland_resource(surface),
            areas: areas.collect(),
        })
    }
}

/// How a surface is drawn.
#[derive(Debug, Clone, Copy)]
pub struct Placed {
    /// The corner of the surface, before it is zoomed.
    pub origin: Point<i32, Physical>,
    /// Zooming leaves this point where it is.
    pub fixed: Point<i32, Physical>,
    pub zoom: f64,
    pub alpha: f32,
    /// Only what is in there shows.
    pub clip: Option<Area>,
}

impl Placed {
    pub fn plain(origin: Point<i32, Physical>) -> Self {
        Self {
            origin,
            fixed: origin,
            zoom: 1.0,
            alpha: 1.0,
            clip: None,
        }
    }
}

/// The blurred background of one surface.
#[derive(Debug)]
pub struct Blur<T> {
    surface: Id,
    id: Id,
    commit: CommitCounter,
    /// The smallest place that has all areas in it.
    place: Area,
    /// Where it shows, from the corner of `place`.
    areas: Vec<Area>,
    alpha: f32,
    /// Also blur what is not on the screen, for something that moves there.
    whole: bool,
    /// What is on `place`, once it is known.
    picture: Option<T>,
}

impl<T> Blur<T> {
    pub fn new(wish: &Wish, placed: Placed, scale: Scale<f64>) -> Self {
        let Placed {
            origin,
            fixed,
            zoom,
            alpha,
            clip,
        } = placed;
        let from = fixed.to_f64() + (origin - fixed).to_f64().upscale(zoom);
        // Areas that touch each other still do so when both have the same edge.
        let on_screen = |point: Point<i32, Logical>| {
            (from + point.to_f64().to_physical(scale).upscale(zoom)).to_i32_round()
        };
        let areas = wish.areas.iter().filter_map(|area| {
            let area =
                Rectangle::from_extremities(on_screen(area.loc), on_screen(area.loc + area.size));
            clip.map_or(Some(area), |clip| area.intersection(clip))
        });
        Self {
            surface: wish.surface.clone(),
            id: Id::new(),
            commit: CommitCounter::default(),
            place: Rectangle::default(),
            areas: areas.collect(),
            alpha,
            whole: false,
            picture: None,
        }
    }

    /// Everything on `area`, which moves along with what is there. So that does not have to be
    /// blurred again when it moves. `id` is always the same for the same thing.
    pub fn moving(id: Id, area: Area, alpha: f32) -> Self {
        Self {
            surface: id,
            id: Id::new(),
            commit: CommitCounter::default(),
            place: Rectangle::default(),
            areas: vec![area],
            alpha,
            whole: true,
            picture: None,
        }
    }

    /// Leave out what is not on the screen. Returns whether anything is left.
    fn fit(&mut self, screen: Area) -> bool {
        let areas = self.areas.iter();
        self.areas = areas
            .filter_map(|area| {
                let on_screen = area.intersection(screen)?;
                Some(if self.whole { *area } else { on_screen })
            })
            .filter(|area| !area.is_empty())
            .collect();
        let Some(place) = self.areas.iter().copied().reduce(Rectangle::merge) else {
            return false;
        };
        self.place = place;
        for area in &mut self.areas {
            area.loc -= place.loc;
        }
        true
    }
}

impl<T: Texture> Element for Blur<T> {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.commit
    }

    /// The part of the picture that belongs on the place. The rest only fills it up.
    fn src(&self) -> Rectangle<f64, Buffer> {
        let part = |length: i32| f64::from(length) / f64::from(COARSE);
        let size = (part(self.place.size.w), part(self.place.size.h));
        let edge = f64::from(EDGE);
        Rectangle::new((edge, edge).into(), size.into())
    }

    fn geometry(&self, _scale: Scale<f64>) -> Area {
        self.place
    }

    fn damage_since(
        &self,
        _scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        if commit == Some(self.commit) {
            DamageSet::default()
        } else {
            DamageSet::from_slice(&[Rectangle::from_size(self.place.size)])
        }
    }

    fn opaque_regions(&self, _scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        if self.alpha < 1.0 || self.picture.is_none() {
            return OpaqueRegions::default();
        }
        self.areas.iter().copied().collect()
    }

    fn alpha(&self) -> f32 {
        self.alpha
    }
}

impl<R> RenderElement<R> for Blur<R::TextureId>
where
    R: Renderer,
    R::TextureId: Texture + 'static,
{
    fn draw(
        &self,
        frame: &mut R::Frame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Area,
        damage: &[Area],
        _opaque: &[Area],
    ) -> Result<(), R::Error> {
        let Some(picture) = &self.picture else {
            return Ok(());
        };
        // Whatever is around this can have cut it or changed its size.
        let zoom = Scale::from((
            f64::from(dst.size.w) / src.size.w,
            f64::from(dst.size.h) / src.size.h,
        ));
        let on_dst = |point: Point<i32, Physical>| -> Point<i32, Physical> {
            let in_picture = |at: i32| f64::from(EDGE) + f64::from(at) / f64::from(COARSE);
            let x = (in_picture(point.x) - src.loc.x) * zoom.x;
            let y = (in_picture(point.y) - src.loc.y) * zoom.y;
            Point::from((x, y)).to_i32_round()
        };
        let mut wanted = Vec::new();
        for area in &self.areas {
            let area = Rectangle::from_extremities(on_dst(area.loc), on_dst(area.loc + area.size));
            wanted.extend(damage.iter().filter_map(|part| part.intersection(area)));
        }
        if wanted.is_empty() {
            return Ok(());
        }
        frame.render_texture_from_to(
            picture,
            src,
            dst,
            &wanted,
            &[],
            Transform::Normal,
            self.alpha,
        )
    }
}

/// What is kept of a blurred background for the next frame.
#[derive(Debug)]
struct Known<T> {
    surface: Id,
    id: Id,
    commit: CommitCounter,
    place: Area,
    areas: Vec<Area>,
    scale: Scale<f64>,
    /// Notices when something below changes.
    tracker: OutputDamageTracker,
    /// What is below, and the smaller ones. The first has half the size of the place.
    pictures: Vec<T>,
}

/// The blurred backgrounds on a screen.
#[derive(Debug)]
pub struct Blurs<T>(Vec<Known<T>>);

impl<T> Default for Blurs<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: Texture + Clone + Send + 'static> Blurs<T> {
    /// Fill in all blurred backgrounds in `elements`, which are the topmost first.
    pub fn fill<R>(
        &mut self,
        renderer: &mut R,
        elements: &mut Vec<Drawable<R>>,
        screen: Size<i32, Physical>,
        scale: Scale<f64>,
        background: Color32F,
    ) where
        R: Renderer<TextureId = T> + ImportAll + ImportMem + KeepTexture,
    {
        let screen = Rectangle::from_size(screen);
        elements.retain_mut(|element| match element {
            Drawable::Blur(blur) => blur.fit(screen),
            _ => true,
        });
        let mut before = std::mem::take(&mut self.0);
        // One can be below another one, so begin at the bottom.
        for index in (0..elements.len()).rev() {
            let (above, below) = elements.split_at_mut(index + 1);
            let Some(Drawable::Blur(blur)) = above.last_mut() else {
                continue;
            };
            // A window can show twice, such as in a preview.
            let known = before
                .iter()
                .rposition(|known| known.surface == blur.surface);
            let mut known = match known {
                Some(at) => before.remove(at),
                None => Known::new(blur, scale),
            };
            if known.update(renderer, blur, below, scale, background) {
                self.0.push(known);
            }
        }
        // In the order of `elements`, so that `rposition` finds the same one again.
        self.0.reverse();
    }
}

/// How often the size is halved until a pixel is as large as colors spread.
fn steps(scale: Scale<f64>) -> usize {
    ((SPREAD * scale.x).log2().round() as usize).clamp(3, 8)
}

impl<T: Texture + Clone + Send + 'static> Known<T> {
    fn new(blur: &Blur<T>, scale: Scale<f64>) -> Self {
        Self {
            surface: blur.surface.clone(),
            id: Id::new(),
            commit: CommitCounter::default(),
            place: blur.place,
            areas: Vec::new(),
            scale,
            tracker: tracker(blur.place, scale),
            pictures: Vec::new(),
        }
    }

    /// Bring this up to date and hand it to `blur`. Returns whether that worked.
    fn update<R>(
        &mut self,
        renderer: &mut R,
        blur: &mut Blur<T>,
        below: &[Drawable<R>],
        scale: Scale<f64>,
        background: Color32F,
    ) -> bool
    where
        R: Renderer<TextureId = T> + ImportAll + ImportMem + KeepTexture,
    {
        if (self.place.size, self.scale) != (blur.place.size, scale) {
            self.tracker = tracker(blur.place, scale);
            self.scale = scale;
        }
        if self.areas != blur.areas {
            self.commit.increment();
        }
        self.place = blur.place;
        self.areas.clone_from(&blur.areas);

        let size = half(blur.place.size);
        let below: Vec<_> = below
            .iter()
            .filter_map(|element| {
                let corner = Point::default() - blur.place.loc;
                let element =
                    RelocateRenderElement::from_element(element, corner, Relocate::Relative);
                let element = RescaleRenderElement::from_element(element, Point::default(), 0.5);
                CropRenderElement::from_element(element, scale, Rectangle::from_size(size))
            })
            .collect();
        let changed = match self.tracker.damage_output(1, &below) {
            Ok((damage, _)) => damage.is_some(),
            Err(_) => true,
        };
        if changed || self.pictures.is_empty() {
            let old = std::mem::take(&mut self.pictures);
            let name = if blur.whole {
                "blur overview"
            } else {
                "blur surface"
            };
            let new = renderer.timed(name, |renderer| {
                paint(renderer, old, blur.place, &below, scale, background)
            });
            let Some(new) = new else {
                return false;
            };
            self.pictures = new;
            self.commit.increment();
        }
        blur.id = self.id.clone();
        blur.commit = self.commit;
        blur.picture = self.pictures.get(1).cloned();
        true
    }
}

fn half(size: Size<i32, Physical>) -> Size<i32, Physical> {
    ((size.w + 1) / 2, (size.h + 1) / 2).into()
}

fn tracker(place: Area, scale: Scale<f64>) -> OutputDamageTracker {
    OutputDamageTracker::new(half(place.size), scale, Transform::Normal)
}

/// Draw what is `below` a place, and blur it. The second of the pictures is the result. The old
/// ones are used again where they fit.
fn paint<R>(
    renderer: &mut R,
    old: Vec<R::TextureId>,
    place: Area,
    below: &[impl RenderElement<R>],
    scale: Scale<f64>,
    background: Color32F,
) -> Option<Vec<R::TextureId>>
where
    R: Renderer + KeepTexture,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let mut old = old.into_iter();
    let size = half(place.size);
    let sharp = renderer.draw_into(old.next(), in_buffer(size), |renderer, target| {
        tracker(place, scale)
            .render_output(renderer, target, 0, below, background)
            .ok()?;
        Some(())
    })?;
    let mut pictures = vec![sharp];

    // Pixels always have the same size, or a panel that grows would flicker. So the last ones
    // can reach further than the place, and what is at its edge goes on there.
    let steps = steps(scale);
    let pixel = 1 << steps;
    let count = |length: i32| (length + 2 * EDGE * COARSE + pixel - 1) / pixel;
    let (across, down) = (count(place.size.w), count(place.size.h));
    let size_at = |step: usize| -> Size<i32, Physical> {
        let factor = 1 << (steps - step);
        (across * factor, down * factor).into()
    };
    for step in 2..=steps {
        let from = pictures.last()?.clone();
        let whole = size_at(step);
        let parts = if step == 2 {
            with_longer_edges(size, half(size), whole)
        } else {
            vec![resized(from.size(), whole)]
        };
        let next = scaled(renderer, old.next(), &from, &parts, whole, background)?;
        pictures.push(next);
    }
    // The picture for step 2 is the second one.
    for step in (2..steps).rev() {
        let from = pictures.get(step)?.clone();
        let whole = size_at(step);
        let parts = [resized(from.size(), whole)];
        let into = Some(pictures.remove(step - 1));
        let next = scaled(renderer, into, &from, &parts, whole, background)?;
        pictures.insert(step - 1, next);
    }
    Some(pictures)
}

/// A part of a picture, and where it goes.
type Part = (Rectangle<f64, Buffer>, Area);

fn resized(from: Size<i32, Buffer>, to: Size<i32, Physical>) -> Part {
    let from = Rectangle::from_size(from.to_f64());
    (from, Rectangle::from_size(to))
}

/// Put a picture of size `from` near the corner of one of size `whole`, where it has size `to`.
/// Its outer rows and columns fill the rest.
fn with_longer_edges(
    from: Size<i32, Physical>,
    to: Size<i32, Physical>,
    whole: Size<i32, Physical>,
) -> Vec<Part> {
    // Where to take it from, where it goes, and how long it is there.
    let along = |from: i32, to: i32, whole: i32| {
        let from = f64::from(from);
        let end = EDGE + to;
        [
            (0.0, 1.0, 0, EDGE),
            (0.0, from, EDGE, to),
            (from - 1.0, 1.0, end, whole - end),
        ]
    };
    let mut parts = Vec::new();
    for (x, w, to_x, to_w) in along(from.w, to.w, whole.w) {
        for (y, h, to_y, to_h) in along(from.h, to.h, whole.h) {
            let from = Rectangle::new((x, y).into(), (w, h).into());
            let to = Rectangle::new((to_x, to_y).into(), (to_w, to_h).into());
            parts.push((from, to));
        }
    }
    parts.retain(|(_, to)| to.size.w > 0 && to.size.h > 0);
    parts
}

fn in_buffer(size: Size<i32, Physical>) -> Size<i32, Buffer> {
    (size.w, size.h).into()
}

/// Draw parts of a picture into another one in other sizes.
fn scaled<R>(
    renderer: &mut R,
    into: Option<R::TextureId>,
    from: &R::TextureId,
    parts: &[Part],
    size: Size<i32, Physical>,
    background: Color32F,
) -> Option<R::TextureId>
where
    R: Renderer + KeepTexture,
{
    renderer.draw_into(into, in_buffer(size), |renderer, target| {
        let mut frame = renderer.render(target, size, Transform::Normal).ok()?;
        frame
            .clear(background, &[Rectangle::from_size(size)])
            .ok()?;
        for (part, to) in parts {
            let all = [Rectangle::from_size(to.size)];
            let turn = Transform::Normal;
            frame
                .render_texture_from_to(from, *part, *to, &all, &all, turn, 1.0)
                .ok()?;
        }
        // What is drawn with this comes later in the same queue, so there is no need to wait.
        let _ = frame.finish().ok()?;
        Some(())
    })
}
