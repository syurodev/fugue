//! The bytes of a picture: PNG, which keeps text sharp, JPEG when a PNG would not fit, and
//! smaller when neither does.

use std::borrow::Cow;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{imageops, DynamicImage, GenericImageView, ImageEncoder, Pixel, Rgb, RgbImage};

use crate::scale::Keep;
use crate::{Fault, Media, Picture, Rect};

const JPEG_QUALITY: u8 = 90;

/// `rect` of `image` at the size `keep` allows, encoded in at most `max_bytes`.
pub(crate) fn encode_within(
    image: &DynamicImage,
    rect: Rect,
    keep: Keep,
    max_bytes: usize,
    stopped: &dyn Fn() -> bool,
) -> Result<Picture, Fault> {
    // Asked before each long step: a picture nobody waits for is not worked on.
    let going = || if stopped() { Err(Fault::Stopped) } else { Ok(()) };
    let (mut width, mut height) = keep.fit(rect.width, rect.height);
    loop {
        going()?;
        let pixels = resized(image, rect, width, height);
        going()?;
        let png = png(&pixels)?;
        let (data, media) = match png.len() <= max_bytes {
            true => (png, Media::Png),
            false => {
                going()?;
                (jpeg(&pixels)?, Media::Jpeg)
            }
        };
        if data.len() <= max_bytes {
            return Ok(Picture { data, media, width, height });
        }
        if (width, height) == (1, 1) {
            return Err(Fault::NoRoom);
        }
        (width, height) = ((width * 4 / 5).max(1), (height * 4 / 5).max(1));
    }
}

/// Copies the region alone, never the whole image; scaled by averaging the pixels it covers,
/// with no working copy in between.
fn resized(image: &DynamicImage, rect: Rect, width: u32, height: u32) -> DynamicImage {
    let Rect { x, y, width: w, height: h } = rect;
    let as_is = (width, height) == (w, h);
    match image {
        DynamicImage::ImageRgb8(rgb) => {
            let view = rgb.view(x, y, w, h);
            DynamicImage::ImageRgb8(if as_is { view.to_image() } else { imageops::thumbnail(&*view, width, height) })
        }
        other => {
            let view = other.view(x, y, w, h);
            DynamicImage::ImageRgba8(if as_is { view.to_image() } else { imageops::thumbnail(&*view, width, height) })
        }
    }
}

fn png(image: &DynamicImage) -> Result<Vec<u8>, Fault> {
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(image.as_bytes(), image.width(), image.height(), image.color().into())
        .map_err(|_| Fault::Broken)?;
    Ok(out)
}

fn jpeg(image: &DynamicImage) -> Result<Vec<u8>, Fault> {
    let flat = match image {
        DynamicImage::ImageRgb8(rgb) => Cow::Borrowed(rgb),
        other => Cow::Owned(on_white(other)),
    };
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY).encode_image(flat.as_ref()).map_err(|_| Fault::Broken)?;
    Ok(out)
}

/// JPEG has no alpha, and what is transparent must not turn black.
fn on_white(image: &DynamicImage) -> RgbImage {
    RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let pixel = image.get_pixel(x, y).to_rgba();
        let alpha = u32::from(pixel[3]);
        let mix = |c: u8| ((u32::from(c) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        Rgb([mix(pixel[0]), mix(pixel[1]), mix(pixel[2])])
    })
}
