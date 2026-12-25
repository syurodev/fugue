//! The named roots of a workspace.

use std::path::{Path, PathBuf};

use crate::fsys::{self, Identity};
use crate::paths::{clean, expand_home};
use crate::{Error, Kind, Paths, Result};

/// What a workspace may do in a root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    ReadWrite,
    ReadOnly,
}

impl Access {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadWrite => "rw",
            Self::ReadOnly => "ro",
        }
    }
}

/// A root as configured. `path` is canonical once validated; `access` is the text of the file and
/// anything but `rw` is read only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Root {
    pub name: String,
    pub path: String,
    pub access: String,
}

impl std::fmt::Debug for Root {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Root").field("name", &self.name).field("access", &self.access).finish_non_exhaustive()
    }
}

impl Root {
    pub fn access(&self) -> Access {
        match self.access.as_str() {
            "rw" => Access::ReadWrite,
            _ => Access::ReadOnly,
        }
    }
}

/// A root to add.
pub type RootSpec = Root;

/// `^[a-z0-9][a-z0-9-]{0,31}$`.
pub fn validate_root_name(name: &str) -> Result<()> {
    let word = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    let valid = name.len() <= 32 && name.bytes().next().is_some_and(word) && name.bytes().all(|b| word(b) || b == b'-');
    valid.then_some(()).ok_or_else(|| Error::new(Kind::RootInvalid, "invalid root name"))
}

pub fn validate_root_access(access: &str) -> Result<()> {
    matches!(access, "rw" | "ro").then_some(()).ok_or_else(|| Error::new(Kind::RootInvalid, "root access must be 'rw' or 'ro'"))
}

/// Whether `path` is below `parent`; both clean and absolute.
pub(crate) fn is_below(path: &str, parent: &str) -> bool {
    path != parent && (parent == "/" || path.strip_prefix(parent).is_some_and(|rest| rest.starts_with('/')))
}

fn denied() -> Error {
    Error::new(Kind::PathDenied, "a root cannot be '/' or lie in the Fugue or data directory")
}

/// Refuses `/` and anything at or below a Fugue directory, by name and by identity: another
/// spelling of such a directory is the same directory.
fn check_zones(path: &str, paths: &Paths) -> Result<()> {
    if path == "/" {
        return Err(denied());
    }
    let zones = [&paths.fugue_home, &paths.data_dir];
    let identities: Vec<Identity> = zones.iter().filter_map(|zone| fsys::path_identity(zone)).collect();
    for zone in zones {
        let canonical = std::fs::canonicalize(zone).unwrap_or_else(|_| zone.clone());
        if canonical.to_str().is_some_and(|zone| path == zone || is_below(path, zone)) {
            return Err(denied());
        }
    }
    if Path::new(path).ancestors().filter_map(fsys::path_identity).any(|id| identities.contains(&id)) {
        return Err(denied());
    }
    Ok(())
}

/// Expands `~`, resolves symlinks and returns the canonical directory.
pub(crate) fn resolve_root_path(raw: &str, home: &str, paths: &Paths) -> Result<String> {
    let expanded = expand_home(raw, home);
    if !expanded.starts_with('/') {
        return Err(Error::new(Kind::RootInvalid, "the root path must be absolute"));
    }
    // The path is written into WORKSPACE.md, which a model reads.
    if expanded.chars().any(|c| c.is_control() || c == '`' || c == '|') {
        return Err(Error::new(Kind::RootInvalid, "the root path holds a control character, '`' or '|'"));
    }
    let cleaned = clean(&expanded);
    check_zones(&cleaned, paths)?;
    let resolved: PathBuf = std::fs::canonicalize(&cleaned).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => Error::new(Kind::RootMissing, "the root path does not exist"),
        _ => Error::new(Kind::RootInvalid, "the root path could not be resolved"),
    })?;
    if !resolved.is_dir() {
        return Err(Error::new(Kind::RootInvalid, "the root path is not a directory"));
    }
    let resolved = resolved.into_os_string().into_string().map_err(|_| Error::new(Kind::RootInvalid, "the root path is not UTF-8"))?;
    if resolved.chars().any(|c| c.is_control() || c == '`' || c == '|') {
        return Err(Error::new(Kind::RootInvalid, "the root path holds a control character, '`' or '|'"));
    }
    check_zones(&resolved, paths)?;
    Ok(resolved)
}

/// A new root shares no name and no directory tree with the existing ones.
pub(crate) fn check_overlap(existing: &[Root], new: &Root) -> Result<()> {
    for root in existing {
        if root.name == new.name {
            return Err(Error::new(Kind::RootInvalid, "duplicate root name"));
        }
        if root.path == new.path || is_below(&new.path, &root.path) || is_below(&root.path, &new.path) {
            return Err(Error::new(Kind::RootInvalid, "the root overlaps with another root"));
        }
    }
    Ok(())
}

pub(crate) fn validate_root(spec: &Root, home: &str, paths: &Paths, existing: &[Root]) -> Result<Root> {
    validate_root_name(&spec.name)?;
    validate_root_access(&spec.access)?;
    let root = Root { name: spec.name.clone(), path: resolve_root_path(&spec.path, home, paths)?, access: spec.access.clone() };
    check_overlap(existing, &root)?;
    Ok(root)
}

/// Gone, not a directory, or now leading somewhere else.
pub(crate) fn is_missing(root: &Root) -> bool {
    !std::fs::canonicalize(&root.path).is_ok_and(|resolved| resolved.is_dir() && resolved == Path::new(&root.path))
}

pub(crate) fn missing_names(roots: &[Root]) -> Vec<String> {
    roots.iter().filter(|root| is_missing(root)).map(|root| root.name.clone()).collect()
}
