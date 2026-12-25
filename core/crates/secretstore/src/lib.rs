//! Purpose: the sealed shared secret store (`secret_records`), its metadata-only change journal
//! (`secret_events`), the service in front of it, and the redactor that masks the stored values.
//! The Rust port of `internal/secretstore` and of
//! `internal/app/{secret_service,secret_topic,transcript_redactor}.go`, over the same rows and
//! record bindings (FUG-640).
//! Owner: Fugue core maintainers (secret store).
//! Callers: `fugue-hostd` masks transcript views with its [`Redactor`] (FUG-620); it serves
//! `fugue.secrets.v1` over the service later (FUG-626).
//!
//! Metadata is readable while the vault is locked. A value is sealed by the vault before it is
//! written, is never returned over the Host API, and is opened only while the vault is unlocked.
//! Authorization is here: every service call takes the [`Caller`].

mod dedup;
mod name;
mod redactor;
mod rows;
mod service;
mod store;

pub use name::{validate_name, validate_owned_name, validate_public_name, validate_scope, Owner, Scope};
pub use redactor::Redactor;
pub use service::{event_payload, Caller, Change, PutSecret, SecretService, Snapshot};
pub use store::{ChangesError, KnownValues, Meta, SecretStore, KNOWN_VALUE_MIN_BYTES};

#[cfg(test)]
mod tests;
