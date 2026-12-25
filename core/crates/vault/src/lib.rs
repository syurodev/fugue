//! Purpose: the Master Password, the lock state and the in-memory data key, and sealing under them.
//! Every process start is locked: the data key exists only after a successful [`Vault::setup`] or
//! unlock and is wiped by [`Vault::lock`]. The [`sealing`] module holds the session keys and the
//! protected payload format the stores share. The Rust port of `internal/vault` and
//! `internal/sealing`, with the same stored bytes.
//! Owner: storage security (FUG-602).
//! Callers: the credential, execution and vendor stores and the host's vault service. The keyring
//! is persisted through [`KeyringStore`], which [`SqlKeyringStore`] implements over the database.

mod observe;
mod record;
pub mod sealing;
mod sql;
mod store;
mod throttle;
mod unlock;
mod vault;

pub use observe::{LockGuardId, Snapshot, State, Subscription};
pub use record::{RecordBinding, MAX_RECORD_ENVELOPE_BYTES, MAX_RECORD_PLAINTEXT_BYTES};
pub use sql::SqlKeyringStore;
pub use store::KeyringStore;
pub use throttle::retry_after_seconds;
pub use unlock::MIN_MASTER_PASSWORD_BYTES;
pub use vault::Vault;
