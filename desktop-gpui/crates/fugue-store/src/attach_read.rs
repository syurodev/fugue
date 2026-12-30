//! Reading what the user added (FUG-580). Everything here is untrusted and runs off the UI thread. A file is opened
//! without blocking, judged by its open handle (only a regular file is read), and read with a bound, so one that
//! grows cannot pass its limit. No path, name or byte is logged.

use std::fs::{File, OpenOptions};
use std::io::{Cursor, Read};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bytes::Bytes;
use fugue_hostlink::{FileKind, MAX_FILE_BYTES, MAX_FILE_FIELD_BYTES, MAX_IMAGE_SIDE};
use gpui::{ImageFormat, RenderImage};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder as _};

use crate::attach_model::{FileSource, Offered, ReadFile, ReadJob};
use crate::image_cache::raster_format;

/// The longest side of a thumbnail: twice the side of the chip's media box, for a dense screen.
const THUMB_SIDE: u32 = 96;
/// The largest a picture above a message is kept: twice its box.
const ROW_WIDTH: u32 = 440;
const ROW_HEIGHT: u32 = 320;
/// The side of one of several pictures: twice its box.
const SQUARE_SIDE: u32 = 240;
/// The longest side of an opened picture.
const VIEW_SIDE: u32 = 4096;
/// The most pixels an image may declare to be decoded: the host's own cap on an image it serves, so that nothing is
/// downloaded that is then refused. At four bytes a pixel it fits `MAX_DECODE_BYTES`; the host keeps no bytes of an
/// image that would not.
const MAX_THUMB_PIXELS: u64 = 50_000_000;
/// The most memory a decoder may take.
const MAX_DECODE_BYTES: u64 = 192 * 1024 * 1024;

/// One thing the user added: a file the user picked, dropped or pasted, or an image on the clipboard.
pub enum Picked {
    Path(PathBuf),
    Image { format: ImageFormat, bytes: Vec<u8> },
}

/// A character that would not be seen as itself: a control, a braille blank, a line separator, or one of Unicode's
/// format characters (Cf) and default ignorables. The two selectors that only choose how an emoji looks are let
/// through, and so is a space of any width.
pub(crate) fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}'
            | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
            | '\u{fe00}'..='\u{fe0d}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// The name without control, bidi or zero-width characters, and within the host's field limit with its end (the
/// extension) kept. Only used for what the client says itself; an accepted file shows the host's name.
pub fn clean_name(raw: &str) -> String {
    let mut name: String = raw.chars().filter(|c| !hidden(*c)).collect();
    if name.len() > MAX_FILE_FIELD_BYTES {
        let (mut head, mut tail) = (MAX_FILE_FIELD_BYTES - 64, name.len() - 48);
        while !name.is_char_boundary(head) {
            head -= 1;
        }
        while !name.is_char_boundary(tail) {
            tail += 1;
        }
        name = format!("{}{}", &name[..head], &name[tail..]);
    }
    if name.trim().is_empty() {
        "attachment".to_owned()
    } else {
        name
    }
}

/// The type the client has to name itself: the host does not look at bytes, so images and PDFs are named here. Empty
/// otherwise, and such a file is not attached: its path goes into the prompt (`dropped_paths.rs`).
pub fn media_type_of(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_ascii_lowercase());
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        _ => "",
    }
}

fn open(path: &Path) -> std::io::Result<File> {
    // Non-blocking, so a FIFO with no writer or a device cannot hold the open; no controlling terminal.
    let flags = rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOCTTY;
    OpenOptions::new().read(true).custom_flags(i32::try_from(flags.bits()).unwrap_or(0)).open(path)
}

/// Opens one added thing and learns what the host is asked about. A directory, FIFO, socket or device is refused
/// without being read.
pub(crate) fn inspect(picked: Picked) -> Result<Offered, String> {
    match picked {
        Picked::Image { format, bytes } => {
            let media_type = format.mime_type();
            let name = format!("image.{}", media_type.rsplit(['/', '+']).next().unwrap_or("png"));
            let size = bytes.len() as u64;
            Ok(Offered { name, media_type: media_type.to_owned(), size, source: FileSource::Memory(bytes.into()) })
        }
        Picked::Path(path) => {
            let name = clean_name(&path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()));
            let file = open(&path).map_err(|_| format!("\"{name}\" could not be opened."))?;
            let meta = file.metadata().map_err(|_| format!("\"{name}\" could not be opened."))?;
            if !meta.is_file() {
                return Err(format!("\"{name}\" is not a file."));
            }
            let media_type = media_type_of(&name).to_owned();
            Ok(Offered { name, media_type, size: meta.len(), source: FileSource::File(Arc::new(file)) })
        }
    }
}

/// The bytes of an accepted file, checked against the size the host judged, and a thumbnail for an image.
pub(crate) fn read(job: ReadJob) -> Result<ReadFile, String> {
    let name = &job.name;
    if job.size > MAX_FILE_BYTES {
        return Err(format!("\"{name}\" is too large to attach."));
    }
    let data = match job.source {
        FileSource::Memory(bytes) => bytes,
        // Never asked for: it has no bytes.
        FileSource::Named(_) => return Err(format!("\"{name}\" is sent by its path.")),
        FileSource::File(file) => {
            let mut buffer = Vec::with_capacity(usize::try_from(job.size).unwrap_or(0) + 1);
            (&*file).take(job.size + 1).read_to_end(&mut buffer).map_err(|_| format!("\"{name}\" could not be read."))?;
            Bytes::from(buffer)
        }
    };
    if data.len() as u64 != job.size {
        return Err(format!("\"{name}\" changed while it was read. Add it again."));
    }
    let thumb = (job.kind == FileKind::Image).then(|| thumbnail(&job.media_type, &data)).flatten();
    Ok(ReadFile { data, thumb })
}

fn reader(format: image::ImageFormat, data: &[u8]) -> image::ImageReader<Cursor<&[u8]>> {
    image::ImageReader::with_format(Cursor::new(data), format)
}

/// A small picture of an image, or nothing: the header is read and bounded before any pixel is decoded, and any
/// failure leaves the file with an icon.
pub(crate) fn thumbnail(media_type: &str, data: &[u8]) -> Option<Arc<RenderImage>> {
    scaled(media_type, data, Scale::Chip).map(|s| s.image)
}

/// What a picture is scaled down for. None of them scales up.
#[derive(Clone, Copy)]
pub enum Scale {
    /// A chip of the composer.
    Chip,
    /// One image above a message: twice its box, for a dense screen.
    Row,
    /// One of several: its middle square.
    Square,
    /// Opened over the window.
    View,
}

impl Scale {
    fn apply(self, image: DynamicImage) -> DynamicImage {
        let within = |image: DynamicImage, width: u32, height: u32| {
            if image.width() <= width && image.height() <= height {
                image
            } else {
                image.thumbnail(width, height)
            }
        };
        match self {
            Self::Chip => within(image, THUMB_SIDE, THUMB_SIDE),
            Self::Row => within(image, ROW_WIDTH, ROW_HEIGHT),
            Self::Square => {
                let (width, height) = (image.width(), image.height());
                let side = width.min(height);
                let square = image.crop_imm((width - side) / 2, (height - side) / 2, side, side);
                within(square, SQUARE_SIDE, SQUARE_SIDE)
            }
            Self::View => within(image, VIEW_SIDE, VIEW_SIDE),
        }
    }
}

/// A picture ready to draw, with the size of the whole image as it is shown (its camera rotation applied).
pub struct Scaled {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
}

/// Decodes bytes nobody vouched for, within bounds, and scales them down. Off the UI thread only.
pub(crate) fn scaled(media_type: &str, data: &[u8], scale: Scale) -> Option<Scaled> {
    let format = match raster_format(media_type)? {
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Gif => image::ImageFormat::Gif,
        ImageFormat::Webp => image::ImageFormat::WebP,
        _ => return None,
    };
    // A decoder that panics on a crafted file costs a picture, not the reading task.
    std::panic::catch_unwind(|| {
        let (width, height) = reader(format, data).into_dimensions().ok()?;
        let side = MAX_IMAGE_SIDE.unsigned_abs();
        if width == 0 || height == 0 || width > side || height > side || u64::from(width) * u64::from(height) > MAX_THUMB_PIXELS {
            return None;
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(width);
        limits.max_image_height = Some(height);
        limits.max_alloc = Some(MAX_DECODE_BYTES);
        let mut reader = reader(format, data);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().ok()?;
        if decoder.total_bytes() > MAX_DECODE_BYTES {
            return None;
        }
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        let mut whole = DynamicImage::from_decoder(decoder).ok()?;
        whole.apply_orientation(orientation);
        let (width, height) = (whole.width(), whole.height());
        let mut small = scale.apply(whole).into_rgba8();
        // GPUI draws BGRA.
        small.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.swap(0, 2));
        Some(Scaled { image: Arc::new(RenderImage::new(vec![image::Frame::new(small)])), width, height })
    })
    .ok()
    .flatten()
}

#[cfg(test)]
#[path = "attach_read_tests.rs"]
pub(crate) mod tests;
