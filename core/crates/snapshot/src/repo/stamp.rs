//! What identifies a path a snapshot left out, taken without reading it: a turn that finds the same
//! at both ends did not touch it.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A file or link as `lstat` tells it. `ctime` cannot be set by a program, so a write, a rename
/// over the name or a change of mode shows here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub(crate) dev: u64,
    pub(crate) ino: u64,
    pub(crate) size: u64,
    /// Seconds and nanoseconds.
    pub(crate) mtime: (i64, i64),
    pub(crate) ctime: (i64, i64),
}

/// The coarsest step of a file time that is allowed for (FAT: 2 s).
const RESOLUTION: Duration = Duration::from_secs(2);

impl Stamp {
    /// Whether a later write must change this stamp: its `ctime` is more than one step of the file
    /// times before `taken`. A file changed within the step, or at a time the clock has not
    /// reached, is not settled.
    pub(crate) fn settled(&self, taken: SystemTime) -> bool {
        let (Ok(secs), Ok(nanos)) = (u64::try_from(self.ctime.0), u32::try_from(self.ctime.1)) else { return false };
        let changed = UNIX_EPOCH.checked_add(Duration::new(secs, nanos));
        changed.and_then(|at| at.checked_add(RESOLUTION)).is_some_and(|by| by < taken)
    }
}
