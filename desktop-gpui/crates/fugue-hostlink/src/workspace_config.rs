//! A workspace's `fugue.toml` over `fugue.workspace.v1` (FUG-427): the values the settings screen shows and the
//! typed calls that read, validate, save, confirm and reject it. Ported from `desktop/src/renderer/data/
//! workspaceActions.ts` and `workspaceMappers.ts`. Roots, files and deletion are not part of it and have no row
//! in the allowlist.
//!
//! The raw TOML and the policy values are the user's configuration. They live in types whose `Debug` prints
//! no value, an error carries a code and never the host's text, and everything the host sends is bounded.

use std::collections::HashMap;

use super::client::HostClient;
use super::effective_config::EffectiveConfig;
use super::error::LinkError;
use super::methods::{
    CONFIRM_WORKSPACE_CONFIG_RPC, GET_EFFECTIVE_CONFIG_RPC, GET_WORKSPACE_RPC, LIST_WORKSPACES_RPC, REJECT_WORKSPACE_CONFIG_RPC,
    UPDATE_WORKSPACE_CONFIG_RPC, VALIDATE_CONFIG_RPC,
};
use super::pb::workspace as pb;
use super::redacted::redacted_debug;

/// The host's cap on a request that carries a configuration (`app.WorkspaceConfigMaxBytes`).
pub const MAX_CONFIG_BYTES: usize = 256 * 1024;
/// The largest text a save sends: the rest of the host's cap is the ids, the hash and the framing.
pub const MAX_SAVE_BYTES: usize = MAX_CONFIG_BYTES - 1024;
const MAX_WORKSPACES: usize = 1024;
const MAX_POLICY_CHANGES: usize = 256;
const MAX_ISSUES: usize = 256;
const MAX_TEXT_BYTES: usize = 1024;
/// An id or a hash is compared by the host, so one that does not fit is refused, never cut.
const MAX_ID_BYTES: usize = 256;

/// The code of a save the client refused for its size, the host's own code for the same refusal.
pub const CODE_CONFIG_TOO_LARGE: &str = "workspace.config_too_large";
/// The stored text is not UTF-8 or over the cap, or a pending change has no hash to confirm: nothing is shown or sent.
pub const CODE_UNREADABLE: &str = "workspace.config_unreadable";

/// A workspace in the settings list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSummary {
    pub id: String,
    pub name: String,
    pub config_revision: u64,
    pub pending_policy_confirmation: bool,
    pub missing_roots: usize,
}

/// The text of a `fugue.toml`: at most `MAX_CONFIG_BYTES`, valid UTF-8, and never printed.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct RawToml(String);

impl RawToml {
    fn from_bytes(bytes: Vec<u8>) -> Option<Self> {
        if bytes.len() > MAX_CONFIG_BYTES {
            return None;
        }
        String::from_utf8(bytes).ok().map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for RawToml {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RawToml({} bytes, redacted)", self.0.len())
    }
}

/// Where the host says the stored configuration stops loading. The key is a name, never a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    pub key: String,
    pub line: u32,
    pub column: u32,
}

/// One setting an out-of-band edit would change.
#[derive(Clone, PartialEq, Eq)]
pub struct PolicyChange {
    pub key: String,
    pub old_value: String,
    pub new_value: String,
    /// Part of the key or a value did not fit and was cut (the text ends in `...`): the owner cannot see all of it.
    pub clipped: bool,
}

redacted_debug!(PolicyChange, "PolicyChange", key);

/// A change to `fugue.toml` made outside the app, which the host holds until the owner answers. `hash` is the
/// configuration the owner is looking at: confirm and reject name it, so they apply to this change and to no later one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingPolicy {
    hash: String,
    pub changes: Vec<PolicyChange>,
    /// The host listed more changes than are kept.
    pub truncated: bool,
}

impl PendingPolicy {
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// Every change is listed, whole. Only then may the owner confirm: the host applies the full file, so a
    /// cut value, a cut list or an empty list would ask for a yes to something that was not shown. Reject is
    /// always open, since it restores the accepted policy.
    pub fn fully_shown(&self) -> bool {
        !self.truncated && !self.changes.is_empty() && self.changes.iter().all(|c| !c.clipped)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceDetail {
    pub id: String,
    pub name: String,
    /// What a save names as the text it was loaded from (`expected_hash`).
    pub config_hash: String,
    pub config_revision: u64,
    pub raw_toml: RawToml,
    pub config_error: Option<ConfigError>,
    pub pending: Option<PendingPolicy>,
}

/// A character that would let host text hide or reorder what the owner reads: a control, a line or paragraph separator, or a
/// bidi mark, embedding, override or isolate.
fn hides_text(c: char) -> bool {
    c.is_control() || matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Host text made safe to draw: each hiding character is written as a visible `\u{HEX}` (as `ltr` does for the
/// approvals), and a text over `max` bytes is cut on a character boundary and ends in `...`. The flag says it was cut.
fn shown(text: String, max: usize) -> (String, bool) {
    let mut text = if text.chars().any(hides_text) {
        text.chars().fold(String::with_capacity(text.len()), |mut out, c| {
            if hides_text(c) {
                out.push_str(&format!("\\u{{{:X}}}", c as u32));
            } else {
                out.push(c);
            }
            out
        })
    } else {
        text
    };
    if text.len() <= max {
        return (text, false);
    }
    let mut end = max.saturating_sub(3);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str("...");
    (text, true)
}

pub(crate) fn clip(text: String, max: usize) -> String {
    shown(text, max).0
}

/// An id or a hash as the host sent it, or a refusal: a cut one would fail the compare-and-swap or name another workspace.
fn exact(text: String) -> Result<String, LinkError> {
    if text.len() > MAX_ID_BYTES {
        return Err(LinkError::Protocol("the host sent an id or a hash that is too long"));
    }
    Ok(text)
}

fn non_negative(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

impl TryFrom<pb::Workspace> for WorkspaceDetail {
    type Error = LinkError;

    fn try_from(w: pb::Workspace) -> Result<Self, LinkError> {
        let (id, config_hash) = (exact(w.id)?, exact(w.config_hash)?);
        let raw_toml = RawToml::from_bytes(w.raw_toml).ok_or(LinkError::Protocol("the host sent a configuration that cannot be shown"))?;
        let pending = if w.pending_policy_confirmation {
            if config_hash.is_empty() {
                return Err(LinkError::Protocol("the host sent a pending change without its hash"));
            }
            let truncated = w.policy_diff.len() > MAX_POLICY_CHANGES;
            let changes = w
                .policy_diff
                .into_iter()
                .take(MAX_POLICY_CHANGES)
                .map(|d| {
                    let ((key, k), (old_value, o), (new_value, n)) =
                        (shown(d.key, MAX_TEXT_BYTES), shown(d.old_value, MAX_TEXT_BYTES), shown(d.new_value, MAX_TEXT_BYTES));
                    PolicyChange { key, old_value, new_value, clipped: k || o || n }
                })
                .collect();
            Some(PendingPolicy { hash: config_hash.clone(), changes, truncated })
        } else {
            None
        };
        let config_error = (!w.config_error_key.is_empty() || w.config_error_line != 0).then(|| ConfigError {
            key: clip(w.config_error_key, MAX_TEXT_BYTES),
            line: u32::try_from(w.config_error_line).unwrap_or(0),
            column: u32::try_from(w.config_error_column).unwrap_or(0),
        });
        Ok(Self {
            id,
            name: clip(w.name, MAX_TEXT_BYTES),
            config_hash,
            config_revision: non_negative(w.config_revision),
            raw_toml,
            config_error,
            pending,
        })
    }
}

/// A problem the host found in a configuration. Its message is the host's fixed, value-free wording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigIssue {
    pub key: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

impl From<pb::ConfigIssue> for ConfigIssue {
    fn from(i: pb::ConfigIssue) -> Self {
        Self {
            key: clip(i.key, MAX_TEXT_BYTES),
            line: u32::try_from(i.line).unwrap_or(0),
            column: u32::try_from(i.column).unwrap_or(0),
            message: clip(i.message, MAX_TEXT_BYTES),
        }
    }
}

// What the generated messages would print is replaced: they hold the raw TOML and the policy values.
redacted_debug!(pb::Workspace, "Workspace", id, config_revision);
redacted_debug!(pb::PolicyDiffEntry, "PolicyDiffEntry", key);
redacted_debug!(pb::GetWorkspaceResponse, "GetWorkspaceResponse", workspace);
redacted_debug!(pb::GetEffectiveConfigResponse, "GetEffectiveConfigResponse",);
redacted_debug!(pb::ValidateConfigRequest, "ValidateConfigRequest", id);
redacted_debug!(pb::UpdateWorkspaceConfigRequest, "UpdateWorkspaceConfigRequest", id, expected_hash);
redacted_debug!(pb::UpdateWorkspaceConfigResponse, "UpdateWorkspaceConfigResponse", workspace);
redacted_debug!(pb::ConfirmWorkspaceConfigResponse, "ConfirmWorkspaceConfigResponse", workspace);
redacted_debug!(pb::RejectWorkspaceConfigResponse, "RejectWorkspaceConfigResponse", workspace);

fn detail_of(workspace: Option<pb::Workspace>) -> Result<WorkspaceDetail, LinkError> {
    workspace.ok_or(LinkError::Protocol("the host answered without the workspace"))?.try_into()
}

impl HostClient {
    pub async fn workspace_summaries(&self) -> Result<Vec<WorkspaceSummary>, LinkError> {
        let response = self.unary(&LIST_WORKSPACES_RPC, &pb::ListWorkspacesRequest {}).await?;
        response
            .workspaces
            .into_iter()
            .take(MAX_WORKSPACES)
            .map(|w| {
                Ok(WorkspaceSummary {
                    id: exact(w.id)?,
                    name: clip(w.name, MAX_TEXT_BYTES),
                    config_revision: non_negative(w.config_revision),
                    pending_policy_confirmation: w.pending_policy_confirmation,
                    missing_roots: w.missing_roots.len(),
                })
            })
            .collect()
    }

    pub async fn workspace_detail(&self, id: &str) -> Result<WorkspaceDetail, LinkError> {
        detail_of(self.unary(&GET_WORKSPACE_RPC, &pb::GetWorkspaceRequest { id: id.to_owned() }).await?.workspace)
    }

    pub async fn effective_config(&self, id: &str) -> Result<EffectiveConfig, LinkError> {
        let response = self.unary(&GET_EFFECTIVE_CONFIG_RPC, &pb::GetEffectiveConfigRequest { id: id.to_owned() }).await?;
        let provenance: HashMap<String, i64> = response.provenance.into_iter().collect();
        Ok(EffectiveConfig::from_pb(response.values, &provenance))
    }

    /// Asks the host to check `raw_toml` for `id`; an empty list means it loads.
    pub async fn validate_config(&self, id: &str, raw_toml: &str) -> Result<Vec<ConfigIssue>, LinkError> {
        let request = pb::ValidateConfigRequest { id: id.to_owned(), raw_toml: raw_toml.as_bytes().to_vec() };
        let response = self.unary(&VALIDATE_CONFIG_RPC, &request).await?;
        Ok(response.issues.into_iter().take(MAX_ISSUES).map(ConfigIssue::from).collect())
    }

    /// Stores `raw_toml` if the host still holds the text `expected_hash` names.
    pub async fn update_workspace_config(&self, id: &str, raw_toml: &str, expected_hash: &str) -> Result<WorkspaceDetail, LinkError> {
        let request = pb::UpdateWorkspaceConfigRequest {
            id: id.to_owned(),
            raw_toml: raw_toml.as_bytes().to_vec(),
            expected_hash: expected_hash.to_owned(),
        };
        detail_of(self.unary(&UPDATE_WORKSPACE_CONFIG_RPC, &request).await?.workspace)
    }

    /// Accepts the pending change `pending` was read from, and no other.
    pub async fn confirm_workspace_config(&self, id: &str, pending: &PendingPolicy) -> Result<WorkspaceDetail, LinkError> {
        let request = pb::ConfirmWorkspaceConfigRequest { id: id.to_owned(), expected_hash: pending.hash.clone() };
        detail_of(self.unary(&CONFIRM_WORKSPACE_CONFIG_RPC, &request).await?.workspace)
    }

    /// Restores the accepted policy in place of the pending change `pending` was read from, and no other.
    pub async fn reject_workspace_config(&self, id: &str, pending: &PendingPolicy) -> Result<WorkspaceDetail, LinkError> {
        let request = pb::RejectWorkspaceConfigRequest { id: id.to_owned(), expected_hash: pending.hash.clone() };
        detail_of(self.unary(&REJECT_WORKSPACE_CONFIG_RPC, &request).await?.workspace)
    }
}

#[cfg(test)]
#[path = "workspace_config_tests.rs"]
mod tests;
