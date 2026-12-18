//! The GPUI models of the Fugue client: the session list, the transcript's live state, the host-to-UI
//! bridge and the mapping of host errors to failures.
//!
//! Purpose: hold what the views show and turn hostlink updates into model changes. It is the only layer
//! that sees the hostlink; the views get the types they need re-exported from here.
//! Owner: the store layer (FUG-389).
//! Callers: `fugue-module-session`, `fugue-app`.

mod age;
mod env;
mod failure;
mod generator;
mod items;
mod live;
mod map;
mod sessions;
mod store;
mod stream;
mod transcript;

pub use env::{env_flag, perf_enabled};
pub use failure::{classify_host_error, classify_link_error, Failure, FailureAction, FailureCode, Tone};
pub use items::{Diff, DiffLine, DiffOp, Item, Kind, Tool, ToolIcon};
pub use live::NEAR_TOP_ROWS;
pub use sessions::{Env, GroupVm, SessionVm, Status, CLOSED_SHOWN};
pub use store::SessionStore;
pub use transcript::Transcript;

// The one hostlink type the views need; the store re-exports it so modules never depend on the hostlink.
pub use fugue_hostlink::{HostError, LinkError, LinkState};
