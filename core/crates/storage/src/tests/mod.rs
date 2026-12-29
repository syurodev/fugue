mod backup;
mod go_written;
mod lock;
mod migrate;
mod open;
mod restore;
mod restore_refusals;
mod restore_stopped;
mod store;
mod wal;

use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::clock::FakeClock;
use fugue_platform::ids::Sequence;

static DIRS: AtomicU64 = AtomicU64::new(0);

/// A private directory under the temporary directory, removed when dropped.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new() -> Self {
        let seq = DIRS.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("fugue-storage-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn mode(path: &Path) -> u32 {
    // Permission bits only: a setgid TMPDIR passes its bit down to every directory made in it.
    fs::metadata(path).unwrap().mode() & 0o777
}

pub(crate) fn clock() -> FakeClock {
    FakeClock::new(UNIX_EPOCH + Duration::from_secs(1_793_613_600))
}

pub(crate) fn ids() -> Sequence {
    Sequence::new("host")
}
