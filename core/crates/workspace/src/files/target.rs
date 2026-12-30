//! One path below one root: where it leads and whether it may be read or written.

use std::path::{Path, PathBuf};

use crate::fsys::{self, Identity, Place, Walk};
use crate::service::{Workspace, Workspaces};
use crate::{Access, Error, Kind, Result, Root};

pub(super) fn outside() -> Error {
    Error::new(Kind::PathOutsideRoot, "the path is not inside the workspace root")
}

pub(super) fn not_found() -> Error {
    Error::new(Kind::FileNotFound, "the file does not exist in the workspace root or cannot be read")
}

pub(super) fn no_permission() -> Error {
    Error::new(Kind::PermissionDenied, "there is no permission to read the file")
}

fn has_git(relative: &Path) -> bool {
    relative.components().any(|part| part.as_os_str().to_str().is_some_and(|part| part.eq_ignore_ascii_case(".git")))
}

pub(super) struct Target {
    pub place: Place,
    pub access: Access,
    /// No write may touch it: inside `.git`, a credential directory or a Fugue directory.
    pub protected: bool,
}

impl Workspaces {
    /// The root `name` of the workspace, the only one when it is empty, if it may be used.
    pub(super) fn usable_root<'a>(&self, workspace: &'a Workspace, name: &str) -> Result<&'a Root> {
        let root = match (name, workspace.roots.as_slice()) {
            ("", []) => return Err(Error::new(Kind::RootMissing, "the workspace has no configured roots")),
            ("", [only]) => only,
            ("", _) => return Err(Error::new(Kind::RootInvalid, "the workspace has several roots; name one")),
            (name, roots) => roots
                .iter()
                .find(|root| root.name == name)
                .ok_or_else(|| Error::new(Kind::RootInvalid, "root not found in the workspace"))?,
        };
        if let Some(err) = workspace.invalid_roots.get(&root.name) {
            return Err(err.clone());
        }
        if crate::root::is_missing(root) {
            return Err(Error::new(Kind::RootMissing, "the root is missing on disk"));
        }
        Ok(root)
    }

    /// Fugue's runtime, data, home and workspaces directories.
    pub(super) fn own_dirs(&self) -> Vec<Identity> {
        // The workspaces may be moved out of the Fugue home.
        [&self.paths.runtime_dir, &self.paths.data_dir, &self.paths.fugue_home, &self.paths.workspaces_dir]
            .into_iter()
            .chain(&self.paths.private_dirs)
            .filter_map(|dir| fsys::path_identity(dir))
            .collect()
    }

    fn protected_dirs(&self) -> Vec<Identity> {
        let mut dirs = self.own_dirs();
        let home = PathBuf::from(&self.home);
        dirs.extend([".ssh", ".gnupg", ".aws", ".config/gcloud"].iter().filter_map(|dir| fsys::path_identity(&home.join(dir))));
        dirs
    }

    /// The data directory and what else is Fugue's own, not the whole runtime directory: it holds
    /// other programs' files too, such as mounted shares.
    pub(super) fn unreadable_paths(&self) -> impl Iterator<Item = &PathBuf> {
        std::iter::once(&self.paths.data_dir).chain(&self.paths.private_dirs)
    }

    pub(super) fn unreadable_dirs(&self) -> Vec<Identity> {
        self.unreadable_paths().filter_map(|dir| fsys::path_identity(dir)).collect()
    }

    /// Whether the host may watch `directory` for the open files in it: it is where its path says,
    /// with no link on the way, and in none of the directories that are never read. It reads the
    /// file system.
    pub fn may_watch(&self, directory: &Path) -> bool {
        let unreadable = self.unreadable_dirs();
        std::fs::canonicalize(directory).is_ok_and(|real| real == directory)
            && directory.ancestors().all(|dir| fsys::path_identity(dir).is_some_and(|id| !unreadable.contains(&id)))
    }

    /// Nothing of those is ever read through a root that holds it.
    pub(super) fn readable(&self, place: &Place) -> Result<()> {
        if !place.identified() || place.passes_through(&self.unreadable_dirs()) {
            return Err(Error::new(Kind::PathDenied, "the path is inside a Fugue directory"));
        }
        Ok(())
    }

    pub(super) fn target(&self, workspace: &Workspace, root_name: &str, path: &str) -> Result<Target> {
        if path.is_empty() {
            return Err(outside());
        }
        let names = fsys::clean_relative(path).ok_or_else(outside)?;
        let requested: PathBuf = names.iter().collect();
        let root = self.usable_root(workspace, root_name)?;
        let place = fsys::walk(Path::new(&root.path), names).map_err(|err| match err {
            Walk::Outside => outside(),
            Walk::Denied => no_permission(),
            Walk::Missing | Walk::Failed => not_found(),
        })?;
        self.readable(&place)?;
        let protected = has_git(&requested) || has_git(&place.relative()) || place.passes_through(&self.protected_dirs());
        Ok(Target { place, access: root.access(), protected })
    }

    /// The canonical absolute path of an existing file of a root.
    pub fn resolve_path(&self, workspace: &Workspace, root_name: &str, path: &str) -> Result<PathBuf> {
        let target = self.target(workspace, root_name, path)?;
        if target.place.stat.is_none() {
            return Err(not_found());
        }
        let root = self.usable_root(workspace, root_name)?;
        Ok(Path::new(&root.path).join(target.place.relative()))
    }

    /// As [`Workspaces::resolve_path`], also for a file that is not there: where it would be, with
    /// the links of what is left on the way followed, and confined to the root in the same way.
    /// Nothing may be read from the answer: it is a name to look something up by.
    pub fn resolve_path_or_gone(&self, workspace: &Workspace, root_name: &str, path: &str) -> Result<PathBuf> {
        let target = self.target(workspace, root_name, path)?;
        let root = self.usable_root(workspace, root_name)?;
        Ok(Path::new(&root.path).join(target.place.relative()))
    }
}
