//! Purpose: the store of vendor sessions: their contiguous event journals, turns, transcript
//! items and sealed payloads, the cross-session change journal, recovery and purge. The Rust port
//! of `internal/vendorstore` without the team tables, over the same schema and stored bytes.
//! Owner: vendor runtime and storage (FUG-604).
//! Callers: `fugue-hostd` and, later, the session runtime. Nothing else reads the `vendor_*`
//! tables.
//!
//! All appends go through one group-commit writer. An append is acknowledged only after the
//! transaction that holds it has committed with `synchronous=FULL`, and a batch is exactly what
//! was queued when the storage thread became free: there is no timer. Every request runs under its
//! own savepoint. Content, raw vendor events, event payloads and titles are sealed under session
//! keys; a commit that holds any of them happens under the vault epoch read before it.
//!
//! Shut down in this order: [`VendorStore::close`], [`fugue_vault::Vault::shutdown`], then
//! [`fugue_storage::Store::close`].

mod append;
mod batch;
mod changes;
mod claim;
mod commit;
mod error;
mod kept;
mod metadata;
mod overview;
mod payload;
mod project;
mod pull_accounts;
mod pull_candidates;
mod pulls;
mod purge;
mod read;
mod reading;
mod rows;
mod session;
mod statement;
mod store;
mod types;
mod validate;
mod writer;

pub use changes::{ChangeKind, SessionChange, CHANGE_JOURNAL_RETENTION};
pub use claim::{CommandClaim, Release};
pub use error::{refusal_of, refused, Refusal};
pub use metadata::{EventMetadata, ItemMetadata};
pub use pull_accounts::{PullAccount, MAX_PULL_ACCOUNTS};
pub use pull_candidates::Candidate;
pub use pulls::{PullSummary, SessionPull, MAX_SESSION_PULLS};
pub use reading::Reading;
pub use session::approval_mode;
pub use store::{Config, VendorStore};
pub use types::{Appended, Event, Item, ProcessIdentity, RecordedEvent, Session, StoredItem, SubagentRun, TurnState};

#[cfg(test)]
mod tests;
