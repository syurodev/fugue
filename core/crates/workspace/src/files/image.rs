//! The image of a transcript: only from a root or the temporary directory, only a raster image of
//! bounded size.

use rustix::fs::Stat;

use super::local::absolute;
use crate::fsys::{self, Place, Walk};
use crate::service::{Workspace, Workspaces};
use crate::{Error, Kind, Result};

pub const IMAGE_MAX_BYTES: usize = 10 << 20;
const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 50_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    pub media_type: &'static str,
    pub width: u32,
    pub height: u32,
}

pub struct Image {
    pub data: Vec<u8>,
    pub info: ImageInfo,
}

fn not_allowed() -> Error {
    Error::new(Kind::ImagePathNotAllowed, "the path is outside the workspace roots and the temp directory")
}

fn missing() -> Error {
    Error::new(Kind::ImageNotFound, "the image does not exist or cannot be read")
}

fn be16(raw: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes(raw.get(at..at + 2)?.try_into().ok()?)))
}

fn le16(raw: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes(raw.get(at..at + 2)?.try_into().ok()?)))
}

fn le24(raw: &[u8], at: usize) -> Option<u32> {
    let bytes = raw.get(at..at + 3)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]))
}

fn png(raw: &[u8]) -> Option<(u32, u32)> {
    if raw.get(8..16)? != b"\0\0\0\x0dIHDR" {
        return None;
    }
    let word = |at: usize| raw.get(at..at + 4)?.try_into().ok().map(u32::from_be_bytes);
    Some((word(16)?, word(20)?))
}

/// The frame header of a baseline, extended or progressive JPEG.
fn jpeg(raw: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        if *raw.get(at)? != 0xff {
            return None;
        }
        let marker = *raw.get(at + 1)?;
        match marker {
            // Fill bytes.
            0xff => at += 1,
            0x01 | 0xd0..=0xd8 => at += 2,
            0xc0..=0xc2 => return Some((be16(raw, at + 7)?, be16(raw, at + 5)?)),
            0xd9 | 0xda => return None,
            _ => at += 2 + be16(raw, at + 2)?.max(2) as usize,
        }
    }
}

fn webp(raw: &[u8]) -> Option<(u32, u32)> {
    let data = raw.get(20..)?;
    match raw.get(12..16)? {
        b"VP8 " if data.len() >= 10 && data.get(3..6)? == [0x9d, 0x01, 0x2a] => Some((le16(data, 6)? & 0x3fff, le16(data, 8)? & 0x3fff)),
        b"VP8L" if data.first() == Some(&0x2f) => {
            let bits = u32::from_le_bytes(data.get(1..5)?.try_into().ok()?);
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8X" if data.len() >= 10 => Some((le24(data, 4)? + 1, le24(data, 7)? + 1)),
        _ => None,
    }
}

/// The type from the magic bytes and the size from the header; no pixel is decoded.
pub(crate) fn inspect(raw: &[u8]) -> Result<ImageInfo> {
    let unsupported = || Error::new(Kind::ImageUnsupported, "only PNG, JPEG, GIF and WebP images are supported");
    let (media_type, size) = if raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        ("image/png", png(raw))
    } else if raw.starts_with(&[0xff, 0xd8, 0xff]) {
        ("image/jpeg", jpeg(raw))
    } else if raw.starts_with(b"GIF87a") || raw.starts_with(b"GIF89a") {
        ("image/gif", le16(raw, 6).zip(le16(raw, 8)))
    } else if raw.starts_with(b"RIFF") && raw.get(8..12) == Some(b"WEBP") {
        ("image/webp", webp(raw))
    } else {
        return Err(unsupported());
    };
    let (width, height) = size.filter(|(w, h)| *w > 0 && *h > 0).ok_or_else(unsupported)?;
    if width > MAX_SIDE || height > MAX_SIDE || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(Error::new(Kind::ImageTooLarge, "the image dimensions exceed the limit"));
    }
    Ok(ImageInfo { media_type, width, height })
}

impl Workspaces {
    /// The place of an image and whether it is in the temporary directory.
    fn image_place(&self, workspace: &Workspace, root: &str, path: &str) -> Result<(Place, bool)> {
        if !path.starts_with('/') {
            let root = self.usable_root(workspace, root)?;
            let names = fsys::clean_relative(path).ok_or_else(not_allowed)?;
            let place = fsys::walk(root.path.as_ref(), names).map_err(|err| match err {
                Walk::Outside => not_allowed(),
                Walk::Missing | Walk::Failed | Walk::Denied => missing(),
            })?;
            return Ok((place, false));
        }
        if path.split('/').any(|part| part == "..") {
            return Err(Error::new(Kind::ImagePathNotAllowed, "the path contains a parent reference"));
        }
        let place = absolute(path).ok_or_else(missing)?;
        let roots: Vec<_> = workspace
            .roots
            .iter()
            .filter(|root| !workspace.invalid_roots.contains_key(&root.name) && !crate::root::is_missing(root))
            .filter_map(|root| fsys::path_identity(root.path.as_ref()))
            .collect();
        // By the directories actually walked through, not by the text of the path.
        if place.passes_through(&roots) {
            return Ok((place, false));
        }
        let temp: Vec<_> = fsys::path_identity(&self.temp_dir).into_iter().collect();
        match place.passes_through(&temp) {
            true => Ok((place, true)),
            false => Err(not_allowed()),
        }
    }

    /// A relative path is below the named root; an absolute one must lead into a root or the
    /// temporary directory, where the file must be the user's own.
    pub fn read_local_image(&self, workspace: &Workspace, root: &str, path: &str) -> Result<Image> {
        if path.is_empty() || path.contains('\0') {
            return Err(Error::new(Kind::ImagePathNotAllowed, "the path is empty or invalid"));
        }
        let (place, temp) = self.image_place(workspace, root, path)?;
        if !place.identified() || place.passes_through(&self.own_dirs()) {
            return Err(Error::new(Kind::ImagePathNotAllowed, "the path is inside a Fugue directory"));
        }
        let (mut file, stat): (_, Stat) = place.open_regular().map_err(|_| missing())?;
        if temp && stat.st_uid != rustix::process::getuid().as_raw() {
            return Err(Error::new(Kind::ImagePathNotAllowed, "the temp file is not owned by the host user"));
        }
        let too_large = || Error::new(Kind::ImageTooLarge, "the image exceeds the 10 MiB limit");
        if super::format::FileStamp::of(&stat).size > IMAGE_MAX_BYTES as u64 {
            return Err(too_large());
        }
        let data = fsys::read_up_to(&mut file, IMAGE_MAX_BYTES + 1).map_err(|_| missing())?;
        if data.len() > IMAGE_MAX_BYTES {
            return Err(too_large());
        }
        let info = inspect(&data)?;
        Ok(Image { data, info })
    }
}
