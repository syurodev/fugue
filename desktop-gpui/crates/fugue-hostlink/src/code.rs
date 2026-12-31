//! The reads of the Code module (FUG-496): one file, the verdict on a link of a file, and the set of files to watch.
//! The client joins and judges no path: it sends what it has and shows what the host answers.
//!
//! Paths, contents and destinations are the user's: no type here prints them.

use super::code_marks::{LineMarks, MarksAsk};
use super::error::LinkError;
use super::methods::{READ_LOCAL_FILE_RPC, SET_OPEN_FILES_RPC};
use super::pb::workspace::{OpenFile, ReadLocalFileRequest, ReadLocalFileResponse, SetOpenFilesRequest};
use super::redacted::redacted_debug;
use super::rows::MAX_ID_BYTES;
use super::HostClient;

/// The longest path or destination sent.
pub const MAX_CODE_PATH_BYTES: usize = 4096;
/// The largest text a read may answer: the host's limit of 1 MiB.
pub const MAX_CODE_TEXT_BYTES: usize = 1024 * 1024;
/// The most files one window asks the host to watch.
pub const MAX_WATCHED_FILES: usize = 256;

/// A file as the host is asked for it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct FileAt {
    pub workspace_id: String,
    /// The workspace root the path is relative to; empty for the first root and for an absolute path.
    pub root: String,
    pub path: String,
}

impl FileAt {
    fn is_sendable(&self) -> bool {
        self.workspace_id.len() <= MAX_ID_BYTES && self.root.len() <= MAX_ID_BYTES && self.path.len() <= MAX_CODE_PATH_BYTES
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum FileBody {
    Text {
        /// Shared, so that drawing a file copies none of it.
        content: std::sync::Arc<str>,
        total_lines: u64,
        truncated: bool,
    },
    /// The file is what the stamp sent with the read names: what is shown stays.
    Unchanged,
    Binary,
    TooLarge,
    Directory,
    NoPermission,
}

#[derive(Clone, PartialEq, Eq)]
pub struct FileRead {
    pub body: FileBody,
    pub language: String,
    pub size: u64,
    /// The real path, links resolved: what a person is shown.
    pub resolved_path: String,
    /// The root that holds it and the path below it, empty outside every root: what is watched.
    pub root_name: String,
    /// The workspace has more than one root.
    pub several_roots: bool,
    pub root_relative_path: String,
    pub stamp: String,
    /// The system may open it with its application; else it is only shown in its folder.
    pub may_open: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub enum LinkVerdict {
    Web(String),
    File {
        path: String,
        line: Option<u32>,
        line_end: Option<u32>,
    },
    /// A place in the file the link stands in.
    Anchor,
    Refused(String),
}

const NO_VERDICT: &str = "This link cannot be opened.";

impl FileRead {
    fn from_answer(answer: ReadLocalFileResponse) -> Result<Self, LinkError> {
        if answer.content.len() > MAX_CODE_TEXT_BYTES {
            return Err(LinkError::Protocol("a file is larger than the host limit"));
        }
        let body = match answer.kind.as_str() {
            "text" => FileBody::Text {
                content: answer.content.into(),
                total_lines: u64::try_from(answer.total_lines).unwrap_or(0),
                truncated: answer.truncated,
            },
            "unchanged" => FileBody::Unchanged,
            "binary" => FileBody::Binary,
            "too_large" => FileBody::TooLarge,
            "directory" => FileBody::Directory,
            "no_permission" => FileBody::NoPermission,
            _ => return Err(LinkError::Protocol("a file answer of an unknown kind")),
        };
        Ok(Self {
            body,
            language: answer.language,
            size: u64::try_from(answer.size_bytes).unwrap_or(0),
            resolved_path: answer.resolved_path,
            root_name: answer.root_name,
            several_roots: answer.several_roots,
            root_relative_path: answer.root_relative_path,
            stamp: answer.stamp,
            may_open: answer.open_action == "open",
        })
    }
}

impl LinkVerdict {
    /// An answer with no verdict, as an older host gives, is a refusal. The scheme of a web address is checked again
    /// where it is opened.
    fn from_answer(answer: ReadLocalFileResponse) -> Self {
        let Some(link) = answer.link else { return Self::Refused(NO_VERDICT.to_owned()) };
        let line = |line: u64| u32::try_from(line).ok().filter(|line| *line > 0);
        match link.kind.as_str() {
            "web" if !link.url.is_empty() => Self::Web(link.url),
            "file" if !link.path.is_empty() && link.path.len() <= MAX_CODE_PATH_BYTES => {
                Self::File { path: link.path, line: line(link.line), line_end: line(link.line_end) }
            }
            "anchor" => Self::Anchor,
            "refused" if !link.refusal.is_empty() => Self::Refused(link.refusal),
            _ => Self::Refused(NO_VERDICT.to_owned()),
        }
    }
}

fn request(at: &FileAt) -> Result<ReadLocalFileRequest, LinkError> {
    if !at.is_sendable() {
        return Err(LinkError::Protocol("a file request field is too long"));
    }
    Ok(ReadLocalFileRequest {
        workspace_id: at.workspace_id.clone(),
        root_name: at.root.clone(),
        path: at.path.clone(),
        ..Default::default()
    })
}

impl HostClient {
    /// Reads the file at `at` with its changed-line marks; `stamp` is that of the read already shown,
    /// or empty. Marks come with text only, and not with "unchanged".
    pub async fn read_code_file(&self, at: &FileAt, stamp: &str, ask: &MarksAsk) -> Result<(FileRead, Option<LineMarks>), LinkError> {
        let request = ReadLocalFileRequest {
            known_stamp: stamp.to_owned(),
            marks: true,
            marks_session_id: ask.session_id.clone(),
            marks_full_old_line: i64::from(ask.full_old_line),
            ..request(at)?
        };
        let mut answer = self.unary(&READ_LOCAL_FILE_RPC, &request).await?;
        let marks = answer.marks.take().map(LineMarks::from_wire);
        Ok((FileRead::from_answer(answer)?, marks))
    }

    /// What a click on `destination`, written in the file at `at`, may do.
    pub async fn follow_code_link(&self, at: &FileAt, destination: &str) -> Result<LinkVerdict, LinkError> {
        if destination.is_empty() || destination.len() > MAX_CODE_PATH_BYTES {
            return Ok(LinkVerdict::Refused("This link is not a usable address.".to_owned()));
        }
        let request = ReadLocalFileRequest { link: destination.to_owned(), ..request(at)? };
        Ok(LinkVerdict::from_answer(self.unary(&READ_LOCAL_FILE_RPC, &request).await?))
    }

    /// Replaces the files this window wants to hear changes of. Files past the limit are not watched.
    pub async fn watch_files(&self, window_id: &str, files: &[FileAt]) -> Result<(), LinkError> {
        let files: Vec<OpenFile> = files
            .iter()
            .filter(|at| at.is_sendable())
            .take(MAX_WATCHED_FILES)
            .map(|at| OpenFile { workspace_id: at.workspace_id.clone(), root_name: at.root.clone(), path: at.path.clone() })
            .collect();
        let request = SetOpenFilesRequest { window_id: window_id.to_owned(), files };
        let asked = request.files.len();
        let answer = self.unary(&SET_OPEN_FILES_RPC, &request).await?;
        all_watched(asked, answer.watched)
    }
}

/// The host may take only part of a set, when a workspace is slow: that is not the set being in place.
fn all_watched(asked: usize, watched: i32) -> Result<(), LinkError> {
    match usize::try_from(watched) {
        Ok(watched) if watched >= asked => Ok(()),
        _ => Err(LinkError::Protocol("not every file is watched")),
    }
}

redacted_debug!(FileAt, "FileAt",);
redacted_debug!(FileRead, "FileRead", size, may_open);
redacted_debug!(FileBody, "FileBody",);
redacted_debug!(LinkVerdict, "LinkVerdict",);

#[cfg(test)]
#[path = "code_tests.rs"]
mod tests;
