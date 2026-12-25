//! Reads of a file a transcript names: it may be anywhere the user can read, except Fugue's own
//! directories.

use std::path::{Path, PathBuf};

use rustix::fs::FileType;

use super::format::language_hint;
use super::read::{apply_line_range, text, total_lines, FILE_READ_MAX_BYTES};
use super::target::{not_found, outside};
use crate::fsys::{self, Place};
use crate::paths::expand_home;
use crate::root::is_below;
use crate::service::{Workspace, Workspaces};
use crate::{Error, Kind, Result};

/// What a local file is. It has no `Debug`: it may be file content.
pub enum LocalContent {
    Text { content: String, total_lines: usize, truncated: bool },
    Binary,
    TooLarge,
    Directory,
}

pub struct LocalFile {
    pub content: LocalContent,
    pub size: u64,
    pub language: &'static str,
    /// Canonical, symlinks resolved.
    pub resolved_path: String,
    /// `resolved_path` relative to the root that holds it, empty outside every root.
    pub root_relative_path: String,
}

/// The walk from `/` to the canonical form of an absolute path without `..`.
pub(super) fn absolute(path: &str) -> Option<Place> {
    let canonical: PathBuf = std::fs::canonicalize(path).ok()?;
    let names = fsys::clean_relative(canonical.strip_prefix("/").ok()?.to_str()?)?;
    fsys::walk(Path::new("/"), names).ok()
}

impl Workspaces {
    fn local_place(&self, workspace: &Workspace, root: &str, path: &str) -> Result<Place> {
        if path == "~" || path.starts_with("~/") || path.starts_with('/') {
            // Before `~` is expanded, which would clean `..` away.
            if path.split('/').any(|part| part == "..") {
                return Err(Error::new(Kind::PathOutsideRoot, "the path contains a parent reference"));
            }
            return absolute(&expand_home(path, &self.home)).ok_or_else(not_found);
        }
        self.target(workspace, root, path).map(|target| target.place)
    }

    /// Reads one file, or says that it is a directory. A relative path is confined to the root.
    pub fn read_local_file(&self, workspace: &Workspace, root: &str, path: &str, start_line: i64, end_line: i64) -> Result<LocalFile> {
        if path.is_empty() || path.contains('\0') {
            return Err(outside());
        }
        let place = self.local_place(workspace, root, path)?;
        if !place.identified() || place.passes_through(&self.own_dirs()) {
            return Err(Error::new(Kind::PathDenied, "the path is inside a Fugue directory"));
        }
        // A relative walk starts at its root, an absolute one at `/`.
        let base = match path == "~" || path.starts_with("~/") || path.starts_with('/') {
            true => PathBuf::from("/"),
            false => PathBuf::from(&self.usable_root(workspace, root)?.path),
        };
        let resolved = base.join(place.relative()).into_os_string().into_string().map_err(|_| not_found())?;
        let root_relative_path = workspace
            .roots
            .iter()
            .filter(|root| !workspace.invalid_roots.contains_key(&root.name) && !crate::root::is_missing(root))
            .find(|root| is_below(&resolved, &root.path))
            .map(|root| resolved[root.path.len()..].trim_start_matches('/').to_owned())
            .unwrap_or_default();
        let stat = place.stat.as_ref().ok_or_else(not_found)?;
        let mut out = LocalFile { content: LocalContent::Directory, size: 0, language: "", resolved_path: resolved, root_relative_path };
        if fsys::kind_of(stat) == FileType::Directory {
            return Ok(out);
        }
        let (mut file, stat) = place.open_regular().map_err(|_| not_found())?;
        out.language = language_hint(&out.resolved_path);
        out.size = super::format::FileStamp::of(&stat).size;
        out.content = LocalContent::TooLarge;
        if out.size > FILE_READ_MAX_BYTES as u64 {
            return Ok(out);
        }
        let raw = fsys::read_up_to(&mut file, FILE_READ_MAX_BYTES + 1).map_err(|_| not_found())?;
        if raw.len() > FILE_READ_MAX_BYTES {
            return Ok(out);
        }
        out.size = raw.len() as u64;
        out.content = match text(raw) {
            None => LocalContent::Binary,
            Some(mut content) => {
                if content.ends_with('\n') {
                    content.pop();
                }
                let total = total_lines(&content);
                let truncated = apply_line_range(&mut content, total, start_line, end_line);
                LocalContent::Text { content, total_lines: total, truncated }
            }
        };
        Ok(out)
    }
}
