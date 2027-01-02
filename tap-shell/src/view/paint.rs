//! Draws a bar and tells the compositor what goes with that.

use std::{error::Error, time::Duration};

use wayland_client::QueueHandle;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;

use super::{Part, View};
use crate::{
    card::{damage_rects, Cover},
    config::Config,
    draw::{self, Canvas, Hover, Labels},
    map::{self, Look, Piece, Rect, RESERVED},
    pills,
    wayland::{Globals, State},
};

/// Heights of the surface: while the bar is larger, and with previews.
const GROWN: f64 = 80.0;
const TALL: f64 = 256.0;

impl View {
    /// The height that the surface needs.
    fn wanted_height(&self) -> f64 {
        let is_open = self.opened.now > 0.0 || self.opened.to > 0.0;
        if is_open || self.preview.window().is_some() {
            TALL
        } else if self.grown.now > 0.0 || self.grown.to > 0.0 {
            GROWN
        } else {
            RESERVED
        }
    }

    /// Draw if something changed and the compositor is ready for it.
    pub fn draw(
        &mut self,
        now: Duration,
        config: &Config,
        labels: &mut Labels,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        if let Some(popup) = &mut self.popup {
            popup.draw(labels, self.scale, globals, qh)?;
        }
        if let Some(cover) = &mut self.cover {
            cover.draw(globals, qh)?;
        }
        let Some(width) = self.width else {
            return Ok(());
        };
        if self.frame_pending || !(self.needs_draw || self.is_moving()) {
            return Ok(());
        }
        let was_moving = self.is_moving();
        if !was_moving {
            // Time that passed while nothing moved does not count.
            self.ticked = now;
        }
        self.tick(now);
        self.measure(config, labels);
        self.resize(width);
        let Some(size) = self.canvas.as_ref().map(|canvas| canvas.size()) else {
            return Ok(());
        };
        let Some(index) = self.buffers.free(size, self.id, &globals.shm, qh)? else {
            // Try again when the compositor returns one.
            self.needs_draw = true;
            return Ok(());
        };
        self.needs_draw = false;
        self.paint(index, config, labels, globals, qh)?;
        self.frame_pending = true;
        if self.open && self.cover.is_none() {
            self.cover = Some(self.new_cover(globals, qh));
        }
        Ok(())
    }

    /// How wide everything with text has to be, if that is not known.
    fn measure(&mut self, config: &Config, labels: &mut Labels) {
        if self.needs.is_none() {
            self.needs = Some(labels.needs(&self.strip, self.scale));
            let width = |now| labels.clock_width(now, self.scale);
            self.clock_width = self.now.as_ref().map_or(0.0, width);
            let look = Look {
                units: self.units.to,
                ..self.look(config)
            };
            let width = |text: &str| labels.pill_width(text, self.scale);
            self.pills = pills::pills(config, &self.shortcuts, &look, width);
        }
    }

    /// Have a canvas of the height that the surface needs now.
    fn resize(&mut self, width: f64) {
        let height = self.wanted_height();
        if self.height != height || self.canvas.is_none() {
            // It is at the bottom of the screen, so the mouse is elsewhere on it now.
            let by = height - self.height;
            if let Some(pos) = &mut self.mouse {
                pos.1 += by;
            }
            self.touch.moved_down(by);
            self.height = height;
            match &mut self.canvas {
                Some(canvas) => canvas.set_height(height),
                None => self.canvas = Some(Canvas::new(width, height, self.scale)),
            }
        }
    }

    /// Draw everything into a buffer, and show that.
    fn paint(
        &mut self,
        index: usize,
        config: &Config,
        labels: &mut Labels,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) -> Result<(), Box<dyn Error>> {
        let look = self.look(config);
        let pieces = self.pieces(&look);
        let places = self.preview.places(&look);
        let hover = self.preview.window().map(|window| Hover {
            window,
            x: self.preview.x(),
            on_close: self.mouse.is_some_and(|pos| places.close.contains(pos)),
        });
        let pointed = self.mouse.and_then(|pos| map::piece_at(&pieces, pos));
        let pointed = pointed.filter(|_| look.desktop && !self.open);
        let pressed = self.on_corner.filter(|(id, _)| self.is_tap(*id, config));
        let scene = draw::Scene {
            strip: &self.strip,
            needs: self.needs.as_deref().unwrap_or_default(),
            pieces: &pieces,
            look,
            pointed,
            hover,
            now: self.now.as_ref(),
            pills: &self.pills,
            pressed: pressed.map(|(_, corner)| corner),
        };
        let Some(canvas) = &mut self.canvas else {
            return Ok(());
        };
        let size = canvas.size();
        let t = crate::trace::start();
        canvas.describe(|canvas| canvas.bar(labels, &scene));
        let describe = crate::trace::elapsed(t);
        let t = crate::trace::start();
        let changed = canvas.paint_damaged();
        let paint = crate::trace::elapsed(t);
        let t = crate::trace::start();
        let buffer = self.buffers.write_rects(index, canvas, &changed)?;
        let upload = crate::trace::elapsed(t);
        crate::trace::frame(Part::Bar, size, describe, paint, upload, &changed);

        self.send_previews(
            &pieces,
            &look,
            hover.map(|hover| (hover.window, places.picture)),
        );
        self.send_region(&look, hover.map(|_| places.card), globals, qh);
        let height = self.height as u32;
        if self.sent_size != Some(height) {
            self.layer.set_size(0, height);
            self.sent_size = Some(height);
        }
        if self.sent_scale != Some(self.scale) {
            self.surface.set_buffer_scale(self.scale as i32);
            self.sent_scale = Some(self.scale);
        }
        self.surface.attach(Some(&buffer), 0, 0);
        damage_rects(&self.surface, &changed);
        self.surface.frame(qh, (self.id, Part::Bar));
        self.surface.commit();
        Ok(())
    }

    /// Have the compositor put the pictures of windows in the holes.
    fn send_previews(&mut self, pieces: &[Piece], look: &Look, hover: Option<(u32, Rect)>) {
        let on_pieces = pieces.iter().filter_map(|piece| {
            let picture = draw::picture(piece, look)?;
            Some((self.strip.windows[piece.window?].id, picture))
        });
        let previews: Vec<_> = on_pieces.chain(hover).collect();
        if previews == self.previews {
            return;
        }
        self.bar.set_previews(&previews);
        self.previews = previews;
    }

    /// Only take touches and clicks where the bar is.
    fn send_region(
        &mut self,
        look: &Look,
        hover: Option<Rect>,
        globals: &Globals,
        qh: &QueueHandle<State>,
    ) {
        let edge = Rect {
            x: 0.0,
            y: look.height - RESERVED,
            w: look.width,
            h: RESERVED,
        };
        let map = map::frame(look);
        let all = Rect {
            y: 0.0,
            h: look.height,
            ..edge
        };
        let region: Vec<Rect> = if self.open {
            vec![all]
        } else {
            // Down to the bar, so that the mouse finds the way.
            let hover = hover.map(|card| Rect {
                h: look.height - card.y,
                ..card
            });
            [edge, map].into_iter().chain(hover).collect()
        };
        if region == self.region {
            return;
        }
        let new = globals.compositor.create_region(qh, ());
        for Rect { x, y, w, h } in &region {
            new.add(*x as i32, *y as i32, w.ceil() as i32, h.ceil() as i32);
        }
        self.surface.set_input_region(Some(&new));
        new.destroy();
        self.region = region;
    }

    fn new_cover(&self, globals: &Globals, qh: &QueueHandle<State>) -> Cover {
        // Above the bar, which has the rest of that height.
        let below = (TALL - RESERVED) as i32;
        let about = (Layer::Top, "tap-shell-cover", Part::Cover);
        Cover::new(about, (&self.output, self.id), (0, below), globals, qh)
    }

    pub(super) fn uncover(&mut self) {
        if let Some(cover) = self.cover.take() {
            cover.destroy();
        }
    }
}
