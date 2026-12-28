//! Reads pictures, such as the wallpaper.

use std::path::Path;

use image::{DynamicImage, ImageDecoder, ImageReader, Limits};

use crate::tiny_skia::{IntSize, Pixmap};

/// A picture may take this many bytes while it is read.
const LARGEST: u64 = 400 << 20;

/// Read a picture and cut it to this size, in the order of colors that screens want.
#[must_use]
pub fn shrink(path: &Path, (width, height): (u32, u32)) -> Option<Pixmap> {
    let mut reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(LARGEST);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let turn = decoder.orientation().ok();
    let picture = DynamicImage::from_decoder(decoder).ok()?;
    // Turning a small one is quicker, so it has to have room for both ways.
    let zoom = |picture: &DynamicImage, (w, h): (u32, u32)| {
        let across = f64::from(w) / f64::from(picture.width());
        across.max(f64::from(h) / f64::from(picture.height()))
    };
    let most = width.max(height);
    let factor = zoom(&picture, (most, most)).min(1.0);
    let size = |length: u32| ((f64::from(length) * factor).ceil() as u32).max(1);
    let mut picture = picture.thumbnail_exact(size(picture.width()), size(picture.height()));
    if let Some(turn) = turn {
        picture.apply_orientation(turn);
    }
    let picture = picture.resize_to_fill(width, height, image::imageops::FilterType::Triangle);
    let mut pixels = picture.into_rgba8().into_raw();
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        let part = |value: u8| (u16::from(value) * alpha / 255) as u8;
        (pixel[0], pixel[1], pixel[2]) = (part(pixel[2]), part(pixel[1]), part(pixel[0]));
    }
    Pixmap::from_vec(pixels, IntSize::from_wh(width, height)?)
}
