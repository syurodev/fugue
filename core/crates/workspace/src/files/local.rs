//! Reads of a file a transcript names: it may be anywhere the user can read, except Fugue's own
//! directories.

use std::path::{Path, PathBuf};

use rustix::fs::{FileType, Stat};

use super::format::language_hint;
use super::read::{apply_line_range, text, total_lines, FILE_READ_MAX_BYTES};
use super::target::{no_permission, not_found, outside};
use crate::fsys::{self, Place, Walk};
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
    /// Not read: the caller has it, or asked only what is there.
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
/// Folders the system starts or installs when they are opened. The old desktop app named the first four; the
/// others are the macOS kinds that open an installer.
const BUNDLES: &[&str] = &["app", "bundle", "workflow", "action", "prefpane", "saver", "pkg", "mpkg", "plugin"];
const EXECUTE_BITS: u32 = 0o111;

/// The rule, on a path with its links resolved and the mode of what is there.
pub fn open_action(resolved: &Path, directory: bool, mode: u32) -> OpenAction {
    let extension = resolved.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    // A folder named exactly `.app` is a bundle too, though such a name has no extension.
    let after_dot = resolved.file_name().and_then(|name| name.to_str()).and_then(|name| name.rsplit_once('.'));
    let suffix = after_dot.map(|(_, suffix)| suffix.to_ascii_lowercase()).unwrap_or_default();
    let runnable = match directory {
        true => BUNDLES.contains(&suffix.as_str()),
        false => !OPENABLE.contains(&extension.as_str()) || mode & EXECUTE_BITS != 0,
    };
    match runnable {
        true => OpenAction::Reveal,
        false => OpenAction::Open,
    }
}

pub struct LocalFile {
    pub content: LocalContent,
    /// What was read: the file, its size and times, and the lines asked for. Empty for a directory.
    pub stamp: String,
    pub open_action: OpenAction,
    pub size: u64,
    pub language: &'static str,
    /// Canonical, symlinks resolved.
    pub resolved_path: String,
    /// `resolved_path` relative to the root that holds it, empty outside every root.
    pub root_relative_path: String,
    /// The name of that root, empty outside every root.
    pub root_name: String,
}

/// How much of a file the caller wants.
#[derive(Clone, Copy)]
enum Want<'a> {
    /// The lines of a range, unless the file is what the stamp names.
    Lines(i64, i64, Option<&'a str>),
    /// Only what is there.
    Look,
}

/// Two reads with one stamp read the same bytes of the same file, as far as the system tells: a file put in its
/// place has another inode or change time, whatever its size and modification time.
fn stamp(stat: &Stat, start_line: i64, end_line: i64) -> String {
    // The fields differ in type between the platforms.
    #[allow(clippy::unnecessary_cast)]
    let of = [
        stat.st_dev as i128,
        stat.st_ino as i128,
        stat.st_size as i128,
        stat.st_mtime as i128,
        stat.st_mtime_nsec as i128,
        stat.st_ctime as i128,
        stat.st_ctime_nsec as i128,
        i128::from(start_line),
        i128::from(end_line),
    ];
    of.map(|part| part.to_string()).join(":")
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
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => no_permission(),
                _ => not_found(),
            });
        }
        self.target(workspace, root, path).map(|target| target.place)
    }

    /// Reads one file, or says that it is a directory. A relative path is confined to the root.
    pub fn read_local_file(&self, workspace: &Workspace, root: &str, path: &str, start_line: i64, end_line: i64) -> Result<LocalFile> {
        self.local_file(workspace, root, path, Want::Lines(start_line, end_line, None))
    }

    /// The same, but a file that still is what the `known` stamp names is not read.
    pub fn read_local_file_since(
        &self,
        workspace: &Workspace,
        root: &str,
        path: &str,
        (start_line, end_line): (i64, i64),
        known: Option<&str>,
    ) -> Result<LocalFile> {
        self.local_file(workspace, root, path, Want::Lines(start_line, end_line, known))
    }

    /// What is at `path`, under the same rules, without reading it.
    pub fn look_local_file(&self, workspace: &Workspace, root: &str, path: &str) -> Result<LocalFile> {
        self.local_file(workspace, root, path, Want::Look)
    }

    fn local_file(&self, workspace: &Workspace, root: &str, path: &str, want: Want<'_>) -> Result<LocalFile> {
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
        let (root_name, root_relative_path) = workspace
            .roots
            .iter()
            .filter(|root| !workspace.invalid_roots.contains_key(&root.name) && !crate::root::is_missing(root))
            // The root itself is in its own root, with nothing below it.
            .find(|root| resolved_path == root.path || is_below(&resolved_path, &root.path))
            .map(|root| (root.name.clone(), resolved_path[root.path.len()..].trim_start_matches('/').to_owned()))
            .unwrap_or_default();
        let stat = place.stat.as_ref().ok_or_else(not_found)?;
        let kind = fsys::kind_of(stat);
        let directory = kind == FileType::Directory;
        // The type of the mode differs between the platforms.
        #[allow(clippy::unnecessary_cast)]
        let mode = stat.st_mode as u32;
        let mut out = LocalFile {
            content: LocalContent::Directory,
            stamp: String::new(),
            open_action: open_action(Path::new(&resolved_path), directory, mode),
            size: 0,
            language: "",
            resolved_path,
            root_relative_path,
            root_name,
        };
        if directory {
            return Ok(out);
        }
        // A device, a pipe or a socket is no file to read or open.
        if kind != FileType::RegularFile {
            return Err(not_found());
        }
        out.language = language_hint(&out.resolved_path);
        out.size = super::format::FileStamp::of(stat).size;
        out.content = LocalContent::Unchanged;
        let Want::Lines(start_line, end_line, known) = want else { return Ok(out) };
        if known == Some(stamp(stat, start_line, end_line).as_str()) {
            out.stamp = stamp(stat, start_line, end_line);
            return Ok(out);
        }
        let (mut file, stat) = place.open_regular().map_err(|err| match err {
            Walk::Denied => no_permission(),
            _ => not_found(),
        })?;
        out.stamp = stamp(&stat, start_line, end_line);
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
