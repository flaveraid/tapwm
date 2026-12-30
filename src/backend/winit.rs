//! Runs tapwm inside a window on another desktop, for development.

use std::error::Error;

use smithay::{
    backend::{
        egl::EGLDevice,
        renderer::{
            damage::OutputDamageTracker,
            gles::{GlesRenderer, GlesTexture},
            ImportDma,
        },
        winit::{self as smithay_winit, WinitEvent, WinitGraphicsBackend},
    },
    input::pointer::CursorImageStatus,
    output::Mode,
    reexports::winit::{dpi::LogicalSize, window::Window as HostWindow},
    utils::Transform,
    wayland::dmabuf::DmabufFeedbackBuilder,
};
use tracing::{info, warn};

use super::Backend;
use crate::{
    capture::{self, Canvases, Shot, Source, Taken},
    closing::Pictures,
    render::{self, PointerIn},
    state::{virtual_output, App},
    timing::Timed,
};

pub struct Winit {
    pub graphics: WinitGraphicsBackend<GlesRenderer>,
    pictures: Pictures<GlesTexture>,
    pub canvases: Canvases<GlesTexture>,
    damage: OutputDamageTracker,
    /// The whole window has to be repainted, for example after a resize.
    repaint: bool,
}

pub fn init(app: &mut App) -> Result<(), Box<dyn Error>> {
    // The Surface Pro's 3:2 shape at a size that fits on most desktops.
    let attributes = HostWindow::default_attributes()
        .with_inner_size(LogicalSize::new(1200.0, 800.0))
        .with_title("tapwm");
    let (mut graphics, events) = smithay_winit::init_from_attributes::<GlesRenderer>(attributes)?;

    let mode = Mode {
        size: graphics.window_size(),
        refresh: 60_000,
    };
    if app.options.scale.or(app.config.scale).is_none() {
        app.options.scale = Some((graphics.scale_factor().round() as i32).max(1));
    }
    app.add_output("winit".into(), virtual_output(), mode);
    let output = app.monitor.output.as_ref().ok_or("no output")?;
    // OpenGL draws upside down compared to Wayland.
    output.change_current_state(None, Some(Transform::Flipped180), None, None);
    let damage = OutputDamageTracker::from_output(output);

    if let Err(err) = advertise_dmabuf(app, &mut graphics) {
        info!(%err, "GPU buffer sharing is off, apps will draw in software");
    }

    app.backend = Some(Backend::Winit(Box::new(Winit {
        graphics,
        pictures: Pictures::default(),
        canvases: Canvases::default(),
        damage,
        repaint: true,
    })));

    app.loop_handle
        .insert_source(events, |event, _, app| match event {
            WinitEvent::Resized { size, .. } => {
                app.resize_output(size);
                app.repaint_host_window();
            }
            WinitEvent::Input(event) => app.process_input(event),
            WinitEvent::Redraw => app.repaint_host_window(),
            WinitEvent::Focus(false) => app.touch_cancelled(),
            WinitEvent::Focus(true) => {}
            WinitEvent::CloseRequested => app.quit(),
        })
        .map_err(|err| err.error)?;
    Ok(())
}

fn advertise_dmabuf(
    app: &mut App,
    graphics: &mut WinitGraphicsBackend<GlesRenderer>,
) -> Result<(), Box<dyn Error>> {
    let display = graphics.renderer().egl_context().display();
    let node = EGLDevice::device_for_display(display)?
        .try_get_render_node()?
        .ok_or("the host has no GPU device")?;
    let formats = graphics.renderer().dmabuf_formats();
    let feedback = DmabufFeedbackBuilder::new(node.dev_id(), formats).build()?;
    app.capture.offer_graphics_card(
        node.dev_id(),
        graphics
            .renderer()
            .egl_context()
            .dmabuf_render_formats()
            .iter(),
    );
    app.dmabuf_state
        .create_global_with_default_feedback::<App>(&app.display, &feedback);
    Ok(())
}

impl App {
    fn repaint_host_window(&mut self) {
        if let Some(Backend::Winit(winit)) = &mut self.backend {
            winit.repaint = true;
        }
        self.monitor.needs_redraw = true;
    }
}

impl Winit {
    pub fn capture(
        &mut self,
        app: &App,
        source: &Source,
        pointer: bool,
    ) -> Result<Vec<u8>, Box<dyn Error>> {
        let renderer = self.graphics.renderer();
        capture::draw::<_, GlesTexture>(app, renderer, &mut self.pictures, source, pointer)
    }

    pub fn record(&mut self, app: &App, shot: &Shot) -> Result<Option<Taken>, Box<dyn Error>> {
        let renderer = self.graphics.renderer();
        capture::record(app, renderer, &mut self.pictures, &mut self.canvases, shot)
    }

    pub fn draw(&mut self, app: &mut App) -> Result<bool, Box<dyn Error>> {
        let window = self.graphics.window();
        match &app.cursor_status {
            CursorImageStatus::Named(icon) => {
                window.set_cursor_visible(true);
                window.set_cursor(*icon);
            }
            _ => window.set_cursor_visible(false),
        }

        let age = if std::mem::take(&mut self.repaint) {
            0
        } else {
            self.graphics.buffer_age().unwrap_or(0)
        };
        let damage = {
            let (renderer, mut target) = self.graphics.bind()?;
            let (pictures, tracker) = (&mut self.pictures, &mut self.damage);
            renderer.timed("frame", |renderer| {
                let elements = render::elements(app, renderer, pictures, PointerIn::Host, true);
                let background = app.colors.background;
                renderer.timed("compose", |renderer| {
                    tracker
                        .render_output(renderer, &mut target, age, &elements, background)
                        .map(|drawn| drawn.damage.cloned())
                })
            })?
        };
        let _span = tap_profile::span("show");
        if let Some(damage) = damage {
            if let Err(err) = self.graphics.submit(Some(&damage)) {
                warn!(%err, "could not show the frame");
            }
        }
        app.wait_one_frame(app.monitor.id);
        Ok(true)
    }
}
