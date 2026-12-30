//! What a message was sent with, as the transcript keeps it: the user's own words, without the text files inlined for
//! the vendor, and of each file its name, type and size, with the bytes of an image in sealed pieces (ADR 0018).

use std::sync::Arc;

use fugue_transcript::{MessageFile, UserMessageContent};
use fugue_vendor_contract::{sanitize_attachment_name, Attachment, AttachmentKind, FileReference};
use tokio_util::sync::CancellationToken;

use super::actor::Actor;
use crate::config::LogLevel;
use crate::services::images;
use crate::services::transcript::attachment::drawable;

/// Images are kept while the session's stored payloads stay within this: half of the session's limit, so that
/// pictures do not take the room of what is said after them.
pub(crate) const KEPT_BYTES_BUDGET: u64 = 512 << 20;
/// The type a folder sent by its path is kept under.
pub(crate) const FOLDER_TYPE: &str = "inode/directory";
/// The payload kind of the pieces.
const PIECE_KIND: &str = "message_attachment";

struct SentFile {
    name: String,
    media_type: &'static str,
    size: usize,
    /// The bytes of a file that is a readable image.
    image: Option<Arc<Vec<u8>>>,
    /// Whether they are held and stored: the app can draw the image, or a model was given an
    /// overview of it and may ask for the original.
    keep: bool,
    /// Empty for a file that is no image.
    image_id: String,
    /// The path of a file or folder sent by it; empty for one sent with its bytes.
    path: String,
}

/// A message as the person gave it.
pub(super) struct Sent {
    text: String,
    files: Vec<SentFile>,
    /// Set by a Stop that came while the images were scaled down.
    pub(super) stop: Option<CancellationToken>,
}

/// The type a file is kept and served under. The declared one is the client's word, and its subtype and parameters
/// can carry anything, so none of it is kept: only which of the types the transcript tells apart it is.
fn kept_type(media_type: &str) -> &'static str {
    let essence = media_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    match essence.as_str() {
        "image/png" => "image/png",
        "image/jpeg" => "image/jpeg",
        "image/gif" => "image/gif",
        "image/webp" => "image/webp",
        "application/pdf" => "application/pdf",
        other if other.starts_with("text/") => "text/plain",
        _ => "application/octet-stream",
    }
}

impl Sent {
    pub(super) fn new(text: String, attachments: Vec<Attachment>, references: Vec<FileReference>) -> Self {
        let file = |file: Attachment| {
            let readable = file.kind() == AttachmentKind::Image && fugue_imagehdr::inspect(&file.data).is_ok();
            let keep = readable && drawable(&file.data);
            let size = file.data.len();
            // Also of an image that is not kept, so that a look at it can say so.
            let image_id = match file.kind() {
                AttachmentKind::Image => images::image_id(&file.data),
                _ => String::new(),
            };
            let media_type = kept_type(&file.media_type);
            let name = sanitize_attachment_name(&file.name);
            let image = readable.then_some(file.data);
            SentFile { image_id, name, media_type, size, image, keep, path: String::new() }
        };
        let named = |reference: FileReference| SentFile {
            name: reference.name,
            media_type: if reference.folder { FOLDER_TYPE } else { "application/octet-stream" },
            size: usize::try_from(reference.size).unwrap_or_default(),
            image: None,
            keep: false,
            image_id: String::new(),
            path: reference.path,
        };
        let files = attachments.into_iter().map(file).chain(references.into_iter().map(named)).collect();
        Self { text, files, stop: None }
    }

    /// Takes note of what `went` to the vendor: an image that did not go as it is was overviewed.
    pub(super) fn fitted(&mut self, went: &[Attachment]) {
        for file in &mut self.files {
            let Some(image) = &file.image else { continue };
            file.keep |= !went.iter().any(|sent| Arc::ptr_eq(&sent.data, image));
        }
    }

    pub(super) fn given_up(&self) -> bool {
        self.stop.as_ref().is_some_and(CancellationToken::is_cancelled)
    }

    /// Each kept image with its id and name, as the transcript will name it.
    pub(super) fn originals(&self) -> impl Iterator<Item = (&str, &str, &Arc<Vec<u8>>)> {
        let kept = self.files.iter().filter(|file| file.keep);
        kept.filter_map(|file| file.image.as_ref().map(|data| (file.image_id.as_str(), file.name.as_str(), data)))
    }
}

impl Actor {
    /// The content of the message the vendor has. Storing the bytes of its images is best effort: whatever keeps
    /// them from being stored, the message is recorded with their names and sizes and nothing is sent again.
    pub(super) async fn keep(&self, sent: Sent) -> UserMessageContent {
        let images: Vec<Arc<Vec<u8>>> = sent.files.iter().filter(|file| file.keep).filter_map(|file| file.image.clone()).collect();
        let mut pieces = Vec::new();
        if !images.is_empty() {
            let records = self.host.transcripts.records();
            match records.keep_payloads(&self.info.id, PIECE_KIND, images, KEPT_BYTES_BUDGET).await {
                Ok(kept) => pieces = kept,
                Err(err) => self.log(LogLevel::Warn, &format!("the images of a message were not kept error_code={}", err.code())),
            }
        }
        let mut pieces = pieces.into_iter();
        let files: Vec<MessageFile> = sent
            .files
            .into_iter()
            .map(|file| MessageFile {
                pieces: file.image.filter(|_| file.keep).and_then(|_| pieces.next()).unwrap_or_default(),
                image_id: file.image_id,
                name: file.name,
                media_type: file.media_type.to_owned(),
                size: i64::try_from(file.size).unwrap_or(i64::MAX),
                path: file.path,
            })
            .collect();
        let attachments = files.iter().map(|file| file.name.clone()).collect();
        UserMessageContent { text: sent.text, attachments, files }
    }
}
