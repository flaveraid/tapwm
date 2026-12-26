//! Pixels, and how to fill them with shapes and text.

use std::ops::Range;

use tapdraw::{tiny_skia::Pixmap, Font, Painter};

use crate::config::Color;

/// How much of each pixel something covers. The color comes when it is drawn.
#[derive(Debug)]
pub struct Shape {
    pub width: i32,
    pub cover: Vec<u8>,
}

impl Shape {
    pub fn height(&self) -> i32 {
        self.cover.len() as i32 / self.width
    }
}

impl From<Pixmap> for Shape {
    fn from(picture: Pixmap) -> Self {
        Self {
            width: picture.width() as i32,
            cover: picture.pixels().iter().map(|pixel| pixel.alpha()).collect(),
        }
    }
}

/// A rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Damage {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Rows of blue, green, red and alpha.
#[derive(Debug, Default)]
pub struct Picture {
    /// In pixels.
    size: (u32, u32),
    pixels: Vec<u8>,
}

impl Picture {
    /// A clear one.
    pub fn new(size: (u32, u32)) -> Self {
        let pixels = vec![0; size.0 as usize * size.1 as usize * 4];
        Self { size, pixels }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Draw a shape with its corner here.
    pub fn draw(&mut self, shape: &Shape, x: i32, y: i32, color: Color) {
        for (index, cover) in shape.cover.iter().enumerate() {
            if *cover > 0 {
                let (column, row) = (index as i32 % shape.width, index as i32 / shape.width);
                self.blend(x + column, y + row, color, f32::from(*cover) / 255.0);
            }
        }
    }

    /// Draw a shape in the middle of a rectangle.
    pub fn draw_centered(&mut self, shape: &Shape, within: Damage, color: Color) {
        let x = within.x + (within.width - shape.width) / 2;
        let y = within.y + (within.height - shape.height()) / 2;
        self.draw(shape, x, y, color);
    }

    pub fn fill_rounded(&mut self, r: Damage, radius: f64, color: Color) {
        let radius = radius.min(f64::from(r.width.min(r.height)) / 2.0).max(0.0);
        // Distance into the corner square, if in one.
        let inset = |at: i32, length: i32| {
            let at = f64::from(at) + 0.5;
            (radius - at)
                .max(at - (f64::from(length) - radius))
                .max(0.0)
        };
        for y in 0..r.height {
            let down = inset(y, r.height);
            // How far a circle with the center of the corner is from the side in this row.
            let gap = |of: f64| match down {
                0.0 => 0.0,
                _ => radius - (of * of - down * down).max(0.0).sqrt(),
            };
            // Only pixels on the curve are covered in part, so only those need a closer look.
            let start = (gap(radius + 0.5) - 1.0).max(0.0) as i32;
            let end = (gap((radius - 0.5).max(0.0)).ceil() as i32).min(r.width / 2);
            self.fill_row(r.y + y, r.x + end..r.x + r.width - end, color);
            for x in (start..end).chain(r.width - end..r.width - start) {
                let distance = inset(x, r.width).hypot(down);
                let cover = (radius - distance + 0.5).clamp(0.0, 1.0);
                self.blend(r.x + x, r.y + y, color, cover as f32);
            }
        }
    }

    fn fill_row(&mut self, y: i32, columns: Range<i32>, color: Color) {
        let (width, height) = self.size;
        if !(0..height as i32).contains(&y) {
            return;
        }
        let row = y as usize * width as usize;
        let at = |x: i32| (row + x.clamp(0, width as i32) as usize) * 4;
        for pixel in self.pixels[at(columns.start)..at(columns.end)].chunks_exact_mut(4) {
            pixel.copy_from_slice(&color);
        }
    }

    fn blend(&mut self, x: i32, y: i32, color: Color, cover: f32) {
        let (width, height) = self.size;
        if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
            return;
        }
        let start = (y as usize * width as usize + x as usize) * 4;
        let pixel = &mut self.pixels[start..start + 4];
        if cover >= 1.0 {
            pixel.copy_from_slice(&color);
            return;
        }
        for (old, new) in pixel.iter_mut().zip(color) {
            let mixed = f32::from(*old) * (1.0 - cover) + f32::from(new) * cover;
            *old = mixed.round() as u8;
        }
    }
}

/// Everything is in physical pixels.
pub fn paint_text(painter: &mut Painter, text: &str, size: u32, room: f64) -> Option<Shape> {
    let weight = if text.chars().count() > 1 { 600 } else { 500 };
    let mut lay_out = |size| {
        let font = Font {
            size,
            weight,
            color: [255; 3],
        };
        painter.fit(text, font, f64::INFINITY)
    };
    let mut label = lay_out(size)?;
    let mut size = f64::from(size);
    if label.width > room {
        size = (size * room / label.width).floor().max(1.0);
        label = lay_out(size as u32)?;
    }
    // Letters can reach a little outside.
    let height = size * 1.6;
    let mut picture = Pixmap::new((label.width + 2.0).ceil() as u32, height.ceil() as u32)?;
    // In the middle of the height of a capital letter, so that all labels in a row line up.
    let line = height / 2.0 + size * 0.35;
    label.draw(&mut picture.as_mut(), 1.0, line, 1.0);
    Some(picture.into())
}
