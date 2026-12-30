//! The bytes of an image a user message was sent with (`ReadMessageAttachment`, ADR 0018). Only what the sealed
//! content of an item of that session names is served, under the same vault rules as the text of the message.

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::transcript::v1::ReadMessageAttachmentResponse;
use fugue_transcript::Content;
use fugue_vault::Snapshot;
use fugue_vendor_contract::{MAX_ATTACHMENTS, MAX_ATTACHMENT_BYTES};

use super::originals::Originals;
use super::{no_item, session_error, Transcripts};

/// The most memory the app decodes one image with: bytes it could not draw would be downloaded for nothing.
const MAX_DECODED_BYTES: u64 = 192 << 20;

/// A readable image within what the app decodes. A PNG of 16 bits a channel takes twice the room per pixel.
pub(in crate::services) fn drawable(data: &[u8]) -> bool {
    let Ok(info) = fugue_imagehdr::inspect(data) else { return false };
    // The bit depth is the ninth byte of the IHDR, which `inspect` has found at its place.
    let deep = info.media.as_str() == "image/png" && data.get(24) == Some(&16);
    let per_pixel = if deep { 8 } else { 4 };
    u64::from(info.width) * u64::from(info.height) * per_pixel <= MAX_DECODED_BYTES
}

/// The most messages looked through for an image, newest first.
const MAX_MESSAGES: usize = 1000;

/// Pieces of one MiB each, so this many hold the largest file.
const MAX_PIECES: usize = (MAX_ATTACHMENT_BYTES >> 20) + 1;

fn locked() -> Error {
    Error::new(Code::VendorVaultLocked, "the vault is locked; the transcript cannot be read")
}

fn missing() -> Error {
    Error::new(Code::TranscriptItemNotOpenable, "the message has no such readable attachment")
}

impl Transcripts {
    #[cfg(test)]
    pub(in crate::services) fn before_attachment_answer(&self, run: impl FnOnce() + Send + 'static) {
        *self.before_answer.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(run));
    }

    /// Runs what a test set to happen between a read and its answer.
    #[cfg(test)]
    pub(in crate::services) fn answering(&self) {
        if let Some(run) = self.before_answer.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            run();
        }
    }

    pub(in crate::services) fn originals(&self) -> &Originals {
        &self.originals
    }

    /// The name and bytes of the image `id` of a message of `session`, and the unlock they were read in: ask
    /// [`Transcripts::unchanged`] before anything made of them leaves. `None`: the session has
    /// such an image and its original was not kept.
    pub(in crate::services) async fn original(&self, session: &str, id: &str) -> Result<(Option<(String, Arc<Vec<u8>>)>, Snapshot), Error> {
        let epoch = self.read_epoch().await?.ok_or_else(locked)?;
        // The held one first: it goes only after its row is written, so one of the two answers.
        if let Some(held) = self.originals.get(session, id) {
            return Ok((Some(held), epoch));
        }
        let mut named = false;
        for stored in self.store.user_messages(session, MAX_MESSAGES).await? {
            let Some(Content::UserMessage(message)) = self.opened(session, &stored).await? else { continue };
            let Some(file) = message.files.into_iter().find(|file| file.image_id == id) else { continue };
            named = true;
            if !file.pieces.is_empty() {
                let data = self.pieces(session, &file.pieces, file.size).await?;
                return Ok((Some((file.name, Arc::new(data))), epoch));
            }
        }
        match named {
            true => Ok((None, epoch)),
            false => Err(missing()),
        }
    }

    /// Whether nothing locked the vault since `epoch`.
    pub(in crate::services) fn unchanged(&self, epoch: &Snapshot) -> bool {
        self.still(epoch)
    }

    /// One file from its sealed pieces.
    async fn pieces(&self, session: &str, ids: &[String], size: i64) -> Result<Vec<u8>, Error> {
        if ids.is_empty() || ids.len() > MAX_PIECES {
            return Err(missing());
        }
        // Sized at once, so that a large image is not copied while it grows.
        let mut data = Vec::with_capacity(usize::try_from(size).unwrap_or(0).min(MAX_ATTACHMENT_BYTES));
        // A few pieces a call, so a large image neither queues one call each nor holds the store long.
        let mut rest = ids;
        while !rest.is_empty() {
            let opened = self.store.open_payloads(session, rest.to_vec()).await?;
            rest = &rest[opened.len()..];
            for bytes in opened {
                let bytes = bytes?;
                if data.len() + bytes.reveal().len() > MAX_ATTACHMENT_BYTES {
                    return Err(missing());
                }
                data.extend_from_slice(bytes.reveal());
            }
        }
        Ok(data)
    }

    pub(in crate::services) async fn message_attachment(
        &self,
        session: &str,
        item: &str,
        index: u32,
    ) -> Result<ReadMessageAttachmentResponse, Error> {
        let index = usize::try_from(index).unwrap_or(usize::MAX);
        if session.is_empty() || item.is_empty() || index >= MAX_ATTACHMENTS {
            return Err(Error::new(Code::InvalidArgument, "a session, an item and the index of an attachment are required"));
        }
        let epoch = self.read_epoch().await?;
        let (of, id) = (session.to_owned(), item.to_owned());
        let unlocked = epoch.is_some();
        let read = self.store.reading(move |reads| {
            reads.snapshot(&of).map_err(session_error)?;
            // A locked vault is said before whether the item exists.
            if !unlocked {
                return Ok(None);
            }
            reads.stored_item(&of, &id)?.ok_or_else(no_item).map(Some)
        });
        let (stored, epoch) = read.await?.zip(epoch).ok_or_else(locked)?;
        let Some(Content::UserMessage(message)) = self.opened(session, &stored).await? else { return Err(missing()) };
        let file = message.files.into_iter().nth(index).ok_or_else(missing)?;
        let data = self.pieces(session, &file.pieces, file.size).await?;
        let info = fugue_imagehdr::inspect(&data).map_err(|_| missing())?;
        // Kept for a model that was given an overview; the app is not sent what it cannot draw.
        if !drawable(&data) {
            return Err(missing());
        }
        #[cfg(test)]
        self.answering();
        // Looked at again before the bytes go out.
        if !self.still(&epoch) {
            return Err(locked());
        }
        Ok(ReadMessageAttachmentResponse {
            data,
            media_type: info.media.as_str().to_owned(),
            width: i32::try_from(info.width).unwrap_or(i32::MAX),
            height: i32::try_from(info.height).unwrap_or(i32::MAX),
            ..Default::default()
        })
    }
}
