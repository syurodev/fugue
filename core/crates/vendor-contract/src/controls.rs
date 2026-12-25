//! The live controls a vendor may offer: model, effort, permission mode, context usage, MCP
//! servers and background tasks.

use std::fmt;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;

/// The effort levels of Fugue's set, in order.
pub const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// A longer vendor list is padding or abuse.
const MAX_MODEL_EFFORTS: usize = 8;
/// Bounds one model listing process.
pub const DEFAULT_LISTING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
/// Caps each stream of a listing process.
pub const LISTING_OUTPUT_LIMIT: usize = 64 * 1024;

/// One selectable model of a vendor's own listing. `id` and `label` are vendor data.
#[derive(Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct Model {
    pub id: String,
    pub label: String,
    pub is_default: bool,
    pub efforts: Vec<String>,
    /// The listing said something about effort for this model.
    pub efforts_known: bool,
}

/// Keeps only the levels of Fugue's set, once each, capped.
pub fn normalize_efforts<'a>(raw: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for level in raw {
        if EFFORT_LEVELS.contains(&level) && !out.iter().any(|seen| seen == level) {
            out.push(level.to_owned());
            if out.len() >= MAX_MODEL_EFFORTS {
                break;
            }
        }
    }
    out
}

/// When a vendor applies an effort change on a running session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum EffortSwitch {
    Immediate,
    NextTurn,
}

/// When a vendor applies a mode change on a running session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum ModeSwitch {
    Immediate,
    NextTurn,
}

/// One allowlisted permission mode.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct ModeInfo {
    pub id: String,
    pub label: String,
    pub auto_approves: bool,
}

/// The permission mode contract of one vendor: a mode outside `modes` is never sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct ModeCapability {
    pub modes: Vec<String>,
    pub info: Vec<ModeInfo>,
    /// `None`: the mode is chosen at start and stays.
    pub switch: Option<ModeSwitch>,
}

/// The refusal of a mode off the allowlist; the value is never echoed.
pub fn invalid_mode() -> Error {
    Error::new(Code::VendorInvalidMode, "the permission mode is not allowed for this vendor")
}

/// The refusal of a switch the vendor cannot do.
pub fn mode_switch_unsupported() -> Error {
    Error::new(Code::VendorModeUnsupported, "the vendor cannot change the permission mode of a running session")
}

/// The refusal of an effort the model does not offer.
pub fn invalid_effort() -> Error {
    Error::new(Code::VendorInvalidEffort, "the reasoning effort is not one this model offers")
}

/// The refusal of an effort switch the session cannot do.
pub fn effort_switch_unsupported() -> Error {
    Error::new(Code::VendorEffortUnsupported, "the vendor cannot change the reasoning effort of this running session")
}

/// Accepts the empty mode (the vendor's default stays) and any mode on the allowlist.
pub fn validate_mode(capability: &ModeCapability, mode: &str) -> Result<(), Error> {
    if mode.is_empty() || capability.modes.iter().any(|allowed| allowed == mode) {
        return Ok(());
    }
    Err(invalid_mode())
}

/// What a mode switch achieved; `applied` is false while the vendor holds it for its next turn.
#[derive(Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct ModeResult {
    pub mode: String,
    pub applied: bool,
}

/// One row of a `/context` breakdown.
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct ContextCategory {
    pub name: String,
    pub tokens: i64,
    pub deferred: bool,
}

/// The `/context` breakdown of a running session.
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct ContextUsage {
    pub model: String,
    pub used_tokens: i64,
    pub window_tokens: i64,
    pub percentage: f64,
    pub categories: Vec<ContextCategory>,
    pub auto_compact_enabled: bool,
    pub auto_compact_at: i64,
}

/// One MCP server of a running session.
#[derive(Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct McpServerStatus {
    pub name: String,
    pub status: String,
}

/// What an MCP OAuth login reports. The URL is untrusted and never logged.
#[derive(Clone, Default)]
#[allow(missing_docs)]
pub struct McpAuth {
    pub auth_url: Secret<String>,
    pub callback_expected: bool,
}

/// The queued messages an interrupt cancelled and the ones it kept.
#[derive(Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct InterruptReceipt {
    pub cancelled: Vec<String>,
    pub still_queued: Vec<String>,
}

macro_rules! opaque {
    ($($name:ident),+) => {
        $(impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), " { .. }"))
            }
        })+
    };
}

opaque!(Model, ModeResult, ContextCategory, ContextUsage, McpServerStatus, McpAuth, InterruptReceipt);
