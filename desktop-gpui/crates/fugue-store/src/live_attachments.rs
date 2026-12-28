//! The pictures of the user's messages on a live transcript (FUG-683): the reads, the decoding of an answer off the UI
//! thread, and the release of the textures of pictures the cache no longer holds.

use fugue_hostlink::{ImagePayload, RpcFailure};
use gpui::{App, AppContext as _, Context};
use tokio::sync::{watch, Mutex};

use crate::image_cache::{Decoded, ViewState, Wanted};
use crate::transcript::Transcript;

/// One picture of a message is decoded at a time in the whole app: each may take some hundred megabytes while it is.
static DECODING: Mutex<()> = Mutex::const_new(());

/// Decodes when its turn comes. When what it is for is let go before that, it gives up and drops the bytes.
async fn decode_in_turn(turn: &Mutex<()>, payload: ImagePayload, wanted: Wanted, mut let_go: watch::Receiver<()>) -> Option<Decoded> {
    let _turn = tokio::select! {
        biased;
        // Nothing is ever sent: this ends only when the other side is dropped.
        _ = let_go.changed() => return None,
        turn = turn.lock() => turn,
    };
    Some(Decoded::of(&payload, wanted))
}

/// The read an answer belongs to: session, item, file index and, for an opened picture's, its opening.
type Answered = (String, String, u32, Option<u64>);

impl Transcript {
    /// Reads the thumbnail of an attachment unless it is cached or on its way. Rows call this as they are drawn.
    pub fn request_attachment(&mut self, item_id: &str, index: u32, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        let reads = live.rows.request_attachment(item_id, index);
        if !reads.is_empty() {
            live.send(reads);
            cx.notify();
        }
    }

    /// Reads an image at a screen's size for the reader who opened it. `opening` names this opening, to close it.
    pub fn open_attachment(&mut self, opening: u64, item_id: &str, index: u32, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        let reads = live.rows.open_attachment(opening, item_id, index);
        live.send(reads);
        cx.notify();
    }

    pub fn close_attachment(&mut self, opening: u64) {
        if let Some(live) = self.live.as_mut() {
            live.rows.close_attachment(opening);
        }
    }

    /// The pane of this transcript is let go: the pictures go, and an opened one closes its viewer.
    pub(crate) fn release_pane(&mut self, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        live.rows.close_pictures();
        self.release_pictures(cx);
        cx.notify();
    }

    pub(crate) fn reconnected_pictures(&mut self, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        let reads = live.rows.pictures_reconnected();
        live.send(reads);
        cx.notify();
    }

    pub fn viewed_attachment(&self, item_id: &str, index: u32) -> Option<ViewState> {
        self.rows()?.viewed_attachment(item_id, index)
    }

    pub(super) fn attachment_answered(&mut self, read: Answered, result: Result<ImagePayload, RpcFailure>, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_ref() else { return };
        let wanted = live.rows.wanted_attachment(&read.0, &read.1, read.2);
        if wanted.is_empty() {
            return;
        }
        let payload = match result {
            Ok(payload) => payload,
            Err(error) => return self.attachment_ready(&read, Err(error), cx),
        };
        let let_go = live.rows.picture_let_go(wanted);
        let decoding = cx.background_spawn(decode_in_turn(&DECODING, payload, wanted, let_go));
        cx.spawn(async move |this, cx| {
            let Some(decoded) = decoding.await else { return };
            this.update(cx, |this, cx| this.attachment_ready(&read, Ok(decoded), cx)).ok();
        })
        .detach();
    }

    fn attachment_ready(&mut self, read: &Answered, result: Result<Decoded, RpcFailure>, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        let (session_id, item_id, index, opening) = read;
        let step = live.rows.on_attachment(session_id, item_id, *index, *opening, result);
        self.finish(step, cx);
    }

    pub(super) fn drop_pictures(&mut self, cx: &mut App) {
        let Some(live) = self.live.as_mut() else { return };
        live.rows.clear_images();
        for picture in live.rows.take_retired_pictures() {
            cx.defer(move |cx| cx.drop_image(picture, None));
        }
    }

    /// Frees the textures of the thumbnails that left the cache.
    pub(super) fn release_pictures(&mut self, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        for picture in live.rows.take_retired_pictures() {
            // Deferred: a window that is being updated now is not among those the texture is dropped from.
            cx.defer(move |cx| cx.drop_image(picture, None));
        }
    }
}

#[cfg(test)]
#[path = "live_attachments_tests.rs"]
mod tests;
