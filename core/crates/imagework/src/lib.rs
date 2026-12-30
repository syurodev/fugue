//! Purpose: the pixel work on an attached image: decode it within bounds, scale it down to an
//! overview, cut a region out of it and encode the result. Input is untrusted: the header is
//! judged by `fugue-imagehdr` before any decode and the decoder gets explicit limits.
//! All coordinates are of the image as it is shown, that is with its EXIF orientation applied.
//! Everything here blocks and holds no state; who may call it, and how many at once, is the
//! caller's to decide.
//! Owner: Fugue core maintainers (FUG-703).
//! Callers: `fugue-hostd`, and later a native harness.

mod decode;
mod encode;
mod scale;
#[cfg(test)]
mod tests;

use std::fmt;

pub use decode::{decode, Decoded};
pub use fugue_imagehdr::Media;
pub use scale::Keep;

/// The most one decode may allocate. 50 megapixels of RGBA are 200 MB; a PNG of 16 bits a
/// channel over 32 megapixels is refused.
pub const MAX_DECODE_BYTES: u64 = 256 << 20;

/// Why an image could not be worked on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Not a PNG, JPEG, GIF or WebP.
    Unsupported,
    /// Over the caps of `fugue-imagehdr`, or too large to decode.
    TooLarge,
    /// The data does not decode.
    Broken,
    /// The region has no pixel of the image.
    Outside,
    /// No size of the picture fits in the bytes allowed.
    NoRoom,
    /// The caller said to stop, by [`Decoded::stop_when`].
    Stopped,
}

/// An encoded picture, a PNG or a JPEG.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub data: Vec<u8>,
    pub media: Media,
    pub width: u32,
    pub height: u32,
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (media, width, height) = (self.media, self.width, self.height);
        f.debug_struct("Picture").field("media", &media).field("width", &width).field("height", &height).finish_non_exhaustive()
    }
}

/// A rectangle in the pixels of the original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}
