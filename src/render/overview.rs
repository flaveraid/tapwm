//! Draws the overview.

use std::collections::HashMap;

use smithay::{
    backend::renderer::{
        element::{utils::CropRenderElement, Id},
        Color32F, ImportAll, ImportMem, Renderer,
    },
    desktop::Window,
    utils::{Logical, Rectangle, Scale},
};

use super::{area, frame, picture_of, small_window_in, Drawable};
use crate::{
    animation::Pose,
    labels::{self, Named},
    monitors::MonitorId,
    overview::Group,
    scene::Scene,
};

/// How dark the wallpaper gets behind the overview.
const SHADE: f64 = 0.5;
/// Width of the frame around the window that has focus, in logical pixels.
const FRAME: f64 = 3.0;

/// The parts of the overview that are not windows, which need to be told apart to only
/// draw what changed.
#[derive(Debug)]
pub struct OverviewParts {
    shade: Id,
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
            frame: new_ids(),
            zones: HashMap::new(),
        }
    }
}

/// All windows at once, small.
pub(super) fn overview<R>(
    scene: &Scene,
    renderer: &mut R,
    scale: Scale<f64>,
    elements: &mut Vec<Drawable<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let monitor = scene.monitor;
    let now = scene.now;
    let shade = monitor.overview.shade(now) as f32;
    let focused = monitor.focused_window();
    let screen = Rectangle::from_size(monitor.output_size().to_f64());
    for shown in monitor.overview.placed(now) {
        let (window, place) = (shown.item, shown.place);
        // Most of a long row is somewhere else.
        let Some(clip) = place.intersection(shown.clip.unwrap_or(screen)) else {
            continue;
        };
        let is_whole = shown.clip.is_none() || clip == place;
        if focused == Some(window) && is_whole {
            let ids = &scene.overview_parts.frame;
            elements.extend(frame(place, FRAME, scene.colors.frame * shade, ids, scale));
        }
        let mut below = place.loc.y + place.size.h + labels::GAP;
        if scene.above_another.contains(&window) {
            // The name would be on the other one there.
            below -= scene.overview.room();
        }
        let named = Named::Window(window.clone());
        if is_whole {
            let at = (place, below);
            name(scene, renderer, &named, at, shade, scale, elements);
        }
        let mut pose = Pose::NORMAL;
        pose.zoom = shown.zoom;
        pose.alpha = shown.alpha as f32;
        small_window_in(renderer, window, (place, clip), pose, scale, elements);
    }
    let buttons = monitor.overview_buttons(scene.overview, scene.labels);
    for shown in buttons {
        let Some(label) = scene.labels.get(&Named::Button(shown.button)) else {
            continue;
        };
        let button = picture_of(renderer, &label.buffer, shown.place.loc, shade, scale);
        let clip = shown.clip.to_physical_precise_round(scale);
        let button = button.and_then(|b| CropRenderElement::from_element(b, scale, clip));
        elements.extend(button.map(Drawable::Button));
    }
    for (other, place, wanted) in monitor.overview.zones() {
        let top = place.loc.y + labels::GAP;
        let named = Named::Monitor(other);
        name(
            scene,
            renderer,
            &named,
            (place, top),
            shade,
            scale,
            elements,
        );
        let Some((background, ids)) = scene.overview_parts.zones.get(&other) else {
            continue;
        };
        let (width, light) = if wanted { (FRAME, 0.25) } else { (1.0, 0.1) };
        let color = scene.colors.frame * (if wanted { shade } else { shade * 0.4 });
        elements.extend(frame(place, width, color, ids, scale));
        let color = scene.colors.frame * (light * shade);
        elements.push(area(place, background, color, scale).into());
    }
    let color = Color32F::new(0.0, 0.0, 0.0, 1.0) * (SHADE as f32 * shade);
    elements.push(area(screen, &scene.overview_parts.shade, color, scale).into());
}

/// The name of a window or monitor, in the middle of the first place and from `top` down.
fn name<R>(
    scene: &Scene,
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
    let Some(label) = scene.labels.get(named) else {
        return;
    };
    let x = place.loc.x + (place.size.w - f64::from(label.size.w)) / 2.0;
    let label = picture_of(renderer, &label.buffer, (x, top).into(), alpha, scale);
    elements.extend(label.map(Drawable::Pointer));
}
