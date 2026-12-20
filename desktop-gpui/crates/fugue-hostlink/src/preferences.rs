//! The desktop preferences over `fugue.appstate.v1` (FUG-427): the stored document, the rules for reading and
//! changing it, and the two typed calls. Ported from `desktop/src/renderer/data/preferencesModel.ts` and
//! `preferencesActions.ts`.
//!
//! The host keeps the document as opaque bytes: the versioned JSON envelope the Gio and Electron clients also
//! write. This client edits only `theme_mode`. Every other key, `ui_scale` included, is written back exactly as
//! it was read, so a client that knows more keys loses nothing. A document this client cannot be sure of
//! (newer schema, unreadable, too large) is read-only: the write is refused here, before any call.

use serde_json::{Map, Value};

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::error::LinkError;
use super::methods::{GET_PREFERENCES_RPC, PUT_PREFERENCES_RPC};
use super::pb::appstate as pb;
use super::redacted::redacted_debug;

/// The schema this client reads and writes. A document with a higher one is left alone.
pub const SCHEMA_VERSION: u64 = 1;
/// A larger document is not read: it is not one a client wrote.
pub const MAX_PREFERENCES_BYTES: usize = 64 * 1024;

/// The host refused the write because the stored revision moved on (`appstate.revision_conflict`).
pub const CODE_CONFLICT: &str = "preferences.conflict";
pub const CODE_HIGHER_SCHEMA: &str = "preferences.higher_schema";
pub const CODE_UNREADABLE: &str = "preferences.unreadable";
const HOST_CODE_CONFLICT: &str = "appstate.revision_conflict";

// The document may hold keys a newer client wrote: only its size is printed.
impl std::fmt::Debug for pb::GetPreferencesResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GetPreferencesResponse").field("revision", &self.revision).field("bytes", &self.preferences.len()).finish()
    }
}

impl std::fmt::Debug for pb::PutPreferencesRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PutPreferencesRequest")
            .field("command_id", &self.command_id)
            .field("expected_revision", &self.expected_revision)
            .field("bytes", &self.preferences.len())
            .finish()
    }
}

const KEY_SCHEMA: &str = "schema_version";
const KEY_THEME: &str = "theme_mode";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == text)
    }
}

/// Whether this client may write the document it read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    Writable,
    /// Saved by a newer client: shown as defaults, never overwritten.
    HigherSchema,
    /// Not a JSON object, a schema field that is not a whole number, or over the size cap.
    Unreadable,
}

/// The preferences as the host last stored them, with the revision a write must name.
#[derive(Clone, PartialEq)]
pub struct Preferences {
    /// The compare-and-swap token of the next write; 0 when nothing was ever stored.
    pub revision: u64,
    pub theme_mode: ThemeMode,
    pub guard: Guard,
    /// Every key as read, so a write keeps the ones this client does not edit. Empty unless `Writable`.
    document: Map<String, Value>,
}

// The document may hold keys a newer client wrote; none of them is printed.
redacted_debug!(Preferences, "Preferences", revision, theme_mode, guard);

impl Preferences {
    pub fn decode(revision: u64, bytes: &[u8]) -> Self {
        let with = |guard| Self { revision, theme_mode: ThemeMode::System, guard, document: Map::new() };
        if bytes.len() > MAX_PREFERENCES_BYTES {
            return with(Guard::Unreadable);
        }
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return with(Guard::Writable);
        }
        let Ok(Value::Object(document)) = serde_json::from_slice(bytes) else {
            return with(Guard::Unreadable);
        };
        let version = match document.get(KEY_SCHEMA) {
            None => 0,
            Some(value) => match value.as_u64() {
                Some(version) => version,
                None => return with(Guard::Unreadable),
            },
        };
        if version > SCHEMA_VERSION {
            return with(Guard::HigherSchema);
        }
        let theme_mode = document.get(KEY_THEME).and_then(Value::as_str).and_then(ThemeMode::parse).unwrap_or_default();
        Self { revision, theme_mode, guard: Guard::Writable, document }
    }

    /// The document to store when the theme changes: what was read with `theme_mode` replaced and the schema
    /// stamped. Refused, with the code, unless the document is `Writable`.
    pub fn with_theme(&self, mode: ThemeMode) -> Result<Vec<u8>, RpcFailure> {
        match self.guard {
            Guard::Writable => {}
            Guard::HigherSchema => return Err(RpcFailure { code: CODE_HIGHER_SCHEMA.into() }),
            Guard::Unreadable => return Err(RpcFailure { code: CODE_UNREADABLE.into() }),
        }
        let mut document = self.document.clone();
        document.insert(KEY_SCHEMA.into(), Value::from(SCHEMA_VERSION));
        document.insert(KEY_THEME.into(), Value::from(mode.as_str()));
        let bytes = serde_json::to_vec(&document).map_err(|_| RpcFailure { code: CODE_UNREADABLE.into() })?;
        if bytes.len() > MAX_PREFERENCES_BYTES {
            return Err(RpcFailure { code: CODE_UNREADABLE.into() });
        }
        Ok(bytes)
    }

    /// The document as it stands once `with_theme(mode)` was stored at `revision`, so the next write names the
    /// revision the host now holds without waiting for a read.
    pub fn saved(&self, mode: ThemeMode, revision: u64) -> Option<Self> {
        self.with_theme(mode).ok().map(|bytes| Self::decode(revision, &bytes))
    }
}

/// The failure of a write: the host's conflict code becomes ours, so the store need not know the host's.
pub fn put_failure(error: LinkError) -> RpcFailure {
    let failure = RpcFailure::from(error);
    if failure.code == HOST_CODE_CONFLICT {
        return RpcFailure { code: CODE_CONFLICT.into() };
    }
    failure
}

impl HostClient {
    pub async fn preferences(&self) -> Result<Preferences, LinkError> {
        let response = self.unary(&GET_PREFERENCES_RPC, &pb::GetPreferencesRequest {}).await?;
        Ok(Preferences::decode(response.revision, &response.preferences))
    }

    /// Stores `document` if the host still holds `expected_revision`; returns the new revision.
    pub async fn put_preferences(&self, command_id: &str, expected_revision: u64, document: Vec<u8>) -> Result<u64, LinkError> {
        let request = pb::PutPreferencesRequest { command_id: command_id.to_owned(), expected_revision, preferences: document };
        Ok(self.unary(&PUT_PREFERENCES_RPC, &request).await?.revision)
    }
}

#[cfg(test)]
#[path = "preferences_tests.rs"]
mod tests;
