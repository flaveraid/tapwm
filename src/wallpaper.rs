//! The picture behind the windows.

use std::{error::Error, io::Cursor, path::Path};

use image::{metadata::Orientation, DynamicImage, ImageDecoder, ImageReader};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                Kind,
            },
            ImportMem, Renderer,
        },
    },
    utils::{Logical, Rectangle, Size, Transform},
};
use tracing::warn;

static DEFAULT: &[u8] = include_bytes!("../assets/wallpaper.jpg");

/// Larger pictures are shrunk to this. Some graphics chips take nothing bigger.
const MAX_SIDE: u32 = 4096;

#[derive(Debug)]
pub struct Wallpaper {
    buffer: MemoryRenderBuffer,
    size: Size<i32, Logical>,
}

impl Wallpaper {
    /// Load a JPEG or PNG, or the built-in picture if there is no path or it
    /// cannot be read. `None` leaves a plain background.
    pub fn load(path: Option<&Path>) -> Option<Self> {
        if let Some(path) = path {
            match std::fs::read(path).map_err(Into::into).and_then(decode) {
                Ok(image) => return Some(Self::new(image)),
                Err(err) => warn!(?path, %err, "could not load wallpaper, using the default"),
            }
        }
        match decode(DEFAULT) {
            Ok(image) => Some(Self::new(image)),
            Err(err) => {
                warn!(%err, "could not load the default wallpaper");
                None
            }
        }
    }

    pub fn new(image: DynamicImage) -> Self {
        let mut pixels = image.into_rgba8();
        let size = (pixels.width() as i32, pixels.height() as i32);
        // Smithay wants blue first.
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        let opaque = vec![Rectangle::from_size(size.into())];
        Self {
            buffer: MemoryRenderBuffer::from_slice(
                pixels.as_raw(),
                Fourcc::Xrgb8888,
                size,
                1,
                Transform::Normal,
                Some(opaque),
            ),
            size: size.into(),
        }
    }

    /// The picture filling a screen of this size.
    pub fn element<R>(
        &self,
        renderer: &mut R,
        screen: Size<i32, Logical>,
    ) -> Result<MemoryRenderBufferRenderElement<R>, R::Error>
    where
        R: Renderer + ImportMem,
        R::TextureId: Clone + Send + 'static,
    {
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            (0.0, 0.0),
            &self.buffer,
            None,
            Some(cover(self.size, screen)),
            Some(screen),
            Kind::Unspecified,
        )
    }
}

fn decode(data: impl AsRef<[u8]>) -> Result<DynamicImage, Box<dyn Error>> {
    let reader = ImageReader::new(Cursor::new(data.as_ref())).with_guessed_format()?;
    let mut decoder = reader.into_decoder()?;
    // Phones store photos sideways with a note on which way is up.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    if image.width().max(image.height()) > MAX_SIDE {
        image = image.thumbnail(MAX_SIDE, MAX_SIDE);
    }
    Ok(image)
}

/// The centred part of the picture with the same shape as the screen.
fn cover(picture: Size<i32, Logical>, screen: Size<i32, Logical>) -> Rectangle<f64, Logical> {
    let (picture, screen) = (picture.to_f64(), screen.to_f64());
    let zoom = (screen.w / picture.w).max(screen.h / picture.h);
    let part = Size::from((screen.w / zoom, screen.h / zoom));
    let corner = ((picture.w - part.w) / 2.0, (picture.h - part.h) / 2.0);
    Rectangle::new(corner.into(), part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_is_cropped_to_the_screen_shape() {
        let wide = cover((400, 100).into(), (200, 100).into());
        assert_eq!(
            wide,
            Rectangle::new((100.0, 0.0).into(), (200.0, 100.0).into())
        );
        let tall = cover((100, 400).into(), (200, 100).into());
        assert_eq!(
            tall,
            Rectangle::new((0.0, 175.0).into(), (100.0, 50.0).into())
        );
    }

    #[test]
    fn default_loads_and_stands_in_for_a_missing_file() {
        let wallpaper = Wallpaper::load(Some(Path::new("/does/not/exist.png"))).unwrap();
        assert_eq!(wallpaper.size, (2736, 1824).into());
    }

    #[test]
    fn broken_files_are_errors_not_crashes() {
        assert!(decode(b"").is_err());
        assert!(decode(b"not a picture").is_err());
        assert!(decode(&DEFAULT[..200]).is_err());
    }
}
