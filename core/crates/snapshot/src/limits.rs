//! The bounds of the engine and why a path was left out of a snapshot. The defaults are those of
//! the Go host.

use std::time::Duration;

const MIB: u64 = 1 << 20;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The tunables of the engine.
#[derive(Debug, Clone)]
pub struct Limits {
    /// The largest file a snapshot puts in its tree.
    pub max_file_bytes: u64,
    /// The most files of one directory; a larger one is refused.
    pub max_files: usize,
    /// The most untracked files taken from denied directories that hold tracked ones; with more,
    /// they are all left out and the turn says partial.
    pub max_denied_files: usize,
    /// The bound of one git command.
    pub git_timeout: Duration,
    /// The bound of one step around a turn: the start snapshot, the end, the scan, the baselines.
    pub turn_cap: Duration,
    /// The turn snapshots one session may hold at once.
    pub max_turns_per_session: usize,
    /// How long a turn snapshot, and a directory's shadow repository nobody uses, is kept.
    pub retention: Duration,
    /// The soft ceiling on the disk one directory's shadow repository may use.
    pub max_project_bytes: u64,
    /// The added content scanned for one turn.
    pub scan_bytes: u64,
    /// Further patterns in gitignore syntax to leave out.
    pub extra_excludes: Vec<String>,
    /// The directories of one call that are worked on at once.
    pub concurrency: usize,
}

impl Default for Limits {
    fn default() -> Self {
        let cpus = std::thread::available_parallelism().map_or(4, std::num::NonZeroUsize::get);
        Self {
            max_file_bytes: 10 * MIB,
            max_files: 200_000,
            max_denied_files: 1_000,
            git_timeout: Duration::from_secs(30),
            turn_cap: Duration::from_secs(10),
            max_turns_per_session: 200,
            retention: 30 * DAY,
            max_project_bytes: 1 << 30,
            scan_bytes: 20 * MIB,
            extra_excludes: Vec::new(),
            concurrency: cpus.clamp(2, 8),
        }
    }
}

/// Why a path was left out of a snapshot tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// The file is larger than [`Limits::max_file_bytes`].
    TooLarge,
    /// The directory is a git repository of its own.
    NestedRepo,
    /// The path is on the deny list or inside a protected directory.
    Excluded,
    /// The file could not be read.
    Unreadable,
    /// An ignore rule now covers a file that was recorded before.
    Ignored,
    /// Git does not take the name.
    Refused,
}

impl SkipReason {
    /// The wire name the Go host uses.
    #[cfg(test)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::NestedRepo => "nested_repo",
            Self::Excluded => "excluded",
            Self::Unreadable => "unreadable",
            Self::Ignored => "ignored",
            Self::Refused => "refused",
        }
    }
}

/// One path a snapshot left out on purpose. `bytes` is set for a file that is too large.
#[derive(Clone, PartialEq, Eq)]
pub struct Skip {
    /// The path below the work tree, as git names it.
    pub path: Vec<u8>,
    pub reason: SkipReason,
    pub bytes: u64,
}

impl std::fmt::Debug for Skip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Skip").field("reason", &self.reason).field("bytes", &self.bytes).finish_non_exhaustive()
    }
}
