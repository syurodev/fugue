//! The sealed forms of a credential, and the record identity each is sealed under.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use serde::{Deserialize, Serialize};

/// The tokens of one Sign in with ChatGPT registration.
#[derive(Debug, Clone)]
pub struct ChatGptTokens {
    /// Not a secret; it stays the same for the life of the account.
    pub client_id: String,
    /// Access token.
    pub access: Secret<String>,
    /// Refresh token.
    pub refresh: Secret<String>,
    /// Identity token.
    pub id: Secret<String>,
    /// When the access token ends.
    pub expires_at: SystemTime,
    /// Granted scopes.
    pub scopes: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Sealing<'a> {
    client_id: &'a str,
    access: &'a str,
    refresh: &'a str,
    id: &'a str,
    expires_at: i64,
    scopes: &'a [String],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Opened {
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    access: String,
    #[serde(default)]
    refresh: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    expires_at: i64,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}

pub(crate) fn encode(tokens: &ChatGptTokens) -> Result<Secret<Vec<u8>>, Error> {
    if tokens.client_id.is_empty() || tokens.access.is_empty() || tokens.refresh.is_empty() {
        return Err(Error::new(Code::InvalidArgument, "chatgpt tokens need a client id, an access token and a refresh token"));
    }
    let expires_at = tokens.expires_at.duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    let record = Sealing {
        client_id: &tokens.client_id,
        access: tokens.access.reveal(),
        refresh: tokens.refresh.reveal(),
        id: tokens.id.reveal(),
        expires_at,
        scopes: &tokens.scopes,
    };
    // Sized for the escapes of any token, so that the buffer is not copied while it grows.
    let size = 256 + 6 * (tokens.client_id.len() + record.access.len() + record.refresh.len() + record.id.len());
    let mut out = Vec::with_capacity(size);
    let written = serde_json::to_writer(&mut out, &record);
    let out = Secret::new(out);
    written.map_err(|_| Error::new(Code::Internal, "encode the tokens failed"))?;
    Ok(out)
}

pub(crate) fn decode(plaintext: &[u8]) -> Result<ChatGptTokens, Error> {
    let record: Opened = serde_json::from_slice(plaintext).map_err(|_| Error::new(Code::Internal, "decode the tokens failed"))?;
    Ok(ChatGptTokens {
        client_id: record.client_id,
        access: Secret::new(record.access),
        refresh: Secret::new(record.refresh),
        id: Secret::new(record.id),
        expires_at: UNIX_EPOCH + Duration::from_millis(u64::try_from(record.expires_at).unwrap_or(0)),
        scopes: record.scopes.unwrap_or_default(),
    })
}
