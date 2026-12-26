//! The process half of the adapter (FUG-618): launching the CLI, the session that writes to it and
//! reads from it, the permission round trips and the live controls.
//!
//! Nothing here answers a request of the CLI by itself. Every permission and question is relayed as
//! a [`fugue_vendor_contract::ServerRequest`] and written back only by
//! [`ClaudeSession::resolve`](fugue_vendor_contract::Session::resolve) for a request that is still
//! pending, so the default is always to ask. Nothing is logged.

mod adapter;
mod controls;
mod events;
mod launch;
mod reader;
mod running;
mod shared;
mod start;
mod turns;

pub use adapter::{ClaudeAdapter, ClaudeConfig};
pub use controls::ModeResult;
pub use events::ClaudeEvents;
pub use launch::{listing_argv, probe_env, session_argv, session_env, BRIDGE_SERVER_NAME};
pub use start::ClaudeSession;
