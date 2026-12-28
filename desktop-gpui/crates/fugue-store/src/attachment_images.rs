//! The images sent with messages (FUG-683). A row holds a thumbnail, scaled down off the UI thread. Thumbnails have
//! room of their own, so no other picture of the transcript pushes them out. Only one of a row far from the view is
//! let go to make room; when there is none, the new one is held back until the view moves. So a picture that is drawn
//! is never dropped and read again in a circle. At most [`MAX_THUMB_READS`] are on their way at once, the rest wait
//! their turn. The one image the reader opens is read at once, at a screen's size, and held only while it is open.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use fugue_hostlink::pb::transcript::TranscriptMessageAttachment;
use fugue_hostlink::{ImagePayload, RpcFailure};
use gpui::RenderImage;
use tokio::sync::watch;

use super::{entry_bytes, ImageState, CODE_VAULT_LOCKED};
use crate::attach_read::{scaled, Scale, Scaled};
use crate::rows_model::{Change, Read, RowsState, Step};

/// The most memory the thumbnails of one transcript take.
const MAX_THUMB_CACHE_BYTES: usize = 48 * 1024 * 1024;
/// The most thumbnails one transcript holds.
const MAX_THUMB_ENTRIES: usize = 256;
/// The most thumbnails one transcript has read and not yet decoded.
const MAX_THUMB_READS: usize = 2;
/// The largest a thumbnail can be: one image alone, at twice its box.
const LARGEST_THUMB_BYTES: usize = 440 * 320 * 4;
/// Failures that say nothing about the picture: it is read again after a reconnect, or when it is next scrolled to.
const PASSING: [&str; 5] = ["unavailable", "deadline_exceeded", "canceled", "resource_exhausted", "aborted"];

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

struct Viewed {
    /// Which opening this is, so that closing an earlier one leaves this one.
    opening: u64,
    /// The number of the read it waits for: only that one's failure is its own.
    read: u64,
    item_id: String,
    index: u32,
    state: ViewState,
    /// It failed on the way: asked again when the link comes back.
    passing: bool,
    /// Closed when this opening is let go.
    alive: watch::Sender<()>,
}

/// An item and the index of one of its files.
type Id = (String, u32);

enum Thumb {
    /// Waiting its turn to be read.
    Queued,
    /// Read or being decoded: it holds one of the [`MAX_THUMB_READS`] places. The number is that of its read.
    Reading(u64),
    Ready {
        image: Arc<RenderImage>,
        width: u32,
        height: u32,
    },
    /// The bytes are no picture, or the host will not give them.
    Failed,
    /// A failure that may pass.
    Unreachable,
    /// Read, and there was no room beside the pictures around the view.
    Held,
}

/// The pictures of one session's messages.
#[derive(Default)]
pub(super) struct Pictures {
    thumbs: HashMap<Id, Thumb>,
    queue: VecDeque<Id>,
    /// Those that are ready, the oldest first.
    ready: VecDeque<Id>,
    bytes: usize,
    viewed: Option<Viewed>,
    /// A held one was forgotten and the view has not been told: a row showing it has to be drawn to ask again.
    freed: bool,
    /// Closed when these pictures are let go.
    alive: watch::Sender<()>,
    /// How many reads were numbered. It outlives the pictures, so that a late answer never meets its number again.
    reads: u64,
}

fn size_of(image: &RenderImage) -> usize {
    let size = image.size(0);
    let pixels = |side: gpui::DevicePixels| u32::try_from(side.0).unwrap_or(0);
    entry_bytes(0, pixels(size.width), pixels(size.height))
}

impl Pictures {
    /// Lets every picture go; their textures are the caller's to release.
    pub(super) fn clear(&mut self, retired: &mut Vec<Arc<RenderImage>>) {
        for (_, thumb) in std::mem::take(&mut self.thumbs) {
            if let Thumb::Ready { image, .. } = thumb {
                retired.push(image);
            }
        }
        *self = self.carried();
    }

    /// Nothing but the count of reads.
    pub(super) fn carried(&self) -> Self {
        Self { reads: self.reads, ..Self::default() }
    }

    fn number(&mut self) -> u64 {
        self.reads += 1;
        self.reads
    }

    /// The thumbnails to read now.
    fn pump(&mut self) -> Vec<Read> {
        let mut reading = self.thumbs.values().filter(|thumb| matches!(thumb, Thumb::Reading(_))).count();
        let mut reads = Vec::new();
        while reading < MAX_THUMB_READS {
            let Some(id) = self.queue.pop_front() else { break };
            let read = self.number();
            self.thumbs.insert(id.clone(), Thumb::Reading(read));
            reading += 1;
            reads.push(Read::Attachment { item_id: id.0, index: id.1, read });
        }
        reads
    }

    /// The number of the read a thumbnail waits for.
    fn reading(&self, id: &Id) -> Option<u64> {
        match self.thumbs.get(id) {
            Some(Thumb::Reading(read)) => Some(*read),
            _ => None,
        }
    }

    /// Takes a decoded thumbnail, making room only among the pictures of items that are not `near` the view.
    fn take(&mut self, id: Id, scaled: Option<Scaled>, near: &HashSet<String>, retired: &mut Vec<Arc<RenderImage>>) {
        let Some(Scaled { image, width, height }) = scaled else {
            self.thumbs.insert(id, Thumb::Failed);
            return;
        };
        let bytes = size_of(&image);
        while self.bytes + bytes > MAX_THUMB_CACHE_BYTES || self.ready.len() >= MAX_THUMB_ENTRIES {
            let Some(far) = self.ready.iter().position(|(item, _)| !near.contains(item)).and_then(|at| self.ready.remove(at)) else {
                self.thumbs.insert(id, Thumb::Held);
                return;
            };
            if let Some(Thumb::Ready { image, .. }) = self.thumbs.remove(&far) {
                self.bytes = self.bytes.saturating_sub(size_of(&image));
                retired.push(image);
            }
        }
        self.bytes += bytes;
        self.ready.push_back(id.clone());
        self.thumbs.insert(id, Thumb::Ready { image, width, height });
    }

    /// The view moved. What waits for rows that left it is forgotten, and asked again when such a row is drawn.
    fn moved(&mut self, near: &HashSet<String>) {
        let room = (self.bytes + LARGEST_THUMB_BYTES <= MAX_THUMB_CACHE_BYTES && self.ready.len() < MAX_THUMB_ENTRIES)
            || self.ready.iter().any(|(item, _)| !near.contains(item));
        let freed = &mut self.freed;
        self.thumbs.retain(|(item, _), thumb| match thumb {
            Thumb::Queued | Thumb::Unreachable => near.contains(item),
            Thumb::Held => {
                *freed |= room;
                !room
            }
            Thumb::Reading(_) | Thumb::Ready { .. } | Thumb::Failed => true,
        });
        let thumbs = &self.thumbs;
        self.queue.retain(|id| thumbs.contains_key(id));
    }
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

impl RowsState {
    pub fn image_state_attachment(&self, item_id: &str, index: u32) -> ImageState {
        match self.images.pictures.thumbs.get(&(item_id.to_owned(), index)) {
            None => ImageState::Idle,
            Some(Thumb::Queued | Thumb::Reading(_)) => ImageState::Loading,
            Some(Thumb::Ready { image, width, height }) => ImageState::Thumb { thumb: image.clone(), width: *width, height: *height },
            Some(Thumb::Failed | Thumb::Unreachable) => ImageState::Failed,
            Some(Thumb::Held) => ImageState::Held,
        }
    }

    /// A row with a picture it does not have is drawn: the picture takes its place in the line.
    pub fn request_attachment(&mut self, item_id: &str, index: u32) -> Vec<Read> {
        if self.session().is_none() || self.locked() || item_id.is_empty() {
            return Vec::new();
        }
        let pictures = &mut self.images.pictures;
        let id = (item_id.to_owned(), index);
        if !pictures.thumbs.contains_key(&id) {
            pictures.thumbs.insert(id.clone(), Thumb::Queued);
            pictures.queue.push_back(id);
        }
        pictures.pump()
    }

    /// The reader opened an image: it is read at a screen's size, ahead of the line. `opening` names this opening to
    /// `close_attachment`.
    pub fn open_attachment(&mut self, opening: u64, item_id: &str, index: u32) -> Vec<Read> {
        if self.session().is_none() || self.locked() {
            return Vec::new();
        }
        let item_id = item_id.to_owned();
        let (state, alive) = (ViewState::Loading, watch::Sender::default());
        let read = self.images.pictures.number();
        self.images.pictures.viewed = Some(Viewed { opening, read, item_id: item_id.clone(), index, state, passing: false, alive });
        vec![Read::Attachment { item_id, index, read }]
    }

    pub fn close_attachment(&mut self, opening: u64) {
        if self.images.pictures.viewed.as_ref().is_some_and(|v| v.opening == opening) {
            self.images.pictures.viewed = None;
        }
    }

    /// The opened image, when it is this one; `None` when it is not open (any more).
    pub fn viewed_attachment(&self, item_id: &str, index: u32) -> Option<ViewState> {
        let viewed = self.images.pictures.viewed.as_ref().filter(|v| v.item_id == item_id && v.index == index)?;
        Some(viewed.state.clone())
    }

    /// The thumbnails that left the cache, for their textures to be released.
    pub(crate) fn take_retired_pictures(&mut self) -> Vec<Arc<RenderImage>> {
        self.images.take_retired()
    }

    /// The pane is let go: its pictures go with it, the opened one too.
    pub(crate) fn close_pictures(&mut self) {
        let images = &mut self.images;
        images.pictures.clear(&mut images.retired);
    }

    pub(crate) fn pictures_moved(&mut self) {
        let near = self.items_around_view();
        self.images.pictures.moved(&near);
    }

    /// Whether a held picture was forgotten since the last call.
    pub(crate) fn pictures_freed(&mut self) -> bool {
        std::mem::take(&mut self.images.pictures.freed)
    }

    /// The link came back: what was asked over the old one is not waited for, and what failed on the way is asked
    /// again when its row is drawn.
    pub(crate) fn pictures_reconnected(&mut self) -> Vec<Read> {
        let pictures = &mut self.images.pictures;
        pictures.thumbs.retain(|_, thumb| matches!(thumb, Thumb::Ready { .. } | Thumb::Failed | Thumb::Held));
        pictures.queue.clear();
        let read = pictures.number();
        let Some(viewed) = pictures.viewed.as_mut().filter(|v| v.passing || matches!(v.state, ViewState::Loading)) else {
            return Vec::new();
        };
        (viewed.state, viewed.passing, viewed.read) = (ViewState::Loading, false, read);
        vec![Read::Attachment { item_id: viewed.item_id.clone(), index: viewed.index, read }]
    }

    /// Closed when what an answer is decoded for is let go: the pictures with their session, pane or vault, or, for an
    /// opened picture alone, its opening.
    pub(crate) fn picture_let_go(&self, wanted: Wanted) -> watch::Receiver<()> {
        let pictures = &self.images.pictures;
        let opening = pictures.viewed.as_ref().filter(|_| wanted.thumb.is_none());
        opening.map_or(&pictures.alive, |viewed| &viewed.alive).subscribe()
    }

    pub(crate) fn wanted_attachment(&self, session_id: &str, item_id: &str, index: u32) -> Wanted {
        if self.session() != Some(session_id) || self.locked() {
            return Wanted::default();
        }
        let thumb = self
            .images
            .pictures
            .reading(&(item_id.to_owned(), index))
            .is_some()
            .then(|| self.item(item_id).map_or(ImageShape::Single, |item| image_shape(&item.spec.attachments)));
        let view = matches!(self.viewed_attachment(item_id, index), Some(ViewState::Loading));
        Wanted { thumb, view }
    }

    /// `read` is the number of the read this answers. A picture answers whoever waits for it; a failure only its own
    /// read, so that one from before a reconnect does not fail what was asked again.
    pub fn on_attachment(&mut self, session_id: &str, item_id: &str, index: u32, read: u64, result: Result<Decoded, RpcFailure>) -> Step {
        let mut step = Step::default();
        if self.session() != Some(session_id) {
            return step;
        }
        let id = (item_id.to_owned(), index);
        let (mut passing, failed) = (false, result.is_err());
        let decoded = match result {
            Ok(decoded) => decoded,
            Err(error) if error.code == CODE_VAULT_LOCKED => {
                self.images.clear_all();
                self.set_locked(true);
                step.change = Change { touched: vec![item_id.to_owned()], ..Change::default() };
                return step;
            }
            Err(error) => {
                passing = PASSING.contains(&error.code.as_str());
                Decoded { thumb: Some(None), view: Some(None) }
            }
        };
        let waits = self.images.pictures.reading(&id).is_some_and(|own| !failed || own == read);
        if let Some(thumb) = decoded.thumb.filter(|_| waits) {
            if passing {
                self.images.pictures.thumbs.insert(id, Thumb::Unreachable);
            } else {
                let near = self.items_around_view();
                let images = &mut self.images;
                images.pictures.take(id, thumb, &near, &mut images.retired);
            }
            step.change = Change { touched: vec![item_id.to_owned()], ..Change::default() };
        }
        let waiting = |v: &&mut Viewed| {
            let own = !failed || v.read == read;
            own && v.item_id == item_id && v.index == index && matches!(v.state, ViewState::Loading)
        };
        if let (Some(view), Some(viewed)) = (decoded.view, self.images.pictures.viewed.as_mut().filter(waiting)) {
            viewed.state = view.map_or(ViewState::Failed, |view| ViewState::Loaded(view.image));
            viewed.passing = passing;
        }
        step.reads = self.images.pictures.pump();
        step
    }
}

#[cfg(test)]
#[path = "attachment_images_tests.rs"]
mod tests;
