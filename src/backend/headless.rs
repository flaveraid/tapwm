//! Draws into memory. Used by the tests and the demo to run the whole
//! compositor with real apps and pretend fingers, but no screen.

use std::error::Error;

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            damage::OutputDamageTracker,
            pixman::{PixmanRenderer, PixmanTexture},
            Bind, ExportMem, Offscreen,
        },
    },
    output::Mode,
    reexports::pixman::Image,
    utils::Rectangle,
};

use super::Backend;
use crate::{
    capture::{self, Canvases, Shot, Source, Taken},
    closing::Pictures,
    render::{self, PointerIn},
    state::{virtual_output, App},
};

pub struct Headless {
    renderer: PixmanRenderer,
    pictures: Pictures<PixmanTexture>,
    pub canvases: Canvases<Image<'static, 'static>>,
    image: Image<'static, 'static>,
    damage: OutputDamageTracker,
    size: (i32, i32),
}

pub fn init(app: &mut App, size: (i32, i32)) -> Result<(), Box<dyn Error>> {
    let mut renderer = PixmanRenderer::new()?;
    let image = renderer.create_buffer(Fourcc::Xrgb8888, size.into())?;
    let mode = Mode {
        size: size.into(),
        refresh: 60_000,
    };
    app.add_output("headless".into(), virtual_output(), mode);
    let output = app.output.as_ref().ok_or("no output")?;
    app.backend = Some(Backend::Headless(Box::new(Headless {
        renderer,
        pictures: Pictures::default(),
        canvases: Canvases::default(),
        image,
        damage: OutputDamageTracker::from_output(output),
        size,
    })));
    Ok(())
}

impl Headless {
    pub fn capture(
        &mut self,
        app: &App,
        source: &Source,
        pointer: bool,
    ) -> Result<Vec<u8>, Box<dyn Error>> {
        let renderer = &mut self.renderer;
        capture::draw::<_, Image<'static, 'static>>(
            app,
            renderer,
            &mut self.pictures,
            source,
            pointer,
        )
    }

    pub fn record(&mut self, app: &App, shot: &Shot) -> Result<Option<Taken>, Box<dyn Error>> {
        let renderer = &mut self.renderer;
        capture::record(app, renderer, &mut self.pictures, &mut self.canvases, shot)
    }

    pub fn draw(&mut self, app: &mut App) -> Result<bool, Box<dyn Error>> {
        let elements = render::elements(
            app,
            &mut self.renderer,
            &mut self.pictures,
            PointerIn::Picture,
            true,
        );
        let mut target = self.renderer.bind(&mut self.image)?;
        self.damage.render_output(
            &mut self.renderer,
            &mut target,
            1,
            &elements,
            app.colors.background,
        )?;
        app.wait_one_frame();
        Ok(true)
    }

    /// The last frame drawn, as rows of blue, green, red, unused bytes.
    pub fn pixels(&mut self) -> Result<Vec<u8>, Box<dyn Error>> {
        let target = self.renderer.bind(&mut self.image)?;
        let region = Rectangle::from_size(self.size.into());
        let mapping = self
            .renderer
            .copy_framebuffer(&target, region, Fourcc::Xrgb8888)?;
        Ok(self.renderer.map_texture(&mapping)?.to_vec())
    }
}
