//! Draws into memory. Used by the tests and the demo to run the whole
//! compositor with real apps, pretend fingers and pretend monitors, but no screen.

use std::error::Error;

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            damage::OutputDamageTracker,
            element::RenderElement,
            pixman::{PixmanRenderer, PixmanTexture},
            Bind, Color32F, ExportMem, Offscreen,
        },
    },
    output::{Mode, Output},
    reexports::pixman::Image,
    utils::{Physical, Rectangle, Size},
};

use super::{Backend, Drawn};
use crate::{
    capture::{self, Canvases, Shot, Taken},
    closing::Pictures,
    monitors::MonitorId,
    render::{self, PointerIn},
    scene::Scene,
    state::{virtual_output, App},
};

pub struct Headless {
    renderer: PixmanRenderer,
    screens: Vec<Screen>,
    pub canvases: Canvases<Image<'static, 'static>>,
}

struct Screen {
    id: MonitorId,
    pictures: Pictures<PixmanTexture>,
    image: Image<'static, 'static>,
    damage: OutputDamageTracker,
    size: Size<i32, Physical>,
    enabled: bool,
}

/// Start with one screen, which is the tablet's.
pub fn init(app: &mut App, size: (i32, i32)) -> Result<(), Box<dyn Error>> {
    app.backend = Some(Backend::Headless(Box::new(Headless {
        renderer: PixmanRenderer::new()?,
        screens: Vec::new(),
        canvases: Canvases::default(),
    })));
    connect(app, "headless", size)?;
    Ok(())
}

/// Plug in a screen with a single 60 Hz mode.
pub fn connect(app: &mut App, name: &str, size: (i32, i32)) -> Result<MonitorId, Box<dyn Error>> {
    let mode = Mode {
        size: size.into(),
        refresh: 60_000,
    };
    connect_with_modes(app, name, vec![mode], mode)
}

/// Plug in a screen with explicit supported modes and a preferred mode.
pub fn connect_with_modes(
    app: &mut App,
    name: &str,
    modes: Vec<Mode>,
    preferred: Mode,
) -> Result<MonitorId, Box<dyn Error>> {
    let mut physical = virtual_output();
    physical.model = name.into();
    let id = app.add_output_with_modes(name.into(), physical, modes, preferred, None);
    let damage = OutputDamageTracker::from_output(app.monitors.output_of(id).ok_or("no output")?);
    let Some(Backend::Headless(headless)) = &mut app.backend else {
        return Err("this has real screens".into());
    };
    headless.screens.push(Screen {
        id,
        pictures: Pictures::default(),
        image: headless.renderer.create_buffer(
            Fourcc::Xrgb8888,
            (preferred.size.w, preferred.size.h).into(),
        )?,
        damage,
        size: preferred.size,
        enabled: true,
    });
    Ok(id)
}

/// Unplug a screen.
pub fn disconnect(app: &mut App, id: MonitorId) {
    if !app.remove_output(id) {
        return;
    }
    if let Some(Backend::Headless(headless)) = &mut app.backend {
        headless.screens.retain(|screen| screen.id != id);
    }
    // If unplugging the last enabled monitor woke a disabled one, re-enable it here too.
    for id in app.monitors.enabled_ids() {
        let Some(output) = app.monitors.output_of(id).cloned() else {
            continue;
        };
        let Some(mode) = output.current_mode() else {
            continue;
        };
        if let Some(Backend::Headless(headless)) = &mut app.backend {
            if headless.screens.iter().any(|s| s.id == id && !s.enabled) {
                let _ = headless.enable_output(id, mode, &output);
            }
        }
    }
}

fn screen(screens: &mut [Screen], id: MonitorId) -> Result<&mut Screen, &'static str> {
    let mut screens = screens.iter_mut();
    screens.find(|s| s.id == id).ok_or("no such screen")
}

impl Headless {
    pub fn record(&mut self, scene: &Scene, shot: &Shot) -> Result<Option<Taken>, Box<dyn Error>> {
        let pictures = &mut screen(&mut self.screens, scene.monitor.id)?.pictures;
        let renderer = &mut self.renderer;
        capture::record(scene, renderer, pictures, &mut self.canvases, shot)
    }

    pub fn draw(&mut self, scene: &Scene) -> Result<Drawn, Box<dyn Error>> {
        let screen = screen(&mut self.screens, scene.monitor.id)?;
        if !screen.enabled {
            return Ok(Drawn::Not);
        }
        let renderer = &mut self.renderer;
        let pictures = &mut screen.pictures;
        let elements = render::elements(scene, renderer, pictures, PointerIn::Picture, true);
        screen.show(renderer, &elements, scene.colors.background)
    }

    pub fn set_mode(
        &mut self,
        id: MonitorId,
        mode: Mode,
        output: &Output,
    ) -> Result<(), Box<dyn Error>> {
        let screen = screen(&mut self.screens, id)?;
        if screen.size != mode.size {
            screen.image = self
                .renderer
                .create_buffer(Fourcc::Xrgb8888, (mode.size.w, mode.size.h).into())?;
            screen.size = mode.size;
        }
        screen.damage = OutputDamageTracker::from_output(output);
        Ok(())
    }

    pub fn disable_output(&mut self, id: MonitorId) -> Result<(), Box<dyn Error>> {
        let screen = screen(&mut self.screens, id)?;
        screen.enabled = false;
        Ok(())
    }

    pub fn enable_output(
        &mut self,
        id: MonitorId,
        mode: Mode,
        output: &Output,
    ) -> Result<(), Box<dyn Error>> {
        self.set_mode(id, mode, output)?;
        let screen = screen(&mut self.screens, id)?;
        screen.enabled = true;
        Ok(())
    }

    /// The last frame drawn, as rows of blue, green, red, unused bytes.
    pub fn pixels(&mut self, id: MonitorId) -> Result<Vec<u8>, Box<dyn Error>> {
        let screen = screen(&mut self.screens, id)?;
        let target = self.renderer.bind(&mut screen.image)?;
        let region = Rectangle::from_size((screen.size.w, screen.size.h).into());
        let mapping = self
            .renderer
            .copy_framebuffer(&target, region, Fourcc::Xrgb8888)?;
        Ok(self.renderer.map_texture(&mapping)?.to_vec())
    }
}

impl Screen {
    fn show(
        &mut self,
        renderer: &mut PixmanRenderer,
        elements: &[impl RenderElement<PixmanRenderer>],
        background: Color32F,
    ) -> Result<Drawn, Box<dyn Error>> {
        let mut target = renderer.bind(&mut self.image)?;
        let drawn = self
            .damage
            .render_output(renderer, &mut target, 1, elements, background)?;
        Ok(match drawn.damage {
            Some(_) => Drawn::Unannounced(drawn.states),
            None => Drawn::Unchanged(drawn.states),
        })
    }
}
