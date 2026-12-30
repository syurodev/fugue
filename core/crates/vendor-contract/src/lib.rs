//! Purpose: the neutral vendor boundary every vendor CLI adapter plugs into: the capability
//! declaration, the session and adapter ports, what a vendor event normalizes into, the session
//! state machine, account state, the composer rules and the bounded runners of a CLI's own
//! one-shot commands. The Rust port of `internal/vendor` (FUG-617).
//! Owner: vendor runtime.
//! Callers: the adapter crates (`fugue-claude`) and, once ported, the session host.
//!
//! Vendor output is untrusted data: it is shown, never acted on, and no type here puts its text in
//! `Debug` output.

mod account;
mod account_home;
mod attachment;
pub mod composer;
mod controls;
mod live_controls;
mod observation;
mod port;
mod reference;
mod run;
mod state;
mod text;
mod version;

pub use account::*;
pub use account_home::*;
pub use attachment::*;
pub use controls::*;
pub use live_controls::*;
pub use observation::*;
pub use port::*;
pub use reference::*;
pub use run::*;
pub use state::*;
pub use text::*;
pub use version::*;

#[cfg(test)]
mod tests;

/// The vendor names the shared readers know; `codex` and `agy` are not ported, only named.
pub(crate) const CLAUDE: &str = "claude";
pub(crate) const CODEX: &str = "codex";
pub(crate) const AGY: &str = "agy";
