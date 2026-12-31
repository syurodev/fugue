//! The file a transcript names, when it does not lie where the name says from the session's root (FUG-710).
//!
//! The name and the folders are untrusted text: they only choose among files the rules of a local read allow, and
//! a search gives none outside the roots. The host asks step by step: each only when the ones before found nothing.

use std::cell::OnceCell;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, Ordering};

use super::local::LocalContent;
use super::rank::{ends_with_parts, plain, Folders};
use super::search::{FileIndex, FileMatch};
use crate::service::{Workspace, Workspaces};

/// The folders of the message that are looked in.
pub const NAMED_FOLDERS: usize = 16;
/// The files offered.
pub const NAMED_FOUND: usize = 20;
/// The paths the session worked on that are looked at.
pub const NAMED_TOUCHED: usize = 100;
/// The folders right below the root that are looked at for being a repository.
const REPOSITORIES: usize = 200;

/// A file named in a session.
pub struct NamedFile<'a> {
    /// The root the session started in.
    pub root: &'a str,
    /// The path as written, without lines.
    pub name: &'a str,
    /// The folders the same message names.
    pub folders: &'a [String],
}

/// What one step of the search found.
#[derive(Default)]
pub struct NamedHits {
    pub files: Vec<FileMatch>,
    /// More files match than are given.
    pub cut: bool,
    /// The message names folders and no file lies in one of them.
    pub unsure: bool,
    /// Time or the index ran out before every place was looked at.
    pub unfinished: bool,
}

/// The files found so far, each once.
struct Found<'a> {
    service: &'a Workspaces,
    workspace: &'a Workspace,
    /// Says that the time for the step is over.
    expired: &'a dyn Fn() -> bool,
    stop: &'a AtomicBool,
    hits: NamedHits,
    /// Device and inode of each file taken: two spellings of one file are one.
    seen: Vec<(u64, u64)>,
}

impl<'a> Found<'a> {
    fn new(service: &'a Workspaces, workspace: &'a Workspace, expired: &'a dyn Fn() -> bool, stop: &'a AtomicBool) -> Self {
        Self { service, workspace, expired, stop, hits: NamedHits::default(), seen: Vec::new() }
    }

    fn late(&mut self) -> bool {
        let late = self.stop.load(Ordering::Relaxed) || (self.expired)();
        self.hits.unfinished |= late;
        late
    }

    /// Takes the file at `path` of `root`, if one may be read there and lies in a root. True when a file is there.
    fn look(&mut self, root: &str, path: &str) -> bool {
        if self.hits.cut || self.stop.load(Ordering::Relaxed) {
            return false;
        }
        let Ok(found) = self.service.look_local_file(self.workspace, root, path) else { return false };
        if matches!(found.content, LocalContent::Directory) || found.root_name.is_empty() {
            return false;
        }
        let Ok(meta) = std::fs::metadata(&found.resolved_path) else { return false };
        let identity = (meta.dev(), meta.ino());
        if !self.seen.contains(&identity) {
            if self.hits.files.len() >= NAMED_FOUND {
                self.hits.cut = true;
            } else {
                self.seen.push(identity);
                self.hits.files.push(FileMatch { root_name: found.root_name, path: found.root_relative_path });
            }
        }
        true
    }

    fn any(&self) -> bool {
        !self.hits.files.is_empty()
    }
}

impl Workspaces {
    /// The file where the name says from the session's root, under the rules of any local read.
    pub fn named_as_written(&self, workspace: &Workspace, root: &str, name: &str) -> Option<FileMatch> {
        let found = self.look_local_file(workspace, root, name).ok()?;
        let file = !matches!(found.content, LocalContent::Directory);
        file.then(|| FileMatch { root_name: root.to_owned(), path: name.to_owned() })
    }

    /// Below a folder the message names; else below that folder in a repository right below the root.
    pub fn named_in_folders(
        &self,
        workspace: &Workspace,
        named: &NamedFile<'_>,
        expired: &dyn Fn() -> bool,
        stop: &AtomicBool,
    ) -> NamedHits {
        let mut found = Found::new(self, workspace, expired, stop);
        let Some(name) = plain(named.name) else { return found.hits };
        let folders = || named.folders.iter().take(NAMED_FOLDERS).map(|folder| folder.trim_end_matches('/'));
        for folder in folders() {
            if found.late() {
                return found.hits;
            }
            found.look(named.root, &format!("{folder}/{name}"));
        }
        if found.any() || folders().next().is_none() {
            return found.hits;
        }
        for repository in self.repositories(workspace, named.root, expired) {
            for folder in folders().filter_map(plain) {
                if found.late() {
                    return found.hits;
                }
                found.look(named.root, &format!("{repository}/{folder}/{name}"));
            }
        }
        found.hits
    }

    /// Among the files the session worked on (`touched`, newest first); else in the file index; else below a
    /// repository right below the root. Those in a folder the message names come first.
    pub fn named_elsewhere(
        &self,
        workspace: &Workspace,
        index: &FileIndex,
        named: &NamedFile<'_>,
        touched: &[String],
        expired: &dyn Fn() -> bool,
        stop: &AtomicBool,
    ) -> NamedHits {
        let mut found = Found::new(self, workspace, expired, stop);
        let Some(name) = plain(named.name) else { return found.hits };
        let folders = Folders::new(named.folders.iter().take(NAMED_FOLDERS), name, &self.home);
        let repositories = OnceCell::new();
        let repositories = || repositories.get_or_init(|| self.repositories(workspace, named.root, expired));

        let mut paths: Vec<&String> = touched.iter().take(NAMED_TOUCHED).filter(|path| ends_with_parts(path, name)).collect();
        paths.sort_by_key(|path| std::cmp::Reverse(folders.rank(path, path)));
        for path in paths {
            if found.late() {
                break;
            }
            // A relative path of a turn's record counts from the repository it was taken in.
            if !found.look(named.root, path) && !path.starts_with(['/', '~']) {
                for repository in repositories() {
                    found.look(named.root, &format!("{repository}/{path}"));
                }
            }
        }
        if !found.any() {
            // No time limit: the walk has its own, and what it found is there.
            let (mut matches, truncated) = index.ending_in(self, workspace, name, stop);
            let whole = |file: &FileMatch| {
                let root = workspace.roots.iter().find(|root| root.name == file.root_name);
                root.map(|root| format!("{}/{}", root.path, file.path)).unwrap_or_default()
            };
            matches.sort_by_cached_key(|file| {
                let rank = folders.rank(&format!("{}/{}", file.root_name, file.path), &whole(file));
                (std::cmp::Reverse(rank), file.path.matches('/').count(), file.path.len())
            });
            for file in matches {
                if found.hits.cut {
                    break;
                }
                found.look(&file.root_name, &file.path);
            }
            found.hits.unfinished |= truncated;
        }
        if !found.any() {
            // The session may have worked in one of the repositories below its root, and that one may ignore it.
            for repository in repositories() {
                if found.late() {
                    break;
                }
                found.look(named.root, &format!("{repository}/{name}"));
            }
        }
        let outside = |file: &FileMatch| {
            let root = workspace.roots.iter().find(|root| root.name == file.root_name);
            let whole = root.map(|root| format!("{}/{}", root.path, file.path)).unwrap_or_default();
            folders.rank(&format!("{}/{}", file.root_name, file.path), &whole) == 0
        };
        found.hits.unsure = !folders.is_empty() && found.any() && found.hits.files.iter().all(outside);
        found.hits
    }

    /// The folders right below the root that are repositories of their own.
    fn repositories(&self, workspace: &Workspace, root: &str, expired: &dyn Fn() -> bool) -> Vec<String> {
        let entries = self.list_dir(workspace, root, "").unwrap_or_default();
        let folders = entries.into_iter().filter(|entry| entry.is_dir && entry.name != ".git").take(REPOSITORIES);
        let is_repository = |name: &String| !expired() && self.look_local_file(workspace, root, &format!("{name}/.git")).is_ok();
        folders.map(|entry| entry.name).filter(is_repository).collect()
    }
}

#[cfg(test)]
#[path = "../tests/named.rs"]
mod tests;
