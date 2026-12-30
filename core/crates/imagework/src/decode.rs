//! One decode, and the two pictures made of it.

use std::io::Cursor;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::encode::encode_within;
use crate::scale::Keep;
use crate::{Fault, Media, Picture, Rect, MAX_DECODE_BYTES};

/// A decoded image, oriented and of 8 bits a channel. It is as large as the image: drop it as
/// soon as the picture is made.
pub struct Decoded {
    image: DynamicImage,
    stopped: Box<dyn Fn() -> bool + Send>,
}

/// Decodes `raw`; of an animation the first frame.
pub fn decode(raw: &[u8]) -> Result<Decoded, Fault> {
    let info = fugue_imagehdr::inspect(raw).map_err(|refusal| match refusal {
        fugue_imagehdr::Refusal::Unsupported => Fault::Unsupported,
        fugue_imagehdr::Refusal::TooLarge => Fault::TooLarge,
    })?;
    let format = match info.media {
        Media::Png => ImageFormat::Png,
        Media::Jpeg => ImageFormat::Jpeg,
        Media::Gif => ImageFormat::Gif,
        Media::Webp => ImageFormat::WebP,
    };
    let mut reader = ImageReader::with_format(Cursor::new(raw), format);
    let mut limits = Limits::default();
    // What the header announced and was judged by: a file whose data say more is refused.
    limits.max_image_width = Some(info.width);
    limits.max_image_height = Some(info.height);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(fault)?;
    if decoder.total_bytes() > MAX_DECODE_BYTES {
        return Err(Fault::TooLarge);
    }
    // Metadata that cannot be read means no turning, as for the app that shows the image.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = eight_bits(DynamicImage::from_decoder(decoder).map_err(fault)?);
    image.apply_orientation(orientation);
    Ok(Decoded { image, stopped: Box::new(|| false) })
}

fn fault(error: image::ImageError) -> Fault {
    match error {
        image::ImageError::Limits(_) => Fault::TooLarge,
        // The decoder's words may quote the file.
        _ => Fault::Broken,
    }
}

/// RGB or RGBA of 8 bits, so that every later step deals with two layouts and a picture is no
/// larger than it needs to be.
fn eight_bits(image: DynamicImage) -> DynamicImage {
    match image {
        DynamicImage::ImageRgb8(_) | DynamicImage::ImageRgba8(_) => image,
        other if other.color().has_alpha() => DynamicImage::ImageRgba8(other.into_rgba8()),
        other => DynamicImage::ImageRgb8(other.into_rgb8()),
    }
}

impl Decoded {
    /// Has [`Decoded::overview`] and [`Decoded::region`] give up once `stopped` says so.
    pub fn stop_when(&mut self, stopped: impl Fn() -> bool + Send + 'static) {
        self.stopped = Box::new(stopped);
    }

    /// The width and height as shown.
    pub fn size(&self) -> (u32, u32) {
        (self.image.width(), self.image.height())
    }

    /// The whole image, no larger than `keep` and `max_bytes` allow.
    pub fn overview(&self, keep: Keep, max_bytes: usize) -> Result<Picture, Fault> {
        let (width, height) = self.size();
        encode_within(&self.image, Rect { x: 0, y: 0, width, height }, keep, max_bytes, &self.stopped)
    }

    /// The part of `x`, `y`, `width`, `height` that is on the image, at the original resolution
    /// unless `keep` or `max_bytes` ask for less: the picture's size says which it was.
    pub fn region(&self, x: i64, y: i64, width: i64, height: i64, keep: Keep, max_bytes: usize) -> Result<(Picture, Rect), Fault> {
        let (of_width, of_height) = self.size();
        let (x, width) = clip(x, width, of_width)?;
        let (y, height) = clip(y, height, of_height)?;
        let rect = Rect { x, y, width, height };
        encode_within(&self.image, rect, keep, max_bytes, &self.stopped).map(|picture| (picture, rect))
    }
}

/// The overlap of `start..start + length` with `0..side`.
fn clip(start: i64, length: i64, side: u32) -> Result<(u32, u32), Fault> {
    let end = start.saturating_add(length).min(i64::from(side));
    let start = start.max(0);
    match (u32::try_from(start), u32::try_from(end.saturating_sub(start))) {
        (Ok(start), Ok(length)) if length > 0 && start < side => Ok((start, length)),
        _ => Err(Fault::Outside),
    }
}
