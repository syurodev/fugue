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
    Text {
        content: String,
        total_lines: usize,
        truncated: bool,
    },
    Binary,
    TooLarge,
    Directory,
    /// The size and time are those the caller already has.
    Unchanged,
}

/// What the system may do with a file the user asks to open (FUG-459).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenAction {
    /// Its default application opens it.
    Open,
    /// It is only shown in the file manager: opening it could run it.
    Reveal,
}

/// Documents, images, media and data or plain text files, whose default handler is a viewer or an editor.
/// An allowlist, because a list of runnable types is never complete and an agent may have just made the file.
/// Pages a browser would run script from (html, svg, xml) are not in it.
const OPENABLE: &[&str] = &[
    "pdf", "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "txt", "md", "csv", "tsv", "log", "json", "yaml", "yml", "toml", "docx",
    "xlsx", "pptx", "odt", "ods", "odp", "mp3", "mp4", "mov", "wav", "go", "ts", "tsx", "rs", "java", "kt", "c", "h", "cpp", "hpp", "css",
    "sql", "proto",
];
/// Folders the system starts as a program.
const BUNDLES: &[&str] = &["app", "bundle", "workflow", "action"];
const EXECUTE_BITS: u32 = 0o111;

/// The rule, on a path with its links resolved and the mode of what is there.
pub fn open_action(resolved: &Path, directory: bool, mode: u32) -> OpenAction {
    let extension = resolved.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    let runnable = match directory {
        true => BUNDLES.contains(&extension.as_str()),
        false => !OPENABLE.contains(&extension.as_str()) || mode & EXECUTE_BITS != 0,
    };
    match runnable {
        true => OpenAction::Reveal,
        false => OpenAction::Open,
    }
}

pub struct LocalFile {
    pub content: LocalContent,
    pub mtime_ns: i64,
    pub open_action: OpenAction,
    pub size: u64,
    pub language: &'static str,
    /// Canonical, symlinks resolved.
    pub resolved_path: String,
    /// `resolved_path` relative to the root that holds it, empty outside every root.
    pub root_relative_path: String,
}

fn denied() -> Error {
    Error::new(Kind::PathDenied, "there is no permission to read the file")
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
            let expanded = expand_home(path, &self.home);
            return absolute(&expanded).ok_or_else(|| match std::fs::metadata(&expanded) {
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => denied(),
                _ => not_found(),
            });
        }
        self.target(workspace, root, path).map(|target| target.place)
    }

    /// Reads one file, or says that it is a directory. A relative path is confined to the root.
    pub fn read_local_file(&self, workspace: &Workspace, root: &str, path: &str, start_line: i64, end_line: i64) -> Result<LocalFile> {
        self.read_local_file_since(workspace, root, path, (start_line, end_line), None)
    }

    /// The same, but a file that still has the `known` size and time is not opened.
    pub fn read_local_file_since(
        &self,
        workspace: &Workspace,
        root: &str,
        path: &str,
        (start_line, end_line): (i64, i64),
        known: Option<(u64, i64)>,
    ) -> Result<LocalFile> {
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
        let resolved_path = base.join(place.relative()).into_os_string().into_string().map_err(|_| not_found())?;
        let root_relative_path = workspace
            .roots
            .iter()
            .filter(|root| !workspace.invalid_roots.contains_key(&root.name) && !crate::root::is_missing(root))
            .find(|root| is_below(&resolved_path, &root.path))
            .map(|root| resolved_path[root.path.len()..].trim_start_matches('/').to_owned())
            .unwrap_or_default();
        let stat = place.stat.as_ref().ok_or_else(not_found)?;
        let directory = fsys::kind_of(stat) == FileType::Directory;
        let stamp = super::format::FileStamp::of(stat);
        // The type of the mode differs between the platforms.
        #[allow(clippy::unnecessary_cast)]
        let mode = stat.st_mode as u32;
        let mut out = LocalFile {
            content: LocalContent::Directory,
            mtime_ns: stamp.mtime_ns,
            open_action: open_action(Path::new(&resolved_path), directory, mode),
            size: 0,
            language: "",
            resolved_path,
            root_relative_path,
        };
        if directory {
            return Ok(out);
        }
        out.language = language_hint(&out.resolved_path);
        out.size = stamp.size;
        if known == Some((stamp.size, stamp.mtime_ns)) && stamp.mtime_ns != 0 {
            out.content = LocalContent::Unchanged;
            return Ok(out);
        }
        let (mut file, stat) = place.open_regular().map_err(|_| match fsys::kind_of(stat) {
            // It is there and is a file: what refused the open is its permissions.
            FileType::RegularFile => denied(),
            _ => not_found(),
        })?;
        let stamp = super::format::FileStamp::of(&stat);
        (out.size, out.mtime_ns) = (stamp.size, stamp.mtime_ns);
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
