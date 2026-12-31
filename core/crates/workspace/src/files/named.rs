//! The file a transcript names, when it does not lie where the name says from the session's root (FUG-710).
//!
//! The name and the folders are untrusted text: they only choose among files the rules of a local read allow, and
//! a search gives none outside the roots. The host asks step by step: each only when the ones before found nothing.

use std::cell::OnceCell;
use std::cmp::Reverse;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, Ordering};

use unicode_normalization::UnicodeNormalization;

use super::list::DIR_LIST_MAX;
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
/// The repositories right below a root that are looked into.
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
        // A disk that compares names byte for byte may hold the other spelling of an accented letter.
        let read = |path: &str| self.service.look_local_file(self.workspace, root, path).ok();
        let Some(found) = read(path).or_else(|| spellings(path).iter().find_map(|path| read(path))) else { return false };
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

    /// Below a folder the message names; else below that folder in a repository right below the root. The session's
    /// root is looked under first; the other roots when it has none.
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
        if folders().next().is_none() {
            return found.hits;
        }
        for roots in roots_in_turn(workspace, named.root) {
            for folder in folders() {
                for root in &roots {
                    if found.late() {
                        return found.hits;
                    }
                    found.look(root, &format!("{folder}/{name}"));
                }
            }
            if found.any() {
                break;
            }
            for root in &roots {
                let (repositories, dropped) = self.repositories(workspace, root, &|| expired() || stop.load(Ordering::Relaxed));
                found.hits.unfinished |= dropped;
                for repository in repositories {
                    for folder in folders().filter_map(plain) {
                        if found.late() {
                            return found.hits;
                        }
                        found.look(root, &format!("{repository}/{folder}/{name}"));
                    }
                }
            }
            if found.any() {
                break;
            }
        }
        found.hits
    }

    /// Among the files the session worked on (`touched`, newest first); in the file index when there is none, or the
    /// message names folders and none lies in one; else below a repository right below a root. Those in or beside a
    /// folder the message names come first.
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
        let rank = |file: &FileMatch| {
            let root = workspace.roots.iter().find(|root| root.name == file.root_name);
            let whole = root.map(|root| format!("{}/{}", root.path, file.path)).unwrap_or_default();
            folders.rank(&format!("{}/{}", file.root_name, file.path), &whole)
        };
        let outside = |file: &FileMatch| rank(file).0 == 0;
        let repositories = OnceCell::new();
        let gone = || expired() || stop.load(Ordering::Relaxed);
        let repositories = || repositories.get_or_init(|| self.repositories(workspace, named.root, &gone));

        let mut paths: Vec<&String> = touched.iter().take(NAMED_TOUCHED).filter(|path| ends_with_parts(path, name)).collect();
        paths.sort_by_key(|path| Reverse(folders.rank(path, path)));
        for path in paths {
            if found.late() {
                break;
            }
            // A relative path of a turn's record counts from the repository it was taken in.
            if !found.look(named.root, path) && !path.starts_with(['/', '~']) {
                let (repositories, dropped) = repositories();
                found.hits.unfinished |= *dropped;
                for repository in repositories {
                    found.look(named.root, &format!("{repository}/{path}"));
                }
            }
        }
        if !found.any() || (!folders.is_empty() && found.hits.files.iter().all(outside)) {
            // What the session worked on does not keep the index from a file in a named folder: both are offered.
            let earlier = std::mem::take(&mut found.hits.files);
            let cut = std::mem::take(&mut found.hits.cut);
            // No time limit: the walk has its own, and what it found is there.
            let (mut matches, truncated) = index.ending_in(self, workspace, name, stop);
            matches.sort_by_cached_key(|file| (Reverse(rank(file)), file.path.matches('/').count(), file.path.len()));
            for file in matches {
                if found.hits.cut {
                    break;
                }
                found.look(&file.root_name, &file.path);
            }
            let more = std::mem::replace(&mut found.hits.files, earlier);
            found.hits.files.extend(more);
            found.hits.files.sort_by_cached_key(|file| Reverse(rank(file)));
            found.hits.cut |= cut || found.hits.files.len() > NAMED_FOUND;
            found.hits.files.truncate(NAMED_FOUND);
            found.hits.unfinished |= truncated;
        }
        if !found.any() {
            // The session may have worked in one of the repositories below a root, and that one may ignore it.
            for roots in roots_in_turn(workspace, named.root) {
                for root in roots {
                    let (repositories, dropped) = self.repositories(workspace, root, &gone);
                    found.hits.unfinished |= dropped;
                    for repository in repositories {
                        if found.late() {
                            break;
                        }
                        found.look(root, &format!("{repository}/{name}"));
                    }
                }
                if found.any() {
                    break;
                }
            }
        }
        found.hits.unsure = !folders.is_empty() && found.any() && found.hits.files.iter().all(outside);
        found.hits
    }

    /// The folders right below `root` that are repositories of their own, and whether some were left out.
    pub(crate) fn repositories(&self, workspace: &Workspace, root: &str, expired: &dyn Fn() -> bool) -> (Vec<String>, bool) {
        let Ok(entries) = self.list_dir(workspace, root, "") else {
            // A root that is there and was not listed may hold one; one that is missing holds none.
            let there = workspace.roots.iter().any(|held| held.name == root && !crate::root::is_missing(held));
            return (Vec::new(), there && !workspace.invalid_roots.contains_key(root));
        };
        // The listing itself is cut at this many names.
        let dropped = entries.len() >= DIR_LIST_MAX;
        let mut repositories = Vec::new();
        for entry in entries.into_iter().filter(|entry| entry.is_dir && entry.name != ".git") {
            if expired() {
                return (repositories, true);
            }
            if self.look_local_file(workspace, root, &format!("{}/.git", entry.name)).is_err() {
                continue;
            }
            if repositories.len() == REPOSITORIES {
                return (repositories, true);
            }
            repositories.push(entry.name);
        }
        (repositories, dropped)
    }
}

/// The composed and decomposed spellings of `path` that are not `path` itself.
fn spellings(path: &str) -> Vec<String> {
    let both = [path.nfc().collect::<String>(), path.nfd().collect()];
    both.into_iter().filter(|other| other != path).collect()
}

/// The session's root, then the others.
fn roots_in_turn<'a>(workspace: &'a Workspace, first: &'a str) -> [Vec<&'a str>; 2] {
    let others = workspace.roots.iter().map(|root| root.name.as_str()).filter(|name| *name != first);
    [vec![first], others.collect()]
}

#[cfg(test)]
#[path = "../tests/named.rs"]
mod tests;
