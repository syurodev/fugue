//! Whether the stored transcript shows a remote image: the only thing that lets the host fetch one.

use fugue_platform::errcode::{Code, Error};
use fugue_transcript::{annotate_text, ImageAnnotation, Kind};
use fugue_vendorstore::StoredItem;

use super::content;
use super::read::hides_text;
use super::{session_error, Transcripts};

/// The messages one read of the transcript scans, and how far back the scan goes.
const IMAGE_SCAN_PAGE: usize = 500;
const IMAGE_SCAN_ITEMS: usize = 2000;

impl Transcripts {
    /// Whether one of the newest messages of the session shows `src` as a remote, allowed image.
    pub(super) async fn shows_image(&self, session: &str, src: &str) -> Result<bool, Error> {
        let mut before = 0;
        for _ in 0..IMAGE_SCAN_ITEMS / IMAGE_SCAN_PAGE {
            let items = self.store.transcript(session, before, IMAGE_SCAN_PAGE).await.map_err(session_error)?;
            let Some(oldest) = items.first() else { return Ok(false) };
            before = oldest.sequence;
            // Newest first, as the answer is likeliest there.
            let messages: Vec<&StoredItem> = items
                .iter()
                .rev()
                .filter(|item| matches!(Kind::parse(&item.kind), Kind::UserMessage | Kind::AssistantMessage))
                .filter(|item| !item.payload_id.is_empty() && !hides_text(item))
                .collect();
            let mut rest = messages.as_slice();
            while !rest.is_empty() {
                let ids = rest.iter().map(|item| item.payload_id.clone()).collect();
                let opened = self.store.open_payloads(session, ids).await?;
                if opened.is_empty() {
                    return Err(Error::new(Code::Internal, "the transcript payloads were not read"));
                }
                let (now, later) = rest.split_at(opened.len());
                for (item, plain) in now.iter().zip(opened) {
                    let kind = Kind::parse(&item.kind);
                    let Some(content) = content::decode(kind, plain?.reveal())? else { continue };
                    let view = content::item_view(content, kind, self.mask.as_ref());
                    // A user's message is plain text: no image is read in it, so none is served for it.
                    let annotations = annotate_text(&view.text, kind == Kind::UserMessage);
                    let shown = |found: &ImageAnnotation| found.src == src && found.kind == "remote" && found.allowed;
                    if annotations.is_some_and(|found| found.images.iter().any(shown)) {
                        return Ok(true);
                    }
                }
                rest = later;
            }
        }
        Ok(false)
    }
}
