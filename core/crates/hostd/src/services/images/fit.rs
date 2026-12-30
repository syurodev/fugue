//! What of a message goes to the model as it is, what goes as a smaller overview with a note, and
//! what is refused before anything starts, so that the line the vendor is written stays under the
//! cap. The same input gives the same output, so a retry sends the same.

use std::sync::Arc;

use fugue_imagehdr::Refusal;
use fugue_imagework::{Keep, MAX_DECODE_BYTES};
use fugue_vendor_contract::composer::format_attachment_size;
use fugue_vendor_contract::{base64_len, bytes_in, sanitize_attachment_name, Attachment, AttachmentKind, ImageLimits};
use tokio_util::sync::CancellationToken;

use super::image_id;

/// An overview with a long edge under this, or under the image's own, cannot be read.
const MIN_EDGE: u32 = 1000;
/// The most bytes of a file's name in a refusal, which must stay short enough to be passed on whole.
const NAME_BYTES: usize = 96;

/// The bytes a text takes in the line, escaped as the adapters write JSON.
fn wire_len(text: &str) -> usize {
    text.chars()
        .map(|c| match c {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => 6,
            c if c < ' ' => 6,
            c => c.len_utf8(),
        })
        .sum()
}

/// The name as a refusal says it, cut between two characters.
fn name(file: &Attachment) -> String {
    let mut name = sanitize_attachment_name(&file.name);
    if name.len() > NAME_BYTES {
        let end = (0..=NAME_BYTES).rev().find(|&at| name.is_char_boundary(at)).unwrap_or(0);
        name.truncate(end);
        name.push_str("...");
    }
    name
}

fn size_words(bytes: usize) -> String {
    format_attachment_size(i64::try_from(bytes).unwrap_or(i64::MAX))
}

fn keep(limits: ImageLimits) -> Keep {
    Keep { long_edge: limits.long_edge, patches: limits.patches }
}

/// The room the images share, or why there is none: the text and the PDFs cannot be made smaller.
fn image_room(text: &str, files: &[Attachment], limits: ImageLimits) -> Result<usize, String> {
    let left =
        limits.files_room(wire_len(text), files.len()).ok_or("This message is too large to send. Shorten it or attach fewer files.")?;
    let pdfs = files.iter().filter(|file| file.kind() == AttachmentKind::Pdf);
    let total: usize = pdfs.clone().map(|file| base64_len(file.data.len())).sum();
    left.checked_sub(total).ok_or_else(|| {
        let largest = pdfs.max_by_key(|file| file.data.len()).map(name).unwrap_or_default();
        let most = size_words(bytes_in(left));
        format!("\"{largest}\" is too large to send: the PDFs of one message can be at most {most} together.")
    })
}

/// Whether `file` can go byte for byte, in `room`.
fn as_it_is(file: &Attachment, room: usize, limits: ImageLimits) -> bool {
    if base64_len(file.data.len()) > room {
        return false;
    }
    match fugue_imagehdr::inspect(&file.data) {
        // Turned or not, the same sides.
        Ok(info) => keep(limits).holds(info.width, info.height),
        // What the header does not tell is left to the API, as before.
        Err(Refusal::Unsupported) => true,
        Err(Refusal::TooLarge) => false,
    }
}

/// Whether every file of the message goes as it is: then nothing is decoded.
pub(crate) fn all_as_they_are(text: &str, files: &[Attachment], limits: ImageLimits) -> bool {
    let Ok(mut room) = image_room(text, files, limits) else { return false };
    files.iter().filter(|file| file.kind() == AttachmentKind::Image).all(|file| {
        let fits = as_it_is(file, room, limits);
        room = room.saturating_sub(base64_len(file.data.len()));
        fits
    })
}

/// The note that goes to the model beside an overview.
fn note(id: &str, shown: (u32, u32), original: (u32, u32), tool: Option<&str>) -> String {
    let ((w, h), (width, height)) = (shown, original);
    let percent = u64::from(w) * 100 / u64::from(width.max(1));
    let how = match tool {
        Some(tool) => format!(
            "Small text may be unreadable in it: call {tool} with this id and x, y, width, height in pixels of the \
             original to see a region at full resolution."
        ),
        None => "Small text may be unreadable in it.".to_owned(),
    };
    format!("[Image {id}: the picture above is a {w}x{h} overview ({percent}%) of a {width}x{height} original. {how}]")
}

/// `file` as an overview of at most `room` in base64.
fn overview(
    file: &Attachment,
    room: usize,
    limits: ImageLimits,
    tool: Option<&str>,
    gone: &CancellationToken,
) -> Result<Attachment, String> {
    let named = name(file);
    let size = fugue_imagehdr::inspect(&file.data);
    if size == Err(Refusal::TooLarge) {
        let megapixels = fugue_imagehdr::MAX_PIXELS / 1_000_000;
        let side = fugue_imagehdr::MAX_SIDE;
        return Err(format!("\"{named}\" is too large: an image can be at most {side} pixels a side and {megapixels} megapixels."));
    }
    // What cannot be scaled down goes as it is when the API may still take it.
    let unchanged = |why: String| {
        let sides_fit = size.is_ok_and(|info| info.width.max(info.height) <= limits.max_side);
        match sides_fit && base64_len(file.data.len()) <= room {
            true => Ok(file.clone()),
            false => Err(why),
        }
    };
    let unreadable = || {
        format!(
            "\"{named}\" cannot be scaled down to fit. An image that cannot be read here can be at most {} \
             pixels a side and {}.",
            limits.max_side,
            size_words(bytes_in(room))
        )
    };
    let mut decoded = match fugue_imagework::decode(&file.data) {
        Ok(decoded) => decoded,
        Err(fugue_imagework::Fault::TooLarge) => {
            return unchanged(format!(
                "\"{named}\" is too large to scale down: it would take more than {} of memory.",
                size_words(usize::try_from(MAX_DECODE_BYTES).unwrap_or(usize::MAX))
            ))
        }
        Err(_) => return unchanged(unreadable()),
    };
    let original = decoded.size();
    let token = gone.clone();
    decoded.stop_when(move || token.is_cancelled());
    // PNG first, then JPEG, at each size; a size too small to read is not sent.
    let crowded = || format!("\"{named}\" would be too small to read beside the other files. Remove some, or send it on its own.");
    let picture = decoded.overview(keep(limits), bytes_in(room)).map_err(|_| crowded())?;
    if picture.width.max(picture.height) < original.0.max(original.1).min(MIN_EDGE) {
        return Err(crowded());
    }
    let note = note(&image_id(&file.data), (picture.width, picture.height), original, tool);
    let media_type = picture.media.as_str().to_owned();
    Ok(Attachment { name: file.name.clone(), media_type, data: Arc::new(picture.data), note })
}

/// `files` as they go into the line with `text`, in their order. The images share the room left,
/// the smallest first, so that what a small one does not use goes to the larger ones. An `Err` is
/// the sentence for the user. Blocking: it decodes, one image at a time.
pub(crate) fn fit(
    text: &str,
    mut files: Vec<Attachment>,
    limits: ImageLimits,
    tool: Option<&str>,
    gone: &CancellationToken,
) -> Result<Vec<Attachment>, String> {
    let mut room = image_room(text, &files, limits)?;
    let mut images: Vec<usize> = (0..files.len()).filter(|&at| files[at].kind() == AttachmentKind::Image).collect();
    images.sort_by_key(|&at| files[at].data.len());
    let mut left = images.len();
    for at in images {
        // Nobody reads what comes of it.
        if gone.is_cancelled() {
            return Err(String::new());
        }
        let share = room / left.max(1);
        left -= 1;
        if !as_it_is(&files[at], share, limits) {
            files[at] = overview(&files[at], share, limits, tool, gone)?;
        }
        room = room.saturating_sub(base64_len(files[at].data.len()));
    }
    Ok(files)
}
