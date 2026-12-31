//! Posters and pictures: decoded at the size they are shown, kept within a memory budget. No GPUI here: `ui` turns
//! [`Pixels`] into textures.

mod shelf;

use std::io::Cursor;

use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, ImageReader, RgbaImage};

pub use shelf::Shelf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("unreadable image: {0}")]
    Decode(#[from] image::ImageError),
    #[error("cannot resize: {0}")]
    Resize(#[from] fast_image_resize::ResizeError),
    #[error("not available")]
    Missing,
}

/// A decoded image, 4 bytes per pixel: blue, green, red, alpha.
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Decodes an image so that it covers `width` × `height`. It is never enlarged: the GPU does that as well.
pub fn decode(bytes: &[u8], width: u32, height: u32) -> Result<Pixels, Error> {
    decode_part(bytes, None, width, height)
}

/// Same, for a rectangle of the image: x, y, width, height.
pub fn decode_part(bytes: &[u8], part: Option<[u32; 4]>, width: u32, height: u32) -> Result<Pixels, Error> {
    let mut source = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?.decode()?;
    if let Some([x, y, w, h]) = part {
        if x >= source.width() || y >= source.height() || w == 0 || h == 0 {
            return Err(Error::Missing);
        }
        source = source.crop_imm(x, y, w, h);
    }
    let (w, h) = (source.width(), source.height());
    let ratio = (width as f32 / w as f32).max(height as f32 / h as f32).min(1.);
    let (to_w, to_h) = (((w as f32 * ratio).round() as u32).max(1), ((h as f32 * ratio).round() as u32).max(1));
    let mut image = if (to_w, to_h) == (w, h) { source.into_rgba8() } else { shrink(source, to_w, to_h)? };
    for pixel in image.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(Pixels { width: to_w, height: to_h, bgra: image.into_raw() })
}

fn shrink(source: DynamicImage, width: u32, height: u32) -> Result<RgbaImage, Error> {
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom));
    // Three channels when there is no transparency: a third less to compute.
    if source.color().has_alpha() {
        let mut out = DynamicImage::new_rgba8(width, height);
        Resizer::new().resize(&DynamicImage::from(source.into_rgba8()), &mut out, &options)?;
        return Ok(out.into_rgba8());
    }
    let mut out = DynamicImage::new_rgb8(width, height);
    Resizer::new().resize(&DynamicImage::from(source.into_rgb8()), &mut out, &options)?;
    Ok(out.into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        let image = RgbaImage::from_pixel(width, height, image::Rgba([200, 100, 50, 255]));
        image.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        bytes
    }

    #[test]
    fn covers_the_asked_size_in_bgra() {
        let pixels = decode(&png(400, 200), 100, 100).unwrap();
        assert_eq!((pixels.width, pixels.height), (200, 100));
        assert_eq!(pixels.bgra[..4], [50, 100, 200, 255]);
    }

    #[test]
    fn cuts_a_part_and_refuses_one_outside() {
        let bytes = png(400, 200);
        let pixels = decode_part(&bytes, Some([100, 50, 80, 40]), 1000, 1000).unwrap();
        assert_eq!((pixels.width, pixels.height), (80, 40));
        assert!(decode_part(&bytes, Some([400, 0, 80, 40]), 10, 10).is_err());
    }

    #[test]
    fn never_enlarges() {
        let pixels = decode(&png(40, 20), 1000, 1000).unwrap();
        assert_eq!((pixels.width, pixels.height), (40, 20));
    }

    #[test]
    fn refuses_what_is_not_an_image() {
        assert!(decode(b"<html>404</html>", 10, 10).is_err());
    }
}
