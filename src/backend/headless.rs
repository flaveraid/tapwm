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
    output::Mode,
    reexports::pixman::Image,
    utils::{Physical, Rectangle, Size},
};

use super::Backend;
use crate::{
    capture::{self, Canvases, Shot, Source, Taken},
    closing::Pictures,
    monitors::MonitorId,
    render::{self, PointerIn},
    state::{virtual_output, App},
    timing::Timed,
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

/// Plug in a screen.
pub fn connect(app: &mut App, name: &str, size: (i32, i32)) -> Result<MonitorId, Box<dyn Error>> {
    let mode = Mode {
        size: size.into(),
        refresh: 60_000,
    };
    let mut physical = virtual_output();
    physical.model = name.into();
    let id = app.add_output(name.into(), physical, mode);
    let damage = OutputDamageTracker::from_output(app.output_of(id).ok_or("no output")?);
    let Some(Backend::Headless(headless)) = &mut app.backend else {
        return Err("this has real screens".into());
    };
    headless.screens.push(Screen {
        id,
        pictures: Pictures::default(),
        image: headless
            .renderer
            .create_buffer(Fourcc::Xrgb8888, size.into())?,
        damage,
        size: size.into(),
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
}

fn screen(screens: &mut [Screen], id: MonitorId) -> Result<&mut Screen, &'static str> {
    let mut screens = screens.iter_mut();
    screens.find(|s| s.id == id).ok_or("no such screen")
}

impl Headless {
    pub fn capture(
        &mut self,
        app: &App,
        source: &Source,
        pointer: bool,
    ) -> Result<Vec<u8>, Box<dyn Error>> {
        let pictures = &mut screen(&mut self.screens, app.monitor.id)?.pictures;
        let renderer = &mut self.renderer;
        capture::draw::<_, Image<'static, 'static>>(app, renderer, pictures, source, pointer)
    }

    pub fn record(&mut self, app: &App, shot: &Shot) -> Result<Option<Taken>, Box<dyn Error>> {
        let pictures = &mut screen(&mut self.screens, app.monitor.id)?.pictures;
        let renderer = &mut self.renderer;
        capture::record(app, renderer, pictures, &mut self.canvases, shot)
    }

    pub fn draw(&mut self, app: &mut App) -> Result<bool, Box<dyn Error>> {
        let screen = screen(&mut self.screens, app.monitor.id)?;
        let renderer = &mut self.renderer;
        renderer.timed("frame", |renderer| {
            let pictures = &mut screen.pictures;
            let elements = render::elements(app, renderer, pictures, PointerIn::Picture, true);
            screen.show(renderer, &elements, app.colors.background)
        })?;
        app.wait_one_frame(app.monitor.id);
        Ok(true)
    }

    pub fn draw_mirror(&mut self, app: &mut App, id: MonitorId) -> Result<(), Box<dyn Error>> {
        let pictures = &mut screen(&mut self.screens, app.monitor.id)?.pictures;
        let elements =
            render::elements(app, &mut self.renderer, pictures, PointerIn::Picture, true);
        let screen = screen(&mut self.screens, id)?;
        let elements = render::mirror(app, elements, screen.size);
        screen.show(&mut self.renderer, &elements, Color32F::BLACK)?;
        app.wait_one_frame(id);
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
    ) -> Result<(), Box<dyn Error>> {
        let mut target = renderer.bind(&mut self.image)?;
        self.damage
            .render_output(renderer, &mut target, 1, elements, background)?;
        Ok(())
    }
}
