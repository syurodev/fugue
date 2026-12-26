//! Purpose: what the header of an image says: its type, sniffed from magic bytes, and its size,
//! bounded before anyone decodes a pixel. The port of `internal/imagehdr`; PNG, JPEG and GIF
//! headers are refused where Go's `image.DecodeConfig` refuses them, for the cases the parity
//! vectors name. Input is untrusted.
//! Owner: Fugue core maintainers (FUG-620).
//! Callers: the image proxy, and whatever else shows an image from outside.

mod jpeg;
mod png;
#[cfg(test)]
mod tests;
mod webp;

/// The largest accepted width or height, in pixels.
pub const MAX_SIDE: u32 = 16384;
/// The largest accepted width times height (50 megapixels).
pub const MAX_PIXELS: u64 = 50_000_000;

/// The types an image may have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    Png,
    Jpeg,
    Gif,
    Webp,
}

impl Media {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
        }
    }
}

/// What the header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    pub media: Media,
    pub width: u32,
    pub height: u32,
}

/// Why an image is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Not a PNG, JPEG, GIF or WebP, or no readable header.
    Unsupported,
    /// A side or the area is over the cap.
    TooLarge,
}

/// Reads the type and the size from the header of `raw` and enforces the caps.
pub fn inspect(raw: &[u8]) -> Result<Info, Refusal> {
    let media = sniff(raw).ok_or(Refusal::Unsupported)?;
    let size = match media {
        Media::Png => png::size(raw),
        Media::Jpeg => jpeg::size(raw),
        Media::Gif => gif_size(raw),
        Media::Webp => webp::size(raw),
    };
    let (width, height) = size.filter(|&(width, height)| width > 0 && height > 0).ok_or(Refusal::Unsupported)?;
    if width > MAX_SIDE || height > MAX_SIDE || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(Refusal::TooLarge);
    }
    Ok(Info { media, width, height })
}

fn sniff(raw: &[u8]) -> Option<Media> {
    if raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(Media::Png)
    } else if raw.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(Media::Jpeg)
    } else if raw.starts_with(b"GIF87a") || raw.starts_with(b"GIF89a") {
        Some(Media::Gif)
    } else if raw.starts_with(b"RIFF") && raw.get(8..12) == Some(b"WEBP") {
        Some(Media::Webp)
    } else {
        None
    }
}

/// The logical screen; a global colour table that is announced must be there.
fn gif_size(raw: &[u8]) -> Option<(u32, u32)> {
    let screen = raw.get(6..13)?;
    let side = |low: u8, high: u8| u32::from(u16::from_le_bytes([low, high]));
    let [w0, w1, h0, h1, flags, ..] = *screen else { return None };
    if flags & 0x80 != 0 {
        raw.get(13..13 + (3 << (1 + (flags & 7))))?;
    }
    Some((side(w0, w1), side(h0, h1)))
}
