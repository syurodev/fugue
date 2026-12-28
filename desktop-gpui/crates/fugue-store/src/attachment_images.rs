//! The images sent with messages (FUG-683), the third kind of `ImageKey`. A row holds a thumbnail, scaled down off
//! the UI thread, so that a screenful of photos stays far under the cache's budget and is never evicted and read again
//! in a circle. The one image the reader opens is read again at a screen's size and held only while it is open.

use std::sync::Arc;

use fugue_hostlink::pb::transcript::TranscriptMessageAttachment;
use fugue_hostlink::{ImagePayload, RpcFailure};
use gpui::RenderImage;

use super::{entry_bytes, CachedImage, ImageCache, ImageKey, ImageState, CODE_VAULT_LOCKED};
use crate::attach_read::{scaled, Scale, Scaled};
use crate::rows_model::{Change, Read, RowsState, Step};

/// The `kind` of an attachment the host marks as an image.
const KIND_IMAGE: &str = "image";

/// How the images of one message stand above it: alone at its own aspect, or several as squares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageShape {
    Single,
    Square,
}

/// An image that can be shown as a picture; the others are file chips.
pub fn is_picture(file: &TranscriptMessageAttachment) -> bool {
    file.kind == KIND_IMAGE && file.readable
}

pub fn image_shape(files: &[TranscriptMessageAttachment]) -> ImageShape {
    if files.iter().filter(|file| is_picture(file)).count() > 1 {
        ImageShape::Square
    } else {
        ImageShape::Single
    }
}

/// The image the reader opened.
#[derive(Clone, Debug)]
pub enum ViewState {
    Loading,
    Loaded(Arc<RenderImage>),
    Failed,
}

pub(super) struct Viewed {
    /// Which opening this is, so that closing an earlier one leaves this one.
    opening: u64,
    item_id: String,
    index: u32,
    state: ViewState,
}

/// What one answer is wanted for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    pub thumb: Option<ImageShape>,
    pub view: bool,
}

impl Wanted {
    pub fn is_empty(self) -> bool {
        self.thumb.is_none() && !self.view
    }
}

/// An answer scaled for what wanted it. `None` inside: the bytes could not be drawn.
#[derive(Default)]
pub struct Decoded {
    pub thumb: Option<Option<Scaled>>,
    pub view: Option<Option<Scaled>>,
}

impl Decoded {
    /// Decodes the answer for everything in `wanted`. Runs off the UI thread.
    pub fn of(payload: &ImagePayload, wanted: Wanted) -> Self {
        let draw = |scale| scaled(&payload.media_type, &payload.data, scale);
        let thumb = wanted.thumb.map(|shape| {
            draw(match shape {
                ImageShape::Single => Scale::Row,
                ImageShape::Square => Scale::Square,
            })
        });
        Self { thumb, view: wanted.view.then(|| draw(Scale::View)) }
    }
}

fn key(session_id: &str, item_id: &str, index: u32) -> ImageKey {
    ImageKey::Attachment { session_id: session_id.to_owned(), item_id: item_id.to_owned(), index }
}

impl ImageCache {
    /// Requests the thumbnail of an attachment. `Some(key)` when the caller should send `ReadMessageAttachment`.
    pub fn request_attachment(&mut self, session_id: &str, item_id: &str, index: u32, locked: bool) -> Option<ImageKey> {
        if locked || session_id.is_empty() || item_id.is_empty() {
            return None;
        }
        let key = key(session_id, item_id, index);
        if self.inflight.contains(&key) {
            return None;
        }
        if self.entries.contains_key(&key) {
            self.touch(&key);
            return None;
        }
        self.start(key.clone(), item_id);
        Some(key)
    }

    /// Puts a thumbnail that is still awaited and returns the rows to measure again. A read nothing awaits any more
    /// (the cache was cleared since) is dropped, so a late answer brings nothing back after a lock.
    pub fn on_thumbnail(&mut self, key: &ImageKey, thumb: Option<Scaled>) -> Vec<String> {
        if !self.inflight.remove(key) {
            return Vec::new();
        }
        let entry = match thumb {
            Some(Scaled { image, width, height }) => {
                let size = image.size(0);
                let pixels = |side: gpui::DevicePixels| u32::try_from(side.0).unwrap_or(0);
                let bytes = entry_bytes(0, pixels(size.width), pixels(size.height));
                CachedImage { state: ImageState::Thumb { thumb: image, width, height }, bytes }
            }
            None => CachedImage { state: ImageState::Failed, bytes: 0 },
        };
        self.put(key.clone(), entry);
        self.evict();
        self.waiters.remove(key).map(|set| set.into_iter().collect()).unwrap_or_default()
    }

    /// The thumbnails that left the cache since the last call. Their textures are the caller's to release.
    pub fn take_retired(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.retired)
    }

    /// An empty cache that still holds what was retired from this one.
    pub(crate) fn carried(&mut self) -> Self {
        Self { retired: self.take_retired(), ..Self::default() }
    }

    /// Keeps the image of an entry that leaves, so that its texture can be released.
    pub(super) fn retire(&mut self, entry: CachedImage) {
        if let ImageState::Thumb { thumb, .. } = entry.state {
            self.retired.push(thumb);
        }
    }
}

impl RowsState {
    pub fn image_state_attachment(&self, item_id: &str, index: u32) -> ImageState {
        let Some(session_id) = self.session() else { return ImageState::Idle };
        self.images.state(&key(session_id, item_id, index))
    }

    pub fn request_attachment(&mut self, item_id: &str, index: u32) -> Vec<Read> {
        let Some(session_id) = self.session().map(str::to_owned) else { return Vec::new() };
        match self.images.request_attachment(&session_id, item_id, index, self.locked()) {
            Some(_) => vec![Read::Attachment { item_id: item_id.to_owned(), index }],
            None => Vec::new(),
        }
    }

    /// The reader opened an image: it is read at a screen's size. `opening` names this opening to `close_attachment`.
    pub fn open_attachment(&mut self, opening: u64, item_id: &str, index: u32) -> Vec<Read> {
        if self.session().is_none() || self.locked() {
            return Vec::new();
        }
        self.images.viewed = Some(Viewed { opening, item_id: item_id.to_owned(), index, state: ViewState::Loading });
        vec![Read::Attachment { item_id: item_id.to_owned(), index }]
    }

    pub fn close_attachment(&mut self, opening: u64) {
        if self.images.viewed.as_ref().is_some_and(|v| v.opening == opening) {
            self.images.viewed = None;
        }
    }

    /// The opened image, when it is this one; `None` when it is not open (any more).
    pub fn viewed_attachment(&self, item_id: &str, index: u32) -> Option<ViewState> {
        let viewed = self.images.viewed.as_ref().filter(|v| v.item_id == item_id && v.index == index)?;
        Some(viewed.state.clone())
    }

    /// The thumbnails that left the cache, for their textures to be released.
    pub(crate) fn take_retired_pictures(&mut self) -> Vec<Arc<RenderImage>> {
        self.images.take_retired()
    }

    pub(crate) fn wanted_attachment(&self, session_id: &str, item_id: &str, index: u32) -> Wanted {
        if self.session() != Some(session_id) || self.locked() {
            return Wanted::default();
        }
        let thumb = self
            .images
            .inflight
            .contains(&key(session_id, item_id, index))
            .then(|| self.item(item_id).map_or(ImageShape::Single, |item| image_shape(&item.spec.attachments)));
        let view = matches!(self.viewed_attachment(item_id, index), Some(ViewState::Loading));
        Wanted { thumb, view }
    }

    pub fn on_attachment(&mut self, session_id: &str, item_id: &str, index: u32, result: Result<Decoded, RpcFailure>) -> Step {
        let mut step = Step::default();
        if self.session() != Some(session_id) {
            return step;
        }
        let decoded = match result {
            Ok(decoded) => decoded,
            Err(error) if error.code == CODE_VAULT_LOCKED => {
                self.images.clear_all();
                self.set_locked(true);
                step.change = Change { touched: vec![item_id.to_owned()], ..Change::default() };
                return step;
            }
            Err(_) => Decoded { thumb: Some(None), view: Some(None) },
        };
        if let Some(thumb) = decoded.thumb {
            let touched = self.images.on_thumbnail(&key(session_id, item_id, index), thumb);
            step.change = Change { touched, ..Change::default() };
        }
        let waiting = |v: &&mut Viewed| v.item_id == item_id && v.index == index && matches!(v.state, ViewState::Loading);
        if let (Some(view), Some(viewed)) = (decoded.view, self.images.viewed.as_mut().filter(waiting)) {
            viewed.state = view.map_or(ViewState::Failed, |view| ViewState::Loaded(view.image));
        }
        step
    }
}

#[cfg(test)]
#[path = "attachment_images_tests.rs"]
mod tests;
