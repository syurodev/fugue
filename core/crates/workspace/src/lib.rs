//! Purpose: the workspace model: the directory layout, the named roots, `fugue.toml` and its four
//! tiers with the accepted copy, the workspaces table, the confined file reads and writes and the
//! shell rules of a workspace. The Rust port of `internal/workspace`, stricter than it
//! (docs/adr/0012-core-workspace-and-shell-rules-stricter.md). The query file creator and the API
//! collection files belong to modules that are not ported. It also reads which branch and linked
//! worktree a directory is on (`checkout.rs`), for sessions and work items.
//! Owner: workspace (FUG-624).
//! Callers: the workspace service of the host (FUG-625). It authorizes nothing by itself: who may
//! ask is for the service.
//!
//! Every call is synchronous and blocks on the file system, so the host runs it on a blocking
//! thread. The database is reached through [`Records`], one short step at a time. Calls that load
//! or change one workspace must not run at once: the host holds a lock per workspace. A change
//! that finds the record other than it read it is refused.
//!
//! A path from a client, a model or a vendor is resolved one component at a time from the open
//! root directory, and everything done to the file is done through that descriptor. No error,
//! `Debug` output or log carries a path or any content.

mod checkout;
pub mod config;
mod error;
pub mod files;
mod fsys;
mod pass;
mod paths;
mod root;
mod service;
mod shell;
mod walk;
mod workspacemd;

pub use checkout::{read_git_branch, read_git_checkout, Checkout};
pub use error::{Error, Kind, Result};
pub use pass::PASS_FLAGS;
pub use paths::Paths;
pub use root::{validate_root_access, validate_root_name, Access, Root, RootSpec};
pub use service::{policy_revision, NewId, Probe, Record, Records, Removal, Workspace, Workspaces};
pub use shell::{evaluate_shell, is_shell_allowed, resolve_env_tag, ShellEval};
pub use workspacemd::workspace_md;

#[cfg(test)]
mod tests;
