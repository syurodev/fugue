//! Image reads through the host (FUG-554, FUG-683): `WorkspaceService.ReadLocalImage`,
//! `TranscriptService.ReadRemoteImage` and `TranscriptService.ReadMessageAttachment`. The client never fetches images
//! directly; it sends only the workspace/root/path (local), session/src (remote) or session/item/index (attachment)
//! and accepts only bounded raster payloads returned by the host.

use super::error::LinkError;
use super::pb::transcript::{ReadMessageAttachmentRequest, ReadMessageAttachmentResponse, ReadRemoteImageRequest, ReadRemoteImageResponse};
use super::pb::workspace::{ReadLocalImageRequest, ReadLocalImageResponse};
use super::rows::MAX_ID_BYTES;
use super::HostClient;

/// Maximum length of a local image path in a request.
pub const MAX_IMAGE_PATH_BYTES: usize = 4096;
/// Maximum length of a remote image URL in a request.
pub const MAX_IMAGE_SRC_BYTES: usize = 4096;
/// Maximum image payload size the host guarantees (10 MiB, per `transcript.proto` / `workspace.proto`).
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// Maximum size of an image sent with a message (20 MiB, the limit of one attachment).
pub const MAX_ATTACHMENT_IMAGE_BYTES: usize = 20 * 1024 * 1024;
/// The most files one message can have.
pub const MAX_MESSAGE_ATTACHMENTS: usize = 10;
/// Maximum side length in pixels per `transcript.proto`.
pub const MAX_IMAGE_SIDE: i32 = 16_384;

/// A validated raster image payload returned by `ReadLocalImage` or `ReadRemoteImage`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImagePayload {
    pub data: Vec<u8>,
    pub media_type: String,
    pub width: i32,
    pub height: i32,
}

impl ImagePayload {
    fn validate(self) -> Result<Self, LinkError> {
        self.validate_within(MAX_IMAGE_BYTES)
    }

    fn validate_within(self, max_bytes: usize) -> Result<Self, LinkError> {
        if self.data.len() > max_bytes {
            return Err(LinkError::Protocol("an image payload is larger than the host limit"));
        }
        if self.width < 0 || self.height < 0 || self.width > MAX_IMAGE_SIDE || self.height > MAX_IMAGE_SIDE {
            return Err(LinkError::Protocol("an image dimension is outside the host limit"));
        }
        Ok(self)
    }
}

impl TryFrom<ReadLocalImageResponse> for ImagePayload {
    type Error = LinkError;

    fn try_from(r: ReadLocalImageResponse) -> Result<Self, LinkError> {
        Self { data: r.data, media_type: r.media_type, width: r.width, height: r.height }.validate()
    }
}

impl TryFrom<ReadRemoteImageResponse> for ImagePayload {
    type Error = LinkError;

    fn try_from(r: ReadRemoteImageResponse) -> Result<Self, LinkError> {
        Self { data: r.data, media_type: r.media_type, width: r.width, height: r.height }.validate()
    }
}

impl TryFrom<ReadMessageAttachmentResponse> for ImagePayload {
    type Error = LinkError;

    fn try_from(r: ReadMessageAttachmentResponse) -> Result<Self, LinkError> {
        Self { data: r.data, media_type: r.media_type, width: r.width, height: r.height }.validate_within(MAX_ATTACHMENT_IMAGE_BYTES)
    }
}

impl HostClient {
    /// Reads one local workspace image through the host.
    pub async fn read_local_image(&self, workspace_id: &str, root_name: &str, path: &str) -> Result<ImagePayload, LinkError> {
        if workspace_id.len() > MAX_ID_BYTES || root_name.len() > MAX_ID_BYTES || path.len() > MAX_IMAGE_PATH_BYTES {
            return Err(LinkError::Protocol("a local image request field is too long"));
        }
        let request =
            ReadLocalImageRequest { workspace_id: workspace_id.to_owned(), root_name: root_name.to_owned(), path: path.to_owned() };
        ImagePayload::try_from(self.unary(&super::methods::READ_LOCAL_IMAGE_RPC, &request).await?)
    }

    /// Fetches one remote https image the session's transcript allows, through the host.
    pub async fn read_remote_image(&self, session_id: &str, src: &str) -> Result<ImagePayload, LinkError> {
        if session_id.len() > MAX_ID_BYTES || src.len() > MAX_IMAGE_SRC_BYTES {
            return Err(LinkError::Protocol("a remote image request field is too long"));
        }
        let request = ReadRemoteImageRequest { session_id: session_id.to_owned(), src: src.to_owned() };
        ImagePayload::try_from(self.unary(&super::methods::READ_REMOTE_IMAGE_RPC, &request).await?)
    }

    /// Reads one image sent with the user message `item_id`.
    pub async fn read_message_attachment(&self, session_id: &str, item_id: &str, index: u32) -> Result<ImagePayload, LinkError> {
        if session_id.len() > MAX_ID_BYTES || item_id.len() > MAX_ID_BYTES {
            return Err(LinkError::Protocol("an id is too long"));
        }
        let request = ReadMessageAttachmentRequest { session_id: session_id.to_owned(), item_id: item_id.to_owned(), index };
        ImagePayload::try_from(self.unary(&super::methods::READ_MESSAGE_ATTACHMENT_RPC, &request).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pb::transcript::TranscriptImageAnnotation;
    use crate::pb::vendors::ComposerSession;
    use crate::SessionInfo;
    use prost::Message;

    #[test]
    fn local_and_remote_image_payloads_decode_and_enforce_caps() {
        let local = ReadLocalImageResponse { data: vec![1, 2, 3], media_type: "image/png".into(), width: 10, height: 20 };
        let parsed = ImagePayload::try_from(local).unwrap();
        assert_eq!(
            (parsed.data.as_slice(), parsed.media_type.as_str(), parsed.width, parsed.height),
            (&[1, 2, 3][..], "image/png", 10, 20)
        );

        let remote = ReadRemoteImageResponse { data: vec![4, 5], media_type: "image/webp".into(), width: 64, height: 32 };
        let parsed_r = ImagePayload::try_from(remote).unwrap();
        assert_eq!(parsed_r.media_type, "image/webp");

        let too_big = ReadRemoteImageResponse { data: vec![0; MAX_IMAGE_BYTES + 1], media_type: "image/png".into(), width: 1, height: 1 };
        assert!(ImagePayload::try_from(too_big).is_err());

        let bad_side = ReadLocalImageResponse { data: vec![1], media_type: "image/png".into(), width: MAX_IMAGE_SIDE + 1, height: 1 };
        assert!(ImagePayload::try_from(bad_side).is_err());

        let neg_side = ReadLocalImageResponse { data: vec![1], media_type: "image/png".into(), width: -1, height: 1 };
        assert!(ImagePayload::try_from(neg_side).is_err());
    }

    #[test]
    fn an_attachment_may_be_larger_than_a_markdown_image_and_has_its_own_cap() {
        let answer =
            |bytes: usize| ReadMessageAttachmentResponse { data: vec![0; bytes], media_type: "image/png".into(), width: 1, height: 1 };
        assert!(ImagePayload::try_from(answer(MAX_IMAGE_BYTES + 1)).is_ok());
        assert!(ImagePayload::try_from(answer(MAX_ATTACHMENT_IMAGE_BYTES + 1)).is_err());
    }

    #[test]
    fn transcript_image_annotation_maps_all_eight_fields() {
        let original = TranscriptImageAnnotation {
            src: "https://example.com/a.png".into(),
            kind: "remote".into(),
            allowed: true,
            local_path: "assets/a.png".into(),
            fallback_label: "[image: chart]".into(),
            fallback_tooltip: "Blocked".into(),
            load_label: "Load image from example.com".into(),
            load_tooltip: "Loading contacts example.com".into(),
        };
        let decoded = TranscriptImageAnnotation::decode(original.encode_to_vec().as_slice()).unwrap();
        assert_eq!(decoded, original);
    }

    #[test]
    fn composer_session_carries_root_name() {
        let session = ComposerSession { workspace_id: "ws-1".into(), root_name: "main".into(), ..Default::default() };
        let info = SessionInfo::from(session);
        assert_eq!((info.workspace_id.as_str(), info.root_name.as_str()), ("ws-1", "main"));
    }
}
