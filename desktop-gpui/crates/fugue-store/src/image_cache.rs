//! Bounded LRU cache for transcript images (FUG-554).
//!
//! Budget: `MAX_IMAGE_CACHE_BYTES` (64 MiB) and `MAX_IMAGE_ENTRIES` (64). This cache budget counts
//! toward the ES-E01 process-memory target (1 GB PSS).
//!
//! Security invariants:
//! - Local images (`kind == "local"`, `!local_path.is_empty()`) auto-load when rendered.
//! - Remote images (`kind == "remote" && allowed`) are STRICTLY click-to-load: `request_remote`
//!   is called only from an explicit user click, never during rendering or window ingestion.
//! - Only raster formats (PNG, JPEG, GIF, WebP) are accepted; SVG and everything else are refused.
//! - All errors map to `ImageState::Failed`; raw host error codes are never stored or displayed.
//! - Vault lock clears all cached images; session switch clears remote images and attachments.
//!
//! The images sent with messages have room and rules of their own, in `attachment_images.rs`: at most
//! `MAX_THUMB_CACHE_BYTES` (48 MiB) more.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use fugue_hostlink::{ImagePayload, RpcFailure};
use gpui::{Image, ImageFormat, RenderImage};

use crate::rows_model::{Change, Read, RowsState, Step};

#[path = "attachment_images.rs"]
mod attachment;

pub(crate) use attachment::Wanted;
pub use attachment::{image_shape, is_picture, Decoded, ImageShape, ViewState};

/// Maximum total encoded + decoded RGBA bytes kept in one transcript's image cache (counts toward ES-E01 1 GB PSS).
pub const MAX_IMAGE_CACHE_BYTES: usize = 64 * 1024 * 1024;
/// Maximum number of image entries kept in one transcript's image cache.
pub const MAX_IMAGE_ENTRIES: usize = 64;

/// Approximate encoded + decoded RGBA footprint of a raster image.
pub(crate) fn entry_bytes(encoded_len: usize, width: u32, height: u32) -> usize {
    let rgba = (width as usize).saturating_mul(height as usize).saturating_mul(4);
    encoded_len.saturating_add(rgba)
}

const CODE_VAULT_LOCKED: &str = "vendor.vault_locked";

/// Cache key: local images are scoped to workspace/root/path, remote images to session/src.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ImageKey {
    Local { workspace_id: String, root_name: String, path: String },
    Remote { session_id: String, src: String },
}

/// Display state of one image. Never carries raw error codes or messages.
#[derive(Clone, Debug)]
pub enum ImageState {
    Idle,
    Loading,
    Loaded {
        image: Arc<Image>,
        width: u32,
        height: u32,
    },
    /// A scaled-down attachment; `width` and `height` are the whole image's, upright.
    Thumb {
        thumb: Arc<RenderImage>,
        width: u32,
        height: u32,
    },
    /// An attachment with no room for its picture until the view moves.
    Held,
    Failed,
}

#[derive(Clone, Debug)]
struct CachedImage {
    state: ImageState,
    bytes: usize,
}

/// Validates a host-reported media type and maps allowed raster types to `gpui::ImageFormat`.
/// Explicitly rejects SVG and every non-raster type.
pub fn raster_format(media_type: &str) -> Option<ImageFormat> {
    let base = media_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match base.as_str() {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" | "image/jpg" => Some(ImageFormat::Jpeg),
        "image/gif" => Some(ImageFormat::Gif),
        "image/webp" => Some(ImageFormat::Webp),
        _ => None,
    }
}

/// Bounded LRU image cache and workspace/root scope for one transcript.
#[derive(Default)]
pub struct ImageCache {
    workspace_id: String,
    root_name: String,
    entries: HashMap<ImageKey, CachedImage>,
    order: VecDeque<ImageKey>,
    inflight: HashSet<ImageKey>,
    waiters: HashMap<ImageKey, HashSet<String>>,
    total_bytes: usize,
    pictures: attachment::Pictures,
    /// Thumbnails that left, whose textures are not released yet.
    retired: Vec<Arc<RenderImage>>,
}

impl ImageCache {
    pub fn set_scope(&mut self, workspace_id: String, root_name: String) {
        self.workspace_id = workspace_id;
        self.root_name = root_name;
    }

    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }

    pub fn root_name(&self) -> &str {
        &self.root_name
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    /// The thumbnails that left since the last call. Their textures are the caller's to release.
    fn take_retired(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.retired)
    }

    /// An empty cache that still holds what was retired from this one.
    pub(crate) fn carried(&mut self) -> Self {
        Self { retired: self.take_retired(), pictures: self.pictures.carried(), ..Self::default() }
    }

    pub fn state(&self, key: &ImageKey) -> ImageState {
        self.entries.get(key).map(|e| e.state.clone()).unwrap_or(ImageState::Idle)
    }

    /// Clears every cached image (used on vault lock).
    pub fn clear_all(&mut self) {
        self.entries.clear();
        self.pictures.clear(&mut self.retired);
        self.order.clear();
        self.inflight.clear();
        self.waiters.clear();
        self.total_bytes = 0;
    }

    /// Clears what belongs to a session, remote images and attachments (used on session switch).
    pub fn clear_remote(&mut self) {
        let of_session = |k: &ImageKey| !matches!(k, ImageKey::Local { .. });
        let remote: Vec<ImageKey> = self.entries.keys().filter(|k| of_session(k)).cloned().collect();
        for key in remote {
            if let Some(removed) = self.entries.remove(&key) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
            }
            self.order.retain(|k| k != &key);
        }
        self.pictures.clear(&mut self.retired);
        self.inflight.retain(|k| !of_session(k));
        self.waiters.retain(|k, _| !of_session(k));
    }

    /// Requests a local image (auto-load dedup). Returns `Some(key)` when the caller should send `ReadLocalImage`.
    pub fn request_local(&mut self, item_id: &str, path: &str, locked: bool) -> Option<ImageKey> {
        if locked || self.workspace_id.is_empty() || path.is_empty() {
            return None;
        }
        let key = ImageKey::Local { workspace_id: self.workspace_id.clone(), root_name: self.root_name.clone(), path: path.to_owned() };
        if self.inflight.contains(&key) {
            self.add_waiter(&key, item_id);
            return None;
        }
        if self.entries.contains_key(&key) {
            self.touch(&key);
            return None;
        }
        self.start(key.clone(), item_id);
        Some(key)
    }

    /// Requests a remote image. MUST be called only from an explicit user click (FUG-549).
    /// Allows retrying a `Failed` image on a new click.
    pub fn request_remote(&mut self, session_id: &str, item_id: &str, src: &str, locked: bool) -> Option<ImageKey> {
        if locked || session_id.is_empty() || src.is_empty() {
            return None;
        }
        let key = ImageKey::Remote { session_id: session_id.to_owned(), src: src.to_owned() };
        if self.inflight.contains(&key) {
            self.add_waiter(&key, item_id);
            return None;
        }
        if let Some(existing) = self.entries.get(&key) {
            if matches!(existing.state, ImageState::Loaded { .. } | ImageState::Loading) {
                self.touch(&key);
                return None;
            }
        }
        self.start(key.clone(), item_id);
        Some(key)
    }

    /// Applies an image RPC response. Returns `(touched_item_ids, vault_locked)`.
    pub fn on_result(&mut self, key: &ImageKey, result: Result<ImagePayload, RpcFailure>) -> (Vec<String>, bool) {
        self.inflight.remove(key);
        let touched: Vec<String> = self.waiters.remove(key).map(|set| set.into_iter().collect()).unwrap_or_default();
        match result {
            Ok(payload) => {
                let Some(format) = raster_format(&payload.media_type).filter(|_| !payload.data.is_empty()) else {
                    self.put(key.clone(), CachedImage { state: ImageState::Failed, bytes: 0 });
                    return (touched, false);
                };
                let width = u32::try_from(payload.width).unwrap_or(0);
                let height = u32::try_from(payload.height).unwrap_or(0);
                let bytes = entry_bytes(payload.data.len(), width, height);
                let image = Arc::new(Image::from_bytes(format, payload.data));
                self.put(key.clone(), CachedImage { state: ImageState::Loaded { image, width, height }, bytes });
                self.evict();
                (touched, false)
            }
            Err(err) if err.code == CODE_VAULT_LOCKED => {
                self.clear_all();
                (touched, true)
            }
            Err(_) => {
                self.put(key.clone(), CachedImage { state: ImageState::Failed, bytes: 0 });
                (touched, false)
            }
        }
    }

    fn start(&mut self, key: ImageKey, item_id: &str) {
        self.inflight.insert(key.clone());
        self.add_waiter(&key, item_id);
        self.put(key, CachedImage { state: ImageState::Loading, bytes: 0 });
    }

    fn add_waiter(&mut self, key: &ImageKey, item_id: &str) {
        if !item_id.is_empty() {
            self.waiters.entry(key.clone()).or_default().insert(item_id.to_owned());
        }
    }

    fn put(&mut self, key: ImageKey, entry: CachedImage) {
        self.total_bytes = self.total_bytes.saturating_add(entry.bytes);
        if let Some(old) = self.entries.insert(key.clone(), entry) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        self.touch(&key);
    }

    fn touch(&mut self, key: &ImageKey) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
    }

    fn evict(&mut self) {
        while self.entries.len() > MAX_IMAGE_ENTRIES || (self.entries.len() > 1 && self.total_bytes > MAX_IMAGE_CACHE_BYTES) {
            let Some(oldest) = self.order.pop_front() else { break };
            if self.inflight.contains(&oldest) {
                continue;
            }
            if let Some(removed) = self.entries.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
            }
        }
    }
}

impl RowsState {
    pub fn set_image_scope(&mut self, workspace_id: String, root_name: String) {
        self.images.set_scope(workspace_id, root_name);
    }

    pub fn image_state_local(&self, path: &str) -> ImageState {
        let key = ImageKey::Local {
            workspace_id: self.images.workspace_id().to_owned(),
            root_name: self.images.root_name().to_owned(),
            path: path.to_owned(),
        };
        self.images.state(&key)
    }

    pub fn image_state_remote(&self, src: &str) -> ImageState {
        let Some(session_id) = self.session() else { return ImageState::Idle };
        let key = ImageKey::Remote { session_id: session_id.to_owned(), src: src.to_owned() };
        self.images.state(&key)
    }

    pub fn request_local_image(&mut self, item_id: &str, path: &str) -> Vec<Read> {
        if self.session().is_none() || self.locked() {
            return Vec::new();
        }
        match self.images.request_local(item_id, path, self.locked()) {
            Some(ImageKey::Local { workspace_id, root_name, path }) => vec![Read::LocalImage { workspace_id, root_name, path }],
            _ => Vec::new(),
        }
    }

    pub fn request_remote_image(&mut self, item_id: &str, src: &str) -> Vec<Read> {
        let Some(session_id) = self.session().map(str::to_owned) else { return Vec::new() };
        if self.locked() {
            return Vec::new();
        }
        match self.images.request_remote(&session_id, item_id, src, self.locked()) {
            Some(ImageKey::Remote { src, .. }) => vec![Read::RemoteImage { src }],
            _ => Vec::new(),
        }
    }

    pub fn on_local_image(
        &mut self,
        session: &str,
        workspace_id: &str,
        root_name: &str,
        path: &str,
        result: Result<ImagePayload, RpcFailure>,
    ) -> Step {
        let mut step = Step::default();
        if self.session() != Some(session) {
            return step;
        }
        let key = ImageKey::Local { workspace_id: workspace_id.to_owned(), root_name: root_name.to_owned(), path: path.to_owned() };
        let (touched, vault_locked) = self.images.on_result(&key, result);
        if vault_locked {
            self.set_locked(true);
        }
        if !touched.is_empty() {
            step.change = Change { touched, ..Change::default() };
        }
        step
    }

    pub fn on_remote_image(&mut self, session: &str, src: &str, result: Result<ImagePayload, RpcFailure>) -> Step {
        let mut step = Step::default();
        if self.session() != Some(session) {
            return step;
        }
        let key = ImageKey::Remote { session_id: session.to_owned(), src: src.to_owned() };
        let (touched, vault_locked) = self.images.on_result(&key, result);
        if vault_locked {
            self.set_locked(true);
        }
        if !touched.is_empty() {
            step.change = Change { touched, ..Change::default() };
        }
        step
    }

    pub(super) fn clear_images(&mut self) {
        self.images.clear_all();
    }

    pub(super) fn clear_remote_images(&mut self) {
        self.images.clear_remote();
    }
}

#[cfg(test)]
#[path = "image_cache_tests.rs"]
mod tests;
