//! One directory of a root.

use std::collections::BinaryHeap;
use std::os::fd::AsFd;

use rustix::fs::FileType;

use super::ignore::Stack;
use super::target::not_found;
use crate::fsys;
use crate::service::{Workspace, Workspaces};
use crate::Result;

/// The most entries of one listing.
pub const DIR_LIST_MAX: usize = 1000;

#[derive(Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// Matches a `.gitignore` of the root or `files.exclude`, or lies in such a directory.
    pub ignored: bool,
}

/// Names and paths are the user's: not shown.
impl std::fmt::Debug for DirEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirEntry").field("is_dir", &self.is_dir).field("ignored", &self.ignored).finish_non_exhaustive()
    }
}

impl Workspaces {
    /// The first 1000 entries by name; an empty path is the root. A name that is not UTF-8 is
    /// left out: no later call could name it.
    pub fn list_dir(&self, workspace: &Workspace, root: &str, path: &str) -> Result<Vec<DirEntry>> {
        let path = if path.is_empty() { "." } else { path };
        let target = self.target(workspace, root, path)?;
        let dir = match target.place.leaf() {
            Some(leaf) => fsys::open_dir_at(target.place.parent(), leaf),
            None if target.place.stat.is_some() => fsys::open_dir_at(target.place.parent(), ".".as_ref()),
            None => return Err(not_found()),
        }
        .map_err(|_| not_found())?;
        // The smallest names, without holding every name of a huge directory.
        let mut names: BinaryHeap<String> = BinaryHeap::new();
        fsys::each_name(dir.as_fd(), |name| {
            if let Ok(name) = name.into_string() {
                names.push(name);
                if names.len() > DIR_LIST_MAX {
                    names.pop();
                }
            }
            true
        })
        .map_err(|_| not_found())?;

        let relative: Vec<String> = target.place.names.iter().filter_map(|name| name.to_str().map(str::to_owned)).collect();
        let root_dir = self.usable_root(workspace, root)?;
        let (stack, in_ignored) = Stack::at(root_dir.path.as_ref(), &workspace.config.files_exclude, &relative);
        let prefix = relative.iter().map(|name| format!("{name}/")).collect::<String>();
        let entries = names.into_sorted_vec().into_iter().filter_map(|name| {
            let stat = fsys::stat_at(dir.as_fd(), name.as_ref()).ok()?;
            let is_dir = fsys::kind_of(&stat) == FileType::Directory;
            #[allow(clippy::unnecessary_cast)]
            let size = if is_dir { 0 } else { stat.st_size as u64 };
            let ignored = in_ignored || stack.ignored(&format!("{prefix}{name}"), is_dir);
            Some(DirEntry { name, is_dir, size, ignored })
        });
        Ok(entries.collect())
    }
}
