//! Small private files of the client's own (FUG-581): a 0700 directory, 0600 files read without following a link and
//! within a size, and replaced whole, so a reader never sees half a write. The content is never logged.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use super::private::{check_private, create_new_private, ensure_private_dir, open_nofollow_read, uid};

pub struct PrivateStore {
    dir: PathBuf,
}

impl PrivateStore {
    /// Files under `dir`, which is made private when the first one is written.
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The bytes of `name`: `None` when there is none, or it is not a private file of at most `max` bytes.
    pub fn read(&self, name: &str, max: u64) -> Option<Vec<u8>> {
        let path = self.dir.join(name);
        let file = open_nofollow_read(&path).ok()??;
        check_private(&file.metadata().ok()?, uid(), false, &path).ok()?;
        let mut bytes = Vec::new();
        file.take(max + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64 <= max).then_some(bytes)
    }

    /// Replaces `name` with `bytes`: a new 0600 file, synced, then renamed over.
    pub fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        // The data directory above is private too; it may not exist before the host's first start.
        for dir in [self.dir.parent(), Some(self.dir.as_path())].into_iter().flatten() {
            ensure_private_dir(dir, uid()).map_err(|e| io::Error::other(e.to_string()))?;
        }
        let temp = self.dir.join(format!(".{name}.{}", uuid::Uuid::new_v4().simple()));
        let written = replace(&temp, &self.dir.join(name), bytes);
        if written.is_err() {
            let _ = fs::remove_file(&temp);
        }
        written
    }
}

fn replace(temp: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = create_new_private(temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(temp, path)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{symlink, PermissionsExt as _};

    use super::*;

    fn scratch() -> (tempfile::TempDir, PrivateStore) {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(e) => panic!("{e}"),
        };
        let private = dir.path().join("data").join("client");
        (dir, PrivateStore::new(private))
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).map(|m| m.permissions().mode() & 0o777).unwrap_or_default()
    }

    #[test]
    fn a_file_is_private_replaced_whole_and_read_within_its_size() {
        let (_guard, store) = scratch();
        assert_eq!(store.read("f", 16), None);
        assert!(store.write("f", b"one").is_ok());
        assert!(store.write("f", b"two").is_ok());
        assert_eq!(store.read("f", 16).as_deref(), Some(&b"two"[..]));
        assert_eq!((mode(&store.dir), mode(&store.dir.join("f"))), (0o700, 0o600));
        assert_eq!(fs::read_dir(&store.dir).map(Iterator::count).unwrap_or(0), 1, "no temporary file is left");
        assert_eq!(store.read("f", 2), None, "over the size");
    }

    #[test]
    fn a_loose_or_linked_file_is_not_read_and_a_loose_directory_is_not_written() {
        let (guard, store) = scratch();
        assert!(store.write("f", b"x").is_ok());
        let path = store.dir.join("f");
        assert!(fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).is_ok());
        assert_eq!(store.read("f", 16), None);
        assert!(fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).is_ok());
        assert!(symlink(&path, store.dir.join("link")).is_ok());
        assert_eq!(store.read("link", 16), None);
        assert!(fs::set_permissions(&store.dir, fs::Permissions::from_mode(0o755)).is_ok());
        assert!(store.write("f", b"y").is_err());
        drop(guard);
    }
}
