//! Reads of files of a root.

use std::io::Read;

use sha2::{Digest, Sha256};

use super::format::{decode_editable, language_hint, FileFormat, FileStamp};
use super::target::not_found;
use crate::fsys;
use crate::service::{Workspace, Workspaces};
use crate::{config, Access, Error, Kind, Result};

/// The most a read returns and a save writes.
pub const FILE_READ_MAX_BYTES: usize = 1 << 20;
/// The largest file that is hashed.
pub const FILE_HASH_MAX_BYTES: u64 = 64 << 20;
const SNIFF: usize = 8 << 10;

/// Why the editor may not save a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOnly {
    Root,
    Protected,
    TooLarge,
}

impl ReadOnly {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Root => "root_read_only",
            Self::Protected => "protected_path",
            Self::TooLarge => "too_large",
        }
    }

    pub(super) fn of(access: Access, protected: bool) -> Option<Self> {
        match (access, protected) {
            (Access::ReadOnly, _) => Some(Self::Root),
            (_, true) => Some(Self::Protected),
            _ => None,
        }
    }
}

/// A file as the viewer shows it. It has no `Debug`: it is file content.
pub struct FileRead {
    pub content: String,
    pub total_lines: usize,
    pub language: &'static str,
    pub truncated: bool,
    pub stamp: FileStamp,
    pub format: FileFormat,
    pub read_only: Option<ReadOnly>,
}

pub(super) fn total_lines(content: &str) -> usize {
    match content {
        "" => 0,
        _ => content.matches('\n').count() + 1,
    }
}

/// Keeps the lines `start..=end`, 1-based; 0 is no bound. Says whether anything was cut.
pub(super) fn apply_line_range(content: &mut String, total: usize, start: i64, end: i64) -> bool {
    if (start <= 0 && end <= 0) || (end > 0 && start > 0 && end < start) {
        return false;
    }
    let first = usize::try_from(start.max(1)).unwrap_or(usize::MAX);
    let last = match usize::try_from(end) {
        Ok(end) if end > 0 => end.min(total),
        _ => total,
    };
    if first > total || (first == 1 && last == total) {
        return false;
    }
    let kept: Vec<&str> = content.split('\n').skip(first - 1).take(last + 1 - first).collect();
    *content = kept.join("\n");
    true
}

/// Text: no NUL in the head, and valid UTF-8.
pub(super) fn text(raw: Vec<u8>) -> Option<String> {
    if raw.iter().take(SNIFF).any(|b| *b == 0) {
        return None;
    }
    String::from_utf8(raw).ok()
}

impl Workspaces {
    /// Reads a UTF-8 file of a root. A file over 1 MiB answers its first 1 MiB, read-only.
    pub fn read_file(&self, workspace: &Workspace, root: &str, path: &str, start_line: i64, end_line: i64) -> Result<FileRead> {
        let target = self.target(workspace, root, path)?;
        let (mut file, stat) = target.place.open_regular().map_err(|_| not_found())?;
        let mut raw = fsys::read_up_to(&mut file, FILE_READ_MAX_BYTES + 1).map_err(|_| not_found())?;
        let too_large = raw.len() > FILE_READ_MAX_BYTES;
        if too_large {
            raw.truncate(FILE_READ_MAX_BYTES);
            // Drop a character the limit cut in half.
            if let Err(err) = std::str::from_utf8(&raw) {
                if err.error_len().is_none() {
                    raw.truncate(err.valid_up_to());
                }
            }
        }
        let mut stamp = FileStamp::of(&stat);
        if !too_large {
            stamp.version = config::hash(&raw);
        }
        let raw = text(raw).ok_or_else(|| Error::new(Kind::NotText, "the file is not UTF-8 text"))?;
        let (mut content, mut format) = decode_editable(&raw);
        let mut read_only = ReadOnly::of(target.access, target.protected);
        if too_large {
            format.final_newline = false;
            read_only = read_only.or(Some(ReadOnly::TooLarge));
        }
        let total = total_lines(&content);
        let cut = apply_line_range(&mut content, total, start_line, end_line);
        Ok(FileRead { content, total_lines: total, language: language_hint(path), truncated: too_large || cut, stamp, format, read_only })
    }

    /// The SHA-256 of the raw bytes of a file of a root, up to 64 MiB.
    pub fn hash_file(&self, workspace: &Workspace, root: &str, path: &str) -> Result<String> {
        let target = self.target(workspace, root, path)?;
        let (file, stat) = target.place.open_regular().map_err(|_| not_found())?;
        let too_large = || Error::new(Kind::FileTooLarge, "the file exceeds the 64 MiB hash limit");
        if FileStamp::of(&stat).size > FILE_HASH_MAX_BYTES {
            return Err(too_large());
        }
        let mut file = file.take(FILE_HASH_MAX_BYTES + 1);
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 64 << 10];
        let mut total = 0;
        loop {
            match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    total += n as u64;
                    hash.update(&buffer[..n]);
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return Err(not_found()),
            }
        }
        if total > FILE_HASH_MAX_BYTES {
            return Err(too_large());
        }
        Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
    }
}
