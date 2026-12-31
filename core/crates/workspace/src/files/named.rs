//! The file a transcript names, when it does not lie where the name says from the session's root (FUG-710).
//!
//! The name and the folders are untrusted text: they only choose among files the rules of a local read allow. Each
//! step is tried only when the ones before found nothing.

use std::sync::atomic::{AtomicBool, Ordering};

use super::local::LocalContent;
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
    /// The files the session read, wrote or changed, newest first.
    pub touched: &'a [String],
}

/// Whether `path` ends with `name` on whole parts.
pub fn ends_with_parts(path: &str, name: &str) -> bool {
    path.strip_suffix(name).is_some_and(|head| head.is_empty() || head.ends_with('/'))
}

/// `name` as parts below a folder; `None` when it is not one that can be looked for elsewhere.
fn plain(name: &str) -> Option<&str> {
    let mut name = name;
    while let Some(rest) = name.strip_prefix("./") {
        name = rest;
    }
    let odd = name.starts_with(['/', '~']) || name.contains('\0') || name.split('/').any(|part| matches!(part, "" | "." | ".."));
    (!odd).then_some(name)
}

/// The files found so far, each once.
struct Found<'a> {
    service: &'a Workspaces,
    workspace: &'a Workspace,
    /// Says that the time for the search is over.
    expired: &'a dyn Fn() -> bool,
    stop: &'a AtomicBool,
    files: Vec<FileMatch>,
}

impl Found<'_> {
    fn done(&self) -> bool {
        self.files.len() >= NAMED_FOUND || self.stop.load(Ordering::Relaxed) || (self.expired)()
    }

    /// Takes the file at `path` of `root`, if one may be read there. True when a file is there.
    fn look(&mut self, root: &str, path: &str) -> bool {
        if self.done() {
            return false;
        }
        let Ok(found) = self.service.look_local_file(self.workspace, root, path) else { return false };
        if matches!(found.content, LocalContent::Directory) {
            return false;
        }
        // A file outside every root is named by where it really is.
        let path = match found.root_name.is_empty() {
            true => found.resolved_path,
            false => found.root_relative_path,
        };
        let file = FileMatch { root_name: found.root_name, path };
        if !self.files.contains(&file) {
            self.files.push(file);
        }
        true
    }
}

impl Workspaces {
    /// The files `named` may mean, at most [`NAMED_FOUND`].
    pub fn find_named(
        &self,
        workspace: &Workspace,
        index: &FileIndex,
        named: &NamedFile<'_>,
        expired: &dyn Fn() -> bool,
        stop: &AtomicBool,
    ) -> Vec<FileMatch> {
        let mut found = Found { service: self, workspace, expired, stop, files: Vec::new() };
        // As written from the session's root: the name stays as it is, a link on the way too.
        if found.look(named.root, named.name) {
            return vec![FileMatch { root_name: named.root.to_owned(), path: named.name.to_owned() }];
        }
        let Some(name) = plain(named.name) else { return Vec::new() };
        let folders = || named.folders.iter().take(NAMED_FOLDERS);
        for folder in folders() {
            found.look(named.root, &format!("{}/{name}", folder.trim_end_matches('/')));
        }
        if !found.files.is_empty() {
            return found.files;
        }
        let repositories = std::cell::OnceCell::new();
        let repositories = || repositories.get_or_init(|| self.repositories(workspace, named.root, expired));
        for path in named.touched.iter().take(NAMED_TOUCHED).filter(|path| ends_with_parts(path, name)) {
            // A relative path of a turn's record counts from the repository it was taken in.
            if !found.look(named.root, path) && !path.starts_with('/') {
                for repository in repositories() {
                    found.look(named.root, &format!("{repository}/{path}"));
                }
            }
        }
        if !found.files.is_empty() {
            return found.files;
        }
        for file in index.ending_in(self, workspace, name, NAMED_FOUND, stop) {
            found.look(&file.root_name, &file.path);
        }
        if !found.files.is_empty() {
            return found.files;
        }
        // The session may have worked in one of the repositories below its root, and that one may ignore the file.
        for repository in repositories() {
            found.look(named.root, &format!("{repository}/{name}"));
            for folder in folders().filter(|folder| plain(folder.trim_end_matches('/')).is_some()) {
                found.look(named.root, &format!("{repository}/{}/{name}", folder.trim_end_matches('/')));
            }
        }
        found.files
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
