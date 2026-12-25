//! Purpose: the workspace model: the directory layout, the named roots, `fugue.toml` and its four
//! tiers with the accepted copy, the workspaces table, the confined file reads and writes and the
//! shell rules of a workspace. The Rust port of `internal/workspace`, stricter than it
//! (docs/adr/0012-core-workspace-and-shell-rules-stricter.md). The query file creator and the API
//! collection files belong to modules that are not ported.
//! Owner: workspace (FUG-624).
//! Callers: the workspace service of the host (FUG-625). It authorizes nothing by itself: who may
//! ask is for the service.
//!
//! Every call is synchronous and blocks on the file system. [`Workspaces`] takes the database
//! connection, so the host runs it inside `fugue_storage::Store::call`: one change runs to its end
//! even if its caller stops waiting, and no two changes of a workspace run at once.
//!
//! A path from a client, a model or a vendor is resolved one component at a time from the open
//! root directory, and everything done to the file is done through that descriptor. No error,
//! `Debug` output or log carries a path or any content.

pub mod config;
mod error;
pub mod files;
mod fsys;
mod paths;
mod root;
mod service;
mod shell;
mod workspacemd;

pub use error::{Error, Kind, Result};
pub use paths::Paths;
pub use root::{validate_root_access, validate_root_name, Access, Root, RootSpec};
pub use service::{Record, Workspace, Workspaces};
pub use shell::{evaluate_shell, is_shell_allowed, resolve_env_tag, ShellEval};
pub use workspacemd::workspace_md;

#[cfg(test)]
mod tests;
