//! Attachments over the Host API (FUG-580): the question the client asks before it reads a file
//! (`ComposerService.CheckAttachments`, names and sizes only) and the three writes that carry the bytes.
//!
//! The host decides what a vendor takes and words every refusal; nothing here judges a file. A name and the bytes of
//! a file are the user's own data: none of the types here has a `Debug` that shows them, and the generated
//! messages that hold them have none at all (`build.rs`).

use bytes::Bytes;

use super::client::HostClient;
use super::composer::{prompt_fits, vendor_pb};
use super::error::LinkError;
use super::methods::{CHECK_ATTACHMENTS_RPC, QUEUE_PROMPT_RPC, SEND_RPC, STEER_RPC};
use super::pb::vendors as pb;
use super::session_tree::VendorKind;

/// The longest name or media type the client sends to be checked, in bytes.
pub const MAX_FILE_FIELD_BYTES: usize = 512;

/// The most files one check names: those attached and those being added. The host takes ten and words the refusal of
/// the rest; this only bounds the request.
pub const MAX_CHECK_FILES: usize = 32;
/// The names and paths of one message's references together: the host refuses more.
pub const MAX_REFERENCE_TOTAL_BYTES: usize = 64 * 1024;

/// The largest file the client ever reads, whatever the host answers: the host's per-file limit.
pub const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;

/// One file as it is asked about: what is known before a byte is read.
#[derive(Clone, PartialEq, Eq)]
pub struct FileCandidate {
    pub name: String,
    pub media_type: String,
    pub size: u64,
}

impl std::fmt::Debug for FileCandidate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileCandidate").field("size", &self.size).finish_non_exhaustive()
    }
}

/// How an adapter carries a file, as the host says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileKind {
    Image,
    Pdf,
    Text,
    #[default]
    Other,
}

/// The host's reading of one candidate: the name and media type to send, and the refusal, empty when accepted.
#[derive(Clone, PartialEq, Eq)]
pub struct FileVerdict {
    pub name: String,
    pub media_type: String,
    pub kind: FileKind,
    pub error: String,
}

impl std::fmt::Debug for FileVerdict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileVerdict").field("kind", &self.kind).field("refused", &!self.error.is_empty()).finish_non_exhaustive()
    }
}

/// A file or folder of this machine that goes by its path alone (FUG-704).
#[derive(Clone, PartialEq, Eq)]
pub struct PathRef {
    pub path: String,
    /// The path quoted as it is written into the text for a host that takes no file references.
    pub line: String,
    pub folder: bool,
    /// As seen when it was added; 0 for a folder.
    pub size: u64,
}

impl std::fmt::Debug for PathRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PathRef").field("folder", &self.folder).finish_non_exhaustive()
    }
}

/// One file of a write: the host's name and media type, and the bytes, shared rather than copied; or a `reference`,
/// which has a name and a path and no bytes.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Upload {
    pub name: String,
    pub media_type: String,
    pub data: Bytes,
    pub reference: Option<PathRef>,
}

impl std::fmt::Debug for Upload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Upload").field("bytes", &self.data.len()).finish_non_exhaustive()
    }
}

/// The files with bytes, and the references, each in the order given.
fn wire(files: Vec<Upload>) -> (Vec<pb::Attachment>, Vec<pb::FileReference>) {
    let (mut attachments, mut references) = (Vec::new(), Vec::new());
    for f in files {
        match f.reference {
            None => attachments.push(pb::Attachment { name: f.name, media_type: f.media_type, data: f.data }),
            Some(r) => {
                let kind = if r.folder { pb::FileReferenceKind::Folder } else { pb::FileReferenceKind::File };
                let size = i64::try_from(r.size).unwrap_or(i64::MAX);
                references.push(pb::FileReference { name: f.name, path: r.path, kind: kind as i32, size });
            }
        }
    }
    (attachments, references)
}

fn verdict(v: pb::AttachmentVerdict) -> FileVerdict {
    let kind = match v.kind() {
        pb::AttachmentKind::Image => FileKind::Image,
        pb::AttachmentKind::Pdf => FileKind::Pdf,
        pb::AttachmentKind::Text => FileKind::Text,
        pb::AttachmentKind::Unspecified | pb::AttachmentKind::Unsupported => FileKind::Other,
    };
    FileVerdict { name: v.name, media_type: v.media_type, kind, error: v.error }
}

/// Text within the cap, and something to say: words, or a file.
pub(crate) fn input(text: &str, files: &[Upload]) -> Result<(), LinkError> {
    if prompt_fits(text, !files.is_empty()) {
        Ok(())
    } else {
        Err(LinkError::RequestTooLarge("a prompt".into()))
    }
}

impl HostClient {
    /// Judges the files, those already attached first, before any byte is read. One verdict per file, in order.
    pub async fn check_attachments(&self, vendor: VendorKind, files: Vec<FileCandidate>) -> Result<Vec<FileVerdict>, LinkError> {
        let asked = files.len();
        if asked > MAX_CHECK_FILES || files.iter().any(|f| f.name.len().max(f.media_type.len()) > MAX_FILE_FIELD_BYTES) {
            return Err(LinkError::RequestTooLarge("an attachment list".into()));
        }
        let request = pb::CheckAttachmentsRequest {
            vendor: vendor_pb(vendor) as i32,
            files: files
                .into_iter()
                .map(|f| pb::AttachmentCandidate {
                    name: f.name,
                    media_type: f.media_type,
                    size: i64::try_from(f.size).unwrap_or(i64::MAX),
                })
                .collect(),
        };
        let response = self.unary(&CHECK_ATTACHMENTS_RPC, &request).await?;
        if response.verdicts.len() != asked {
            return Err(LinkError::Protocol("a check did not answer every file"));
        }
        Ok(response.verdicts.into_iter().map(verdict).collect())
    }

    pub async fn send(&self, command_id: &str, session_id: &str, text: String, files: Vec<Upload>) -> Result<(), LinkError> {
        input(&text, &files)?;
        let (attachments, files) = wire(files);
        let request = pb::SendRequest {
            command_id: command_id.to_owned(),
            session_id: session_id.to_owned(),
            text,
            attachments,
            compaction: false,
            files,
        };
        self.unary(&SEND_RPC, &request).await.map(drop)
    }

    /// The context panel's Compact: the send of the vendor's own command, which the host takes only while it offers it.
    pub async fn compact(&self, command_id: &str, session_id: &str) -> Result<(), LinkError> {
        self.unary(&SEND_RPC, &compaction_request(command_id, session_id)).await.map(drop)
    }

    pub async fn steer(&self, command_id: &str, session_id: &str, text: String, files: Vec<Upload>) -> Result<(), LinkError> {
        input(&text, &files)?;
        let (attachments, files) = wire(files);
        let request = pb::SteerRequest { command_id: command_id.to_owned(), session_id: session_id.to_owned(), text, attachments, files };
        self.unary(&STEER_RPC, &request).await.map(drop)
    }

    /// Holds a prompt on the host while the turn runs (the host said Enter queues).
    pub async fn queue_prompt(&self, command_id: &str, session_id: &str, text: String, files: Vec<Upload>) -> Result<(), LinkError> {
        input(&text, &files)?;
        let (attachments, files) = wire(files);
        let request =
            pb::QueuePromptRequest { command_id: command_id.to_owned(), session_id: session_id.to_owned(), text, attachments, files };
        self.unary(&QUEUE_PROMPT_RPC, &request).await.map(drop)
    }
}

fn compaction_request(command_id: &str, session_id: &str) -> pb::SendRequest {
    pb::SendRequest {
        command_id: command_id.to_owned(),
        session_id: session_id.to_owned(),
        text: "/compact".to_owned(),
        attachments: Vec::new(),
        compaction: true,
        files: Vec::new(),
    }
}

#[cfg(test)]
#[path = "composer_files_tests.rs"]
mod tests;
