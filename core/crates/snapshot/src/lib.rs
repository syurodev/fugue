//! Purpose: the turn snapshots of a session's working directories. Each directory gets a shadow git
//! repository in the data directory, outside the user's own: the state before a turn and after it
//! are trees in it, and their difference is the per-file diff, the added lines of the end-of-turn
//! secret scan and the start-of-turn content of the changed files. It also tracks which turns of
//! different sessions overlap, and cleans up. The Rust port of `internal/snapshot` and of the turn
//! diff code of `internal/app` (FUG-622), stricter than it where docs/ports.md says.
//! Owner: snapshot (FUG-622).
//! Callers: the session runtime of the host. It authorizes nothing by itself: who may ask for a
//! turn's changes or a baseline is for the service.
//!
//! The user's repositories are only read. Every git command runs against the shadow repository with
//! an environment of its own: no system or global configuration, no hooks, no filesystem monitor,
//! no filter, and no `.git` of the work tree. A command that is dropped or over its time is killed
//! with its process group. No error carries a path or file content, and the `Debug` output of a result
//! carries neither.

mod added;
mod blobs;
mod diff;
mod discover;
mod error;
mod exclude;
mod git;
mod limits;
mod looks;
mod maintain;
mod repo;
mod safefs;
mod store;
mod text;
mod turns;
mod walk;

pub use discover::{NestedBounds, NestedRepositories};
pub use error::{Error, Result};
pub use git::{locate, Availability, HostEnv, LocateOptions, MIN_GIT_VERSION};
pub use limits::Limits;
pub use maintain::MaintenanceReport;
pub use store::{Config, Store};
pub use turns::{
    BaselineStatus, BaselineView, LeftOut, Overlaps, Root, TurnEnd, Turns, Uncovered, BASELINE_FILE_CAP, MAX_DIFF_FILES,
    MAX_LISTED_FINDINGS,
};

#[cfg(test)]
mod tests;
