//! Removing a workspace: its record, its accepted copy and its own directory, never a root.

use std::ffi::OsStr;
use std::os::fd::{AsFd, OwnedFd};

use rustix::fs::FileType;

use super::update::check_expected;
use super::{store, Probe, Records, Workspace, Workspaces};
use crate::{fsys, Error, Kind, Result};

fn unsafe_dirs() -> Error {
    Error::new(Kind::PathDenied, "the workspace directories are not safe to remove")
}

/// A version 7 UUID, the only kind of ID the host makes.
fn is_workspace_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    fugue_platform::ids::is_uuid(id) && bytes.len() == 36 && bytes[14] == b'7' && b"89ab".contains(&bytes[19])
}

fn expect(dir: &OwnedFd, name: &OsStr, want: FileType) -> Result<()> {
    let stat = fsys::stat_at(dir.as_fd(), name).map_err(|_| unsafe_dirs())?;
    (fsys::kind_of(&stat) == want).then_some(()).ok_or_else(unsafe_dirs)
}

/// A workspace whose record is gone and whose directories are still to be removed.
pub struct Removal {
    pub workspace: Workspace,
    parents: [OwnedFd; 2],
    probe: Probe,
}

impl Removal {
    /// Removes the directories, which takes as long as they are large. It returns what was
    /// deleted, and why a directory of it is still there when a tree was not removed.
    pub fn remove(self) -> (Workspace, Option<Error>) {
        let id = &self.workspace.id;
        (self.probe)(id);
        let left = self
            .parents
            .iter()
            .try_for_each(|parent| fsys::remove_tree(parent.as_fd(), id.as_ref(), 0))
            .err()
            .map(|_| Error::new(Kind::DeleteFailed, "a workspace directory could not be removed"));
        (self.workspace, left)
    }
}

impl Workspaces {
    /// The two directories an entry named `id` is removed from, both opened and verified.
    fn removal_parents(&self, id: &str) -> Result<(OwnedFd, OwnedFd)> {
        let data = fsys::open_dir(&self.paths.data_dir).map_err(|_| unsafe_dirs())?;
        let accepted = fsys::open_dir_at(data.as_fd(), OsStr::new("workspaces")).map_err(|_| unsafe_dirs())?;
        // Only the workspaces directory inside the Fugue home is ever removed from.
        let home = std::fs::canonicalize(&self.paths.fugue_home).map_err(|_| unsafe_dirs())?;
        let workspaces = fsys::open_dir(&self.paths.workspaces_dir).map_err(|_| unsafe_dirs())?;
        let expected = fsys::open_canonical_dir(&home.join("workspaces")).map_err(|_| unsafe_dirs())?;
        let same = match (expected.last(), fsys::identity_of(workspaces.as_fd())) {
            (Some(expected), Ok(have)) => fsys::identity_of(expected.as_fd()).is_ok_and(|want| want == have),
            _ => false,
        };
        if !same {
            return Err(unsafe_dirs());
        }
        expect(&accepted, id.as_ref(), FileType::Directory)?;
        expect(&workspaces, id.as_ref(), FileType::Directory)?;
        let copy = fsys::open_dir_at(accepted.as_fd(), id.as_ref()).map_err(|_| unsafe_dirs())?;
        expect(&copy, OsStr::new("accepted.toml"), FileType::RegularFile)?;
        Ok((accepted, workspaces))
    }

    /// Deletes the workspace whose configuration is `expected_hash` and whose name is
    /// `confirm_name`. An `Err` deleted nothing. An `Ok` says what was deleted, and with it why
    /// a directory of it is still there when its record went but a tree did not.
    pub fn delete(&self, db: &impl Records, id: &str, expected_hash: &str, confirm_name: &str) -> Result<(Workspace, Option<Error>)> {
        self.delete_record(db, id, expected_hash, confirm_name).map(Removal::remove)
    }

    /// The first half of [`Workspaces::delete`]: everything is checked and the record removed.
    /// The deletion is made once this returns; [`Removal::remove`] takes the directories.
    pub fn delete_record(&self, db: &impl Records, id: &str, expected_hash: &str, confirm_name: &str) -> Result<Removal> {
        if !is_workspace_id(id) {
            return Err(Error::new(Kind::IdInvalid, "workspace id is invalid"));
        }
        if expected_hash.is_empty() || confirm_name.is_empty() {
            return Err(Error::new(Kind::ConfirmationRequired, "expected_hash and confirm_name are required"));
        }
        // A workspace that has no directory is not one that is unsafe to delete.
        if std::fs::symlink_metadata(self.paths.workspace_dir(id)).is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound) {
            return Err(Error::new(Kind::NotFound, "workspace not found"));
        }
        // Refused directories keep the record, so that the deletion can be tried again.
        let (accepted, workspaces) = self.removal_parents(id)?;
        let inputs = self.inputs(db, id)?;
        check_expected(&inputs.disk, &inputs.record.config_hash, expected_hash)?;
        let workspace = self.get(db, id)?;
        if workspace.name != confirm_name {
            return Err(Error::new(Kind::ConfirmationRequired, "confirm_name does not match the workspace name"));
        }
        // A tree that cannot be removed whole keeps its record, so that nothing is orphaned.
        for parent in [&accepted, &workspaces] {
            fsys::removable(parent.as_fd(), id.as_ref(), 0)
                .map_err(|_| Error::new(Kind::DeleteFailed, "a workspace directory could not be removed"))?;
        }
        let (id, hash) = (id.to_owned(), expected_hash.to_owned());
        db.run(move |db| store::delete_expected(db, &id, &hash))?;
        Ok(Removal { workspace, parents: [accepted, workspaces], probe: self.probe.clone() })
    }
}
