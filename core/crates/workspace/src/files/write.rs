//! Saving the editor's buffer over a file of a writable root.

use std::io::ErrorKind;

use super::format::{decode_editable, encode_editable, FileStamp};
use super::read::{text, ReadOnly, FILE_READ_MAX_BYTES};
use super::target::not_found;
use crate::fsys::{self, Place};
use crate::service::{Workspace, Workspaces};
use crate::{config, Error, Kind, Result};

impl Workspaces {
    /// Replaces the file, but only if its bytes still hash to `base_version`. It keeps its mode,
    /// line endings, BOM and final newline; a crash leaves the old file or the new one.
    pub fn write_file(&self, workspace: &Workspace, root: &str, path: &str, base_version: &str, content: &str) -> Result<FileStamp> {
        if content.len() > FILE_READ_MAX_BYTES {
            return Err(Error::new(Kind::FileTooLarge, "the content exceeds the 1 MiB limit"));
        }
        let target = self.target(workspace, root, path)?;
        if let Some(reason) = ReadOnly::of(target.access, target.protected) {
            return Err(Error::new(
                Kind::FileReadOnly,
                match reason {
                    ReadOnly::Root => "the file is read-only: root_read_only",
                    _ => "the file is read-only: protected_path",
                },
            ));
        }
        let key = self.usable_root(workspace, root)?.path.clone() + "/" + &target.place.relative().to_string_lossy();
        self.locks.with(&key, || self.write_if_unchanged(&target.place, base_version, content))
    }

    fn write_if_unchanged(&self, place: &Place, base_version: &str, content: &str) -> Result<FileStamp> {
        let too_large = || Error::new(Kind::FileTooLarge, "the file exceeds the 1 MiB limit");
        let name = place.leaf().ok_or_else(not_found)?;
        let (mut file, stat) = place.open_regular().map_err(|_| not_found())?;
        let raw = fsys::read_up_to(&mut file, FILE_READ_MAX_BYTES + 1).map_err(|_| not_found())?;
        if raw.len() > FILE_READ_MAX_BYTES {
            return Err(too_large());
        }
        let current = config::hash(&raw);
        if current != base_version {
            let mut err = Error::new(Kind::FileChanged, "the file changed on disk since it was read");
            err.version = Some(current);
            return Err(err);
        }
        let raw = text(raw).ok_or_else(|| Error::new(Kind::NotText, "the file is not UTF-8 text"))?;
        let out = encode_editable(content, decode_editable(&raw).1);
        // Line endings, the final newline and the BOM add to what was given.
        if out.len() > FILE_READ_MAX_BYTES {
            return Err(too_large());
        }
        #[allow(clippy::unnecessary_cast)]
        let mode = stat.st_mode as u32;
        // Looked at again just before the rename: an editor may have saved meanwhile.
        let unchanged = || {
            let Ok((mut file, _)) = fsys::open_regular_at(place.parent(), name) else {
                return false;
            };
            fsys::read_up_to(&mut file, FILE_READ_MAX_BYTES + 1).is_ok_and(|now| config::hash(&now) == base_version)
        };
        let replaced = fsys::replace_if(place.parent(), name, &out, mode, &self.new_id()?, unchanged).map_err(|err| match err.kind() {
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
                Error::new(Kind::FileReadOnly, "the directory or file is not writable")
            }
            _ => Error::new(Kind::WriteFailed, "the file could not be written"),
        })?;
        if !replaced {
            return Err(Error::new(Kind::FileChanged, "the file changed on disk while it was saved"));
        }
        let mtime_ns = fsys::stat_at(place.parent(), name).map(|after| FileStamp::of(&after).mtime_ns).unwrap_or_default();
        Ok(FileStamp { version: config::hash(&out), size: out.len() as u64, mtime_ns })
    }
}
