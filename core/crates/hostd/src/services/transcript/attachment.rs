//! The bytes of an image a user message was sent with (`ReadMessageAttachment`, ADR 0018). Only what the sealed
//! content of an item of that session names is served, under the same vault rules as the text of the message.

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::transcript::v1::ReadMessageAttachmentResponse;
use fugue_transcript::Content;
use fugue_vendor_contract::{MAX_ATTACHMENTS, MAX_ATTACHMENT_BYTES};

use super::{item_error, no_item, session_error, Transcripts};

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
            reads.stored_item(&of, &id).map_err(item_error)?.ok_or_else(no_item).map(Some)
        });
        let (stored, epoch) = read.await?.zip(epoch).ok_or_else(locked)?;
        let Some(Content::UserMessage(message)) = self.opened(session, &stored).await? else { return Err(missing()) };
        let file = message.files.into_iter().nth(index).ok_or_else(missing)?;
        if file.pieces.is_empty() || file.pieces.len() > MAX_PIECES {
            return Err(missing());
        }
        // Sized at once, so that a large image is not copied while it grows.
        let mut data = Vec::with_capacity(usize::try_from(file.size).unwrap_or(0).min(MAX_ATTACHMENT_BYTES));
        // A few pieces a call, so a large image neither queues one call each nor holds the store long.
        let mut rest = file.pieces.as_slice();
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
        let info = fugue_imagehdr::inspect(&data).map_err(|_| missing())?;
        #[cfg(test)]
        if let Some(run) = self.before_answer.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            run();
        }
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
